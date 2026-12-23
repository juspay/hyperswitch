//! Supervision for process-lifetime background tasks.
//!
//! Every task that is spawned at startup and expected to run for the life of
//! the process must be registered with a [`TaskRegistry`] instead of being
//! handed to a bare `tokio::spawn`: a detached task that panics or returns is
//! simply gone, with nothing to notice, restart, or report it. The registry
//! supervises each task according to the policy declared at registration:
//!
//! - [`spawn_restarting`](TaskRegistry::spawn_restarting) — the task is
//!   respawned from its factory with exponential backoff; once its restart
//!   budget is exhausted, its [`EscalationAction`] runs.
//! - [`spawn_critical`](TaskRegistry::spawn_critical) — the task is
//!   load-bearing for the process; any exit outside graceful shutdown
//!   escalates to a process shutdown (see
//!   [`escalated`](TaskRegistry::escalated)).
//! - [`spawn_reporting`](TaskRegistry::spawn_reporting) — an exit marks the
//!   task unhealthy and emits metrics, nothing more.
//!
//! Request-scoped fire-and-forget work (an outgoing webhook, a shadow call)
//! does not belong in the registry — it is one-shot by design. Spawn it through
//! [`spawn_detached`], which propagates the tracing span and turns a silent
//! panic into a log line and a metric. These two entry points are the only
//! sanctioned ways to spawn a task; `tokio::spawn` itself is disallowed by the
//! workspace clippy configuration for the same reason raw clock reads are.
//!
//! Every task is identified by a variant of the compile-time catalog in
//! [`catalog`] — [`TaskId`] for supervised tasks, [`DetachedTaskId`] for
//! detached work — never by a free string: the complete set of background
//! tasks is defined at compile time and visible in one place.
//!
//! # Swappability
//!
//! Supervision is currently implemented on the `task-supervisor` crate. That
//! is an implementation detail confined to the `adapters` submodule: no
//! backend type appears in this module's public signatures, so replacing the
//! backend (or inlining a hand-rolled supervisor) must never ripple beyond
//! that one file. ([`CancellationToken`] is `tokio_util`'s type, re-exported
//! for task futures that want to observe graceful shutdown.)

mod adapters;
mod catalog;
mod metrics;
mod settings;

use std::{
    collections::{HashMap, HashSet},
    future::Future,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, PoisonError,
    },
};

use router_env::{logger, tracing::Instrument};
pub use task_supervisor::CancellationToken;

pub use self::{
    catalog::{DetachedTaskId, TaskId},
    settings::{EscalationAction, RestartConfig, RestartLimit, SupervisorSettings},
};

/// Lifecycle state of a registered task, as reported by
/// [`TaskRegistry::snapshot`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskStatus {
    /// The task's current run is executing.
    Running,
    /// The task is between runs: failed and waiting out its backoff, or being
    /// stopped.
    Restarting,
    /// The task died (restart budget exhausted, or a one-shot task exited) and
    /// will not run again without intervention.
    Unhealthy,
    /// The task was stopped deliberately, typically during graceful shutdown.
    Stopped,
}

/// Handed to a restarting task's factory on every (re)spawn.
#[derive(Debug)]
pub struct TaskContext {
    /// 0 on the first spawn, incremented on every restart. Lets a factory
    /// distinguish a fresh start from a recovery (e.g. to flush caches whose
    /// invalidation events may have been missed while the task was down).
    pub attempt: u32,
    /// Cancelled when graceful shutdown begins; task futures may observe it to
    /// exit promptly instead of being dropped at the stop timeout.
    pub cancelled: CancellationToken,
}

/// Why a task could not be registered.
#[derive(Debug, thiserror::Error)]
pub enum TaskRegistryError {
    /// The task is already registered. A [`TaskId`] identifies one task per
    /// process in metrics and logs, so it can be registered only once.
    #[error("background task '{}' is already registered", .0.name())]
    DuplicateTaskName(TaskId),
    /// The supervisor rejected the registration (it has shut down, or is
    /// otherwise unavailable).
    #[error("background task '{}' could not be registered: {reason}", .task.name())]
    SupervisorUnavailable {
        /// The task that failed to register.
        task: TaskId,
        /// The backend's description of the failure.
        reason: String,
    },
}

