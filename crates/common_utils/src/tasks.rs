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
//! Request-scoped work spawned during an API session (webhook triggers,
//! shadow calls, parallel fan-out) is out of this module's scope: it is
//! one-shot by design and needs a durability/visibility story of its own,
//! planned as a follow-up.
//!
//! Every task is identified by a [`TaskId`] variant of the compile-time
//! catalog in [`catalog`] — never by a free string: the complete set of
//! process-wide background tasks is defined at compile time and visible in
//! one place.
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

use router_env::tracing::Instrument;
pub use task_supervisor::CancellationToken;

pub use self::{
    catalog::TaskId,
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
    /// Names whose death must escalate to a process shutdown. Shared with the
    /// supervisor's event listener (which sees the backend's string keys).
    ///
    /// Duplicate registrations are *not* tracked here: the supervisor keys its
    /// task table by name and rejects a repeat registration itself, so this
    /// layer classifies that error instead of keeping a parallel set.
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
    pub async fn spawn_restarting_if_absent<F, Fut>(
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
        match self.add_restarting(id, config, factory).await {
            Ok(()) => Ok(true),
            Err(TaskRegistryError::DuplicateTaskName(_)) => Ok(false),
            Err(error) => Err(error),
        }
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
        // Marked before registering so that a task which dies immediately is
        // already known to be critical when its death event arrives.
        let newly_critical = self.lock_critical().insert(id.name());
        let policy = adapters::one_shot_policy(&self.inner.defaults);
        let result = self
            .inner
            .handle
            .add_task_with_policy(id.name(), adapters::one_shot_task(fut), policy)
            .await;
        self.finish_registration(id, result, newly_critical)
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
        let policy = adapters::one_shot_policy(&self.inner.defaults);
        let result = self
            .inner
            .handle
            .add_task_with_policy(id.name(), adapters::one_shot_task(fut), policy)
            .await;
        self.finish_registration(id, result, false)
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
        // Marked before registering so that a task which dies immediately is
        // already known to be critical when its death event arrives.
        let newly_critical = if config.escalation == EscalationAction::ShutdownProcess {
            self.lock_critical().insert(id.name())
        } else {
            false
        };
        let policy = adapters::build_policy(&self.inner.defaults, &config);
        let result = self
            .inner
            .handle
            .add_task_with_policy(id.name(), adapters::restarting_task(factory), policy)
            .await;
        self.finish_registration(id, result, newly_critical)
    }

    /// Translates the backend's registration outcome, undoing a critical mark
    /// this call added so a rejected registration leaves no trace.
    ///
    /// `newly_critical` matters for duplicates: the live task of the same name
    /// may itself be critical, and its mark must survive a rejected second
    /// registration.
    fn finish_registration(
        &self,
        id: TaskId,
        result: Result<(), adapters::BackendError>,
        newly_critical: bool,
    ) -> Result<(), TaskRegistryError> {
        result.map_err(|error| {
            if newly_critical {
                self.lock_critical().remove(id.name());
            }
            if adapters::is_duplicate(&error) {
                TaskRegistryError::DuplicateTaskName(id)
            } else {
                TaskRegistryError::SupervisorUnavailable {
                    task: id,
                    reason: error.to_string(),
                }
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
    async fn a_rejected_duplicate_leaves_the_live_task_critical() {
        let registry = TaskRegistry::new(SupervisorSettings::default());
        // Held open so the first task is still alive when the duplicate is
        // attempted, then released to make it exit for real.
        let (release, exit) = tokio::sync::oneshot::channel::<()>();
        registry
            .spawn_critical(TaskId::TestCritical, async move {
                let _ = exit.await;
            })
            .await
            .expect("first registration");

        // The duplicate is rejected, and must not strip the critical mark off
        // the live task of the same name.
        let duplicate = registry
            .spawn_critical(TaskId::TestCritical, std::future::pending())
            .await;
        assert!(matches!(
            duplicate,
            Err(TaskRegistryError::DuplicateTaskName(TaskId::TestCritical))
        ));

        // The surviving task's own exit must still escalate.
        let _ = release.send(());
        tokio::time::timeout(Duration::from_secs(5), registry.escalated())
            .await
            .expect("the surviving task must still be treated as critical");
    }

    #[tokio::test(start_paused = true)]
    async fn duplicate_ids_are_rejected_and_if_absent_is_idempotent() {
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
            .spawn_restarting_if_absent(TaskId::TestPerTenant, None, |_context| {
                std::future::pending()
            })
            .await
            .expect("first if-absent registration");
        assert!(first);
        let second = registry
            .spawn_restarting_if_absent(TaskId::TestPerTenant, None, |_context| {
                std::future::pending()
            })
            .await
            .expect("second if-absent registration");
        assert!(!second);
    }
}