/// Registry and supervisor for process-lifetime background tasks.
///
/// Cheap to clone; all clones share one supervisor. Create exactly one per
/// process (it lives on the process's root state, e.g. `AppState`) and thread
/// it to every startup site that spawns a long-lived task.
#[derive(Clone, Debug)]
pub struct TaskRegistry {
    inner: Arc<RegistryInner>,
}

#[derive(Debug)]
struct RegistryInner {
    handle: adapters::BackendHandle,
    /// Tasks registered so far; guards both duplicate detection and the
    /// idempotency of [`TaskRegistry::spawn_restarting_once`].
    registered: Mutex<HashSet<TaskId>>,
    /// Names whose death must escalate to a process shutdown. Shared with the
    /// supervisor's event listener (which sees the backend's string keys).
    critical: Arc<Mutex<HashSet<&'static str>>>,
    escalation: CancellationToken,
    shutting_down: Arc<AtomicBool>,
    defaults: SupervisorSettings,
}

impl TaskRegistry {
    /// Starts a supervisor configured with `defaults`.
    ///
    /// Must be called within a tokio runtime.
    pub fn new(defaults: SupervisorSettings) -> Self {
        let critical = Arc::new(Mutex::new(HashSet::new()));
        let shutting_down = Arc::new(AtomicBool::new(false));
        let escalation = CancellationToken::new();
        let handle = adapters::spawn_supervisor(
            &defaults,
            Arc::clone(&critical),
            Arc::clone(&shutting_down),
            escalation.clone(),
        );
        Self {
            inner: Arc::new(RegistryInner {
                handle,
                registered: Mutex::new(HashSet::new()),
                critical,
                escalation,
                shutting_down,
                defaults,
            }),
        }
    }

    /// Registers a forever-task that is respawned from `factory` on failure.
    ///
    /// The factory is invoked once per attempt with a fresh [`TaskContext`];
    /// any exit of the returned future — clean return, error path, or panic —
    /// counts as a failure outside graceful shutdown. Once the restart budget
    /// in `config` (or the registry defaults) is exhausted, the configured
    /// [`EscalationAction`] runs.
    ///
    /// # Errors
    ///
    /// Returns [`TaskRegistryError::DuplicateTaskName`] if `name` is already
    /// registered, or [`TaskRegistryError::SupervisorUnavailable`] if the
    /// supervisor has shut down.
    pub async fn spawn_restarting<F, Fut>(
        &self,
        id: TaskId,
        config: Option<RestartConfig>,
        factory: F,
    ) -> Result<(), TaskRegistryError>
    where
        F: FnMut(TaskContext) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let config = config.unwrap_or_default();
        if !self.claim(id) {
            return Err(TaskRegistryError::DuplicateTaskName(id));
        }
        self.add_restarting(id, config, factory).await
    }

    /// Idempotent form of [`spawn_restarting`](Self::spawn_restarting) for
    /// call sites that run more than once per process (e.g. once per tenant):
    /// the first call registers the task and returns `Ok(true)`, every later
    /// call is a no-op returning `Ok(false)`.
    ///
    /// # Errors
    ///
    /// Returns [`TaskRegistryError::SupervisorUnavailable`] if the supervisor
    /// has shut down.
    pub async fn spawn_restarting_once<F, Fut>(
        &self,
        id: TaskId,
        config: Option<RestartConfig>,
        factory: F,
    ) -> Result<bool, TaskRegistryError>
    where
        F: FnMut(TaskContext) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let config = config.unwrap_or_default();
        if !self.claim(id) {
            return Ok(false);
        }
        self.add_restarting(id, config, factory)
            .await
            .map(|()| true)
    }

    /// Registers a one-shot task whose death is fatal to the process: if its
    /// future exits for any reason outside graceful shutdown,
    /// [`escalated`](Self::escalated) resolves so the binary can stop itself.
    ///
    /// # Errors
    ///
    /// Returns [`TaskRegistryError::DuplicateTaskName`] if `name` is already
    /// registered, or [`TaskRegistryError::SupervisorUnavailable`] if the
    /// supervisor has shut down.
    pub async fn spawn_critical<Fut>(&self, id: TaskId, fut: Fut) -> Result<(), TaskRegistryError>
    where
        Fut: Future<Output = ()> + Send + 'static,
    {
        if !self.claim(id) {
            return Err(TaskRegistryError::DuplicateTaskName(id));
        }
        self.lock_critical().insert(id.name());
        let policy = adapters::one_shot_policy(&self.inner.defaults);
        let result = self
            .inner
            .handle
            .add_task_with_policy(id.name(), adapters::one_shot_task(fut), policy)
            .await;
        self.finish_registration(id, result)
    }

    /// Registers a one-shot task whose exit is only reported: it is marked
    /// unhealthy and metrics are emitted, but nothing is restarted and the
    /// process keeps running.
    ///
    /// # Errors
    ///
    /// Returns [`TaskRegistryError::DuplicateTaskName`] if `name` is already
    /// registered, or [`TaskRegistryError::SupervisorUnavailable`] if the
    /// supervisor has shut down.
    pub async fn spawn_reporting<Fut>(&self, id: TaskId, fut: Fut) -> Result<(), TaskRegistryError>
    where
        Fut: Future<Output = ()> + Send + 'static,
    {
        if !self.claim(id) {
            return Err(TaskRegistryError::DuplicateTaskName(id));
        }
        let policy = adapters::one_shot_policy(&self.inner.defaults);
        let result = self
            .inner
            .handle
            .add_task_with_policy(id.name(), adapters::one_shot_task(fut), policy)
            .await;
        self.finish_registration(id, result)
    }

    /// Marks the start of graceful shutdown: restart and escalation decisions
    /// are suppressed, every task's [`TaskContext::cancelled`] token fires, and
    /// the supervisor drains in the background.
    pub fn begin_shutdown(&self) {
        self.inner.shutting_down.store(true, Ordering::SeqCst);
        let handle = self.inner.handle.clone();
        #[allow(
            clippy::disallowed_methods,
            reason = "this module is the supervised seam raw spawns are funnelled through"
        )]
        tokio::spawn(
            async move {
                let _ = handle.shutdown().await;
            }
            .in_current_span(),
        );
    }

    /// Resolves once a critical task has died outside graceful shutdown.
    ///
    /// Each binary awaits this in a small listener wired to its own shutdown
    /// primitive (the actix `ServerHandle`, an mpsc shutdown channel, …). The
    /// signal is sticky: an escalation that fired before the listener attached
    /// still resolves immediately.
    pub async fn escalated(&self) {
        self.inner.escalation.cancelled().await;
    }

    /// Current status of every registered task, for tests and debugging.
    pub async fn snapshot(&self) -> HashMap<TaskId, TaskStatus> {
        self.inner
            .handle
            .task_statuses()
            .await
            .map(|statuses| {
                statuses
                    .into_iter()
                    .filter_map(|(name, status)| {
                        TaskId::from_name(&name).map(|id| (id, adapters::map_status(status)))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    async fn add_restarting<F, Fut>(
        &self,
        id: TaskId,
        config: RestartConfig,
        factory: F,
    ) -> Result<(), TaskRegistryError>
    where
        F: FnMut(TaskContext) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        if config.escalation == EscalationAction::ShutdownProcess {
            self.lock_critical().insert(id.name());
        }
        let policy = adapters::build_policy(&self.inner.defaults, &config);
        let result = self
            .inner
            .handle
            .add_task_with_policy(id.name(), adapters::restarting_task(factory), policy)
            .await;
        self.finish_registration(id, result)
    }

    /// Atomically reserves `id`; returns `false` if it was already taken.
    fn claim(&self, id: TaskId) -> bool {
        self.inner
            .registered
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id)
    }

    /// Rolls the reservation back if the backend rejected the task, so a
    /// failed registration can be retried.
    fn finish_registration(
        &self,
        id: TaskId,
        result: Result<(), adapters::BackendError>,
    ) -> Result<(), TaskRegistryError> {
        result.map_err(|error| {
            self.inner
                .registered
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&id);
            self.lock_critical().remove(id.name());
            TaskRegistryError::SupervisorUnavailable {
                task: id,
                reason: error.to_string(),
            }
        })
    }

    fn lock_critical(&self) -> std::sync::MutexGuard<'_, HashSet<&'static str>> {
        self.inner
            .critical
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// Spawns work whose [`tokio::task::JoinHandle`] the caller awaits —
/// request-scoped parallel fan-out — propagating the tracing span.
///
/// The caller owns failure handling through the returned handle (a dropped
/// handle makes the work untracked again: use [`spawn_detached`] for that).
pub fn spawn_awaited<Fut>(fut: Fut) -> tokio::task::JoinHandle<Fut::Output>
where
    Fut: Future + Send + 'static,
    Fut::Output: Send + 'static,
{
    #[allow(
        clippy::disallowed_methods,
        reason = "this module is the supervised seam raw spawns are funnelled through"
    )]
    tokio::spawn(fut.in_current_span())
}

/// Spawns request-scoped fire-and-forget work with span propagation, panic
/// logging, and spawn/panic counters — the sanctioned replacement for a bare
/// `tokio::spawn(fut.in_current_span())` on request paths.
///
/// The work is identified by a [`DetachedTaskId`] from the compile-time
/// catalog, which labels it in metrics and logs.
pub fn spawn_detached<Fut>(id: DetachedTaskId, fut: Fut)
where
    Fut: Future<Output = ()> + Send + 'static,
{
    use futures::FutureExt;

    let name = id.name();
    metrics::DETACHED_TASK_SPAWNS.add(1, router_env::metric_attributes!(("task", name)));
    let guarded = std::panic::AssertUnwindSafe(fut)
        .catch_unwind()
        .map(move |outcome| {
            if let Err(panic_payload) = outcome {
                metrics::DETACHED_TASK_PANICS
                    .add(1, router_env::metric_attributes!(("task", name)));
                let message = panic_payload
                    .downcast_ref::<&str>()
                    .map(|message| (*message).to_owned())
                    .or_else(|| panic_payload.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "non-string panic payload".to_owned());
                logger::error!(
                    task = name,
                    panic_message = %message,
                    "Detached background task panicked"
                );
            }
        });
    #[allow(
        clippy::disallowed_methods,
        reason = "this module is the supervised seam raw spawns are funnelled through"
    )]
    tokio::spawn(guarded.in_current_span());
}

#[cfg(test)]
mod tests {
    use std::{
        sync::atomic::{AtomicU32, Ordering},
        time::Duration,
    };

    use super::*;

    fn fast(limit: RestartLimit, escalation: EscalationAction) -> Option<RestartConfig> {
        Some(RestartConfig {
            backoff_base: Some(Duration::from_millis(1)),
            backoff_max: Some(Duration::from_millis(2)),
            restart_limit: Some(limit),
            escalation,
        })
    }

    #[tokio::test(start_paused = true)]
    async fn clean_return_of_a_forever_task_is_restarted() {
        let registry = TaskRegistry::new(SupervisorSettings::default());
        let runs = Arc::new(AtomicU32::new(0));
        let seen = Arc::clone(&runs);
        registry
            .spawn_restarting(
                TaskId::TestCleanExit,
                fast(RestartLimit::Unlimited, EscalationAction::ReportOnly),
                move |context| {
                    let seen = Arc::clone(&seen);
                    async move {
                        // The attempt counter must match the number of prior runs.
                        assert_eq!(context.attempt, seen.fetch_add(1, Ordering::SeqCst));
                    }
                },
            )
            .await
            .expect("registration");

        tokio::time::sleep(Duration::from_secs(2)).await;
        assert!(
            runs.load(Ordering::SeqCst) >= 3,
            "a forever task whose future returns cleanly must keep being respawned"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn panicking_task_keeps_restarting() {
        let registry = TaskRegistry::new(SupervisorSettings::default());
        let runs = Arc::new(AtomicU32::new(0));
        let seen = Arc::clone(&runs);
        registry
            .spawn_restarting(
                TaskId::TestPanicker,
                fast(RestartLimit::Unlimited, EscalationAction::ReportOnly),
                move |_context| {
                    let seen = Arc::clone(&seen);
                    async move {
                        seen.fetch_add(1, Ordering::SeqCst);
                        panic!("boom");
                    }
                },
            )
            .await
            .expect("registration");

        tokio::time::sleep(Duration::from_secs(2)).await;
        assert!(
            runs.load(Ordering::SeqCst) >= 3,
            "panics must not end supervision"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn critical_task_exit_escalates() {
        let registry = TaskRegistry::new(SupervisorSettings::default());
        registry
            .spawn_critical(TaskId::TestCritical, async {})
            .await
            .expect("registration");

        tokio::time::timeout(Duration::from_secs(5), registry.escalated())
            .await
            .expect("a critical task exit must resolve escalated()");
    }

    #[tokio::test(start_paused = true)]
    async fn reporting_task_exit_marks_unhealthy_without_escalating() {
        let registry = TaskRegistry::new(SupervisorSettings::default());
        registry
            .spawn_reporting(TaskId::TestReporter, async {})
            .await
            .expect("registration");

        assert!(
            tokio::time::timeout(Duration::from_secs(2), registry.escalated())
                .await
                .is_err(),
            "a reporting task must never escalate"
        );
        let snapshot = registry.snapshot().await;
        assert_eq!(
            snapshot.get(&TaskId::TestReporter),
            Some(&TaskStatus::Unhealthy)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn exhausted_restart_budget_escalates_when_critical() {
        let registry = TaskRegistry::new(SupervisorSettings::default());
        registry
            .spawn_restarting(
                TaskId::TestFlappingCritical,
                fast(RestartLimit::Limited(2), EscalationAction::ShutdownProcess),
                |_context| async {},
            )
            .await
            .expect("registration");

        tokio::time::timeout(Duration::from_secs(10), registry.escalated())
            .await
            .expect("exhausting the restart budget of a ShutdownProcess task must escalate");
    }

    #[tokio::test(start_paused = true)]
    async fn shutdown_suppresses_escalation() {
        let registry = TaskRegistry::new(SupervisorSettings::default());
        registry
            .spawn_critical(TaskId::TestCriticalDuringShutdown, std::future::pending())
            .await
            .expect("registration");

        registry.begin_shutdown();
        assert!(
            tokio::time::timeout(Duration::from_secs(2), registry.escalated())
                .await
                .is_err(),
            "task exits caused by graceful shutdown must not escalate"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn duplicate_names_are_rejected_and_once_is_idempotent() {
        let registry = TaskRegistry::new(SupervisorSettings::default());
        registry
            .spawn_restarting(TaskId::TestUnique, None, |_context| std::future::pending())
            .await
            .expect("first registration");

        let duplicate = registry
            .spawn_restarting(TaskId::TestUnique, None, |_context| std::future::pending())
            .await;
        assert!(matches!(
            duplicate,
            Err(TaskRegistryError::DuplicateTaskName(TaskId::TestUnique))
        ));

        let first = registry
            .spawn_restarting_once(TaskId::TestPerTenant, None, |_context| {
                std::future::pending()
            })
            .await
            .expect("first once-registration");
        assert!(first);
        let second = registry
            .spawn_restarting_once(TaskId::TestPerTenant, None, |_context| {
                std::future::pending()
            })
            .await
            .expect("second once-registration");
        assert!(!second);
    }

    #[tokio::test(start_paused = true)]
    async fn detached_panic_is_contained() {
        spawn_detached(DetachedTaskId::TestDetached, async {
            panic!("detached boom");
        });
        // Give the spawned future a tick to run; the test passes by not
        // propagating the panic.
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}
