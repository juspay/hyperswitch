//! Supervision for process-lifetime background tasks.
//!
//! A task handed to a bare `tokio::spawn` is simply gone when it panics or
//! returns, with nothing to notice, restart or report it. Register it with a
//! [`TaskRegistry`] instead: each task is a type implementing
//! [`BackgroundTask`], declaring its name, escalation policy, restart
//! behaviour and body, and [`spawn`](TaskRegistry::spawn) reads all of that off
//! the type.
//!
//! Request-scoped work spawned during an API session (webhook triggers, shadow
//! calls, parallel fan-out) is out of scope here — one-shot by design, and
//! needing a durability story of its own.
//!
//! # Swappability
//!
//! Supervision runs on the `task-supervisor` crate, confined to the `adapters`
//! submodule: no backend type appears in a public signature here, so replacing
//! the backend touches that one file. ([`CancellationToken`] is
//! `tokio_util`'s, re-exported for tasks that observe graceful shutdown.)

mod adapters;
mod catalog;
mod metrics;
mod settings;

use std::{
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, PoisonError,
    },
};

use router_env::tracing::Instrument;
pub use task_supervisor::CancellationToken;

pub use self::{
    catalog::{BackgroundTask, TaskKind},
    settings::{EscalationAction, RestartConfig, RestartLimit, SupervisorSettings},
};

/// Lifecycle state of a registered task.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskStatus {
    /// The task's current run is executing.
    Running,
    /// Between runs: waiting out its backoff, or stopping.
    Restarting,
    /// Died for good — restart budget exhausted, or a one-shot task exited.
    Unhealthy,
    /// Stopped deliberately, typically during graceful shutdown.
    Stopped,
}

/// Handed to a restarting task's factory on every (re)spawn.
#[derive(Debug)]
pub struct TaskContext {
    /// 0 on the first run, incremented per restart, so a task can tell a fresh
    /// start from a recovery.
    pub attempt: u32,
    /// Cancelled when graceful shutdown begins; observe it to exit promptly
    /// instead of being dropped at the stop timeout.
    pub cancelled: CancellationToken,
}

/// Why a task could not be registered.
#[derive(Debug, thiserror::Error)]
pub enum TaskRegistryError {
    /// A task with this [`BackgroundTask::NAME`] is already registered.
    #[error("background task '{0}' is already registered")]
    DuplicateTaskName(&'static str),
    /// The supervisor rejected the registration (it has shut down, or is
    /// otherwise unavailable).
    #[error("background task '{task}' could not be registered: {reason}")]
    SupervisorUnavailable {
        /// The name of the task that failed to register.
        task: &'static str,
        /// The backend's description of the failure.
        reason: String,
    },
}

/// Registry and supervisor for process-lifetime background tasks.
///
/// Cheap to clone; all clones share one supervisor. Create exactly one per
/// process — on its root state, e.g. `AppState` — and thread it to every
/// startup site that spawns a long-lived task.
#[derive(Clone, Debug)]
pub struct TaskRegistry {
    inner: Arc<RegistryInner>,
}

#[derive(Debug)]
struct RegistryInner {
    handle: adapters::BackendHandle,
    /// Names whose death must escalate to a process shutdown, shared with the
    /// event listener. Duplicates are not tracked: the supervisor rejects a
    /// repeat name itself, so this layer just classifies that error.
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

    /// Registers and starts `task`, supervised per its [`BackgroundTask`] impl.
    ///
    /// # Errors
    ///
    /// [`DuplicateTaskName`](TaskRegistryError::DuplicateTaskName) if the name
    /// is taken, [`SupervisorUnavailable`](TaskRegistryError::SupervisorUnavailable)
    /// if the supervisor has shut down.
    pub async fn spawn<T: BackgroundTask>(&self, task: T) -> Result<(), TaskRegistryError> {
        self.add(task).await
    }

    /// Idempotent [`spawn`](Self::spawn) for call sites that run more than once
    /// per process (e.g. per tenant): `Ok(true)` if this call registered the
    /// task, `Ok(false)` if it was already present.
    ///
    /// # Errors
    ///
    /// [`SupervisorUnavailable`](TaskRegistryError::SupervisorUnavailable) if
    /// the supervisor has shut down.
    pub async fn spawn_if_absent<T: BackgroundTask>(
        &self,
        task: T,
    ) -> Result<bool, TaskRegistryError> {
        match self.add(task).await {
            Ok(()) => Ok(true),
            Err(TaskRegistryError::DuplicateTaskName(_)) => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Starts graceful shutdown: restarts and escalations are suppressed, every
    /// task's [`TaskContext::cancelled`] token fires, and the supervisor drains
    /// in the background.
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

    /// Resolves once a `ShutdownProcess` task has died outside graceful
    /// shutdown; each binary awaits this in a listener wired to its own
    /// shutdown primitive. Sticky, so an escalation that fired before the
    /// listener attached still resolves.
    pub async fn escalated(&self) {
        self.inner.escalation.cancelled().await;
    }

    /// Status of every registered task by name, for tests and debugging.
    pub async fn snapshot(&self) -> HashMap<String, TaskStatus> {
        self.inner
            .handle
            .task_statuses()
            .await
            .map(|statuses| {
                statuses
                    .into_iter()
                    .map(|(name, status)| (name.to_string(), adapters::map_status(status)))
                    .collect()
            })
            .unwrap_or_default()
    }

    async fn add<T: BackgroundTask>(&self, task: T) -> Result<(), TaskRegistryError> {
        let name = T::NAME;
        // Marked before registering so that a task which dies immediately is
        // already known to be critical when its death event arrives.
        let newly_critical = match T::ESCALATION {
            EscalationAction::ShutdownProcess => self.lock_critical().insert(name),
            EscalationAction::ReportOnly => false,
        };
        let kind = task.kind();
        let result = match kind {
            TaskKind::Restarting(config) => {
                let policy = adapters::build_policy(&self.inner.defaults, &config);
                self.inner
                    .handle
                    .add_task_with_policy(name, adapters::RestartingAdapter::new(task), policy)
                    .await
            }
            TaskKind::OneShot => {
                let policy = adapters::one_shot_policy(&self.inner.defaults);
                self.inner
                    .handle
                    .add_task_with_policy(name, adapters::OneShotAdapter::new(task), policy)
                    .await
            }
        };
        self.finish_registration(name, result, newly_critical)
    }

    /// Translates the backend's outcome, undoing a critical mark this call
    /// added. Only this call's: a duplicate must not strip the mark off the
    /// live task of the same name.
    fn finish_registration(
        &self,
        name: &'static str,
        result: Result<(), adapters::BackendError>,
        newly_critical: bool,
    ) -> Result<(), TaskRegistryError> {
        result.map_err(|error| {
            if newly_critical {
                self.lock_critical().remove(name);
            }
            if adapters::is_duplicate(&error) {
                TaskRegistryError::DuplicateTaskName(name)
            } else {
                TaskRegistryError::SupervisorUnavailable {
                    task: name,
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

    fn fast(limit: RestartLimit) -> RestartConfig {
        RestartConfig {
            backoff_base: Some(Duration::from_millis(1)),
            backoff_max: Some(Duration::from_millis(2)),
            restart_limit: Some(limit),
        }
    }

    /// Counts its runs and returns cleanly, asserting the attempt counter.
    struct CleanExit {
        runs: Arc<AtomicU32>,
    }

    impl BackgroundTask for CleanExit {
        const NAME: &'static str = "test_clean_exit";
        const ESCALATION: EscalationAction = EscalationAction::ReportOnly;

        fn kind(&self) -> TaskKind {
            TaskKind::Restarting(fast(RestartLimit::Unlimited))
        }

        async fn run(&mut self, context: TaskContext) {
            assert_eq!(context.attempt, self.runs.fetch_add(1, Ordering::SeqCst));
        }
    }

    /// Panics on every run.
    struct Panicker {
        runs: Arc<AtomicU32>,
    }

    impl BackgroundTask for Panicker {
        const NAME: &'static str = "test_panicker";
        const ESCALATION: EscalationAction = EscalationAction::ReportOnly;

        fn kind(&self) -> TaskKind {
            TaskKind::Restarting(fast(RestartLimit::Unlimited))
        }

        async fn run(&mut self, _context: TaskContext) {
            self.runs.fetch_add(1, Ordering::SeqCst);
            panic!("boom");
        }
    }

    /// One-shot task that exits when its channel fires, escalating.
    struct Critical {
        exit: Option<tokio::sync::oneshot::Receiver<()>>,
    }

    impl BackgroundTask for Critical {
        const NAME: &'static str = "test_critical";
        const ESCALATION: EscalationAction = EscalationAction::ShutdownProcess;

        fn kind(&self) -> TaskKind {
            TaskKind::OneShot
        }

        async fn run(&mut self, _context: TaskContext) {
            if let Some(exit) = self.exit.take() {
                let _ = exit.await;
            }
        }
    }

    /// One-shot task that never escalates.
    struct Reporter;

    impl BackgroundTask for Reporter {
        const NAME: &'static str = "test_reporter";
        const ESCALATION: EscalationAction = EscalationAction::ReportOnly;

        fn kind(&self) -> TaskKind {
            TaskKind::OneShot
        }

        async fn run(&mut self, _context: TaskContext) {}
    }

    /// Restarting task with a budget it exhausts, escalating when it does.
    struct FlappingCritical;

    impl BackgroundTask for FlappingCritical {
        const NAME: &'static str = "test_flapping_critical";
        const ESCALATION: EscalationAction = EscalationAction::ShutdownProcess;

        fn kind(&self) -> TaskKind {
            TaskKind::Restarting(fast(RestartLimit::Limited(2)))
        }

        async fn run(&mut self, _context: TaskContext) {}
    }

    /// Critical one-shot task that never exits on its own.
    struct CriticalPending;

    impl BackgroundTask for CriticalPending {
        const NAME: &'static str = "test_critical_pending";
        const ESCALATION: EscalationAction = EscalationAction::ShutdownProcess;

        fn kind(&self) -> TaskKind {
            TaskKind::OneShot
        }

        async fn run(&mut self, _context: TaskContext) {
            std::future::pending().await
        }
    }

    /// Restarting task that never exits, for duplicate-registration tests.
    struct Pending<const N: u8>;

    impl BackgroundTask for Pending<0> {
        const NAME: &'static str = "test_unique";
        const ESCALATION: EscalationAction = EscalationAction::ReportOnly;

        fn kind(&self) -> TaskKind {
            TaskKind::Restarting(RestartConfig::default())
        }

        async fn run(&mut self, _context: TaskContext) {
            std::future::pending().await
        }
    }

    impl BackgroundTask for Pending<1> {
        const NAME: &'static str = "test_per_tenant";
        const ESCALATION: EscalationAction = EscalationAction::ReportOnly;

        fn kind(&self) -> TaskKind {
            TaskKind::Restarting(RestartConfig::default())
        }

        async fn run(&mut self, _context: TaskContext) {
            std::future::pending().await
        }
    }

    #[tokio::test(start_paused = true)]
    async fn clean_return_of_a_forever_task_is_restarted() {
        let registry = TaskRegistry::new(SupervisorSettings::default());
        let runs = Arc::new(AtomicU32::new(0));
        registry
            .spawn(CleanExit {
                runs: Arc::clone(&runs),
            })
            .await
            .expect("registration");

        tokio::time::sleep(Duration::from_secs(2)).await;
        assert!(
            runs.load(Ordering::SeqCst) >= 3,
            "a forever task whose run returns cleanly must keep being respawned"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn panicking_task_keeps_restarting() {
        let registry = TaskRegistry::new(SupervisorSettings::default());
        let runs = Arc::new(AtomicU32::new(0));
        registry
            .spawn(Panicker {
                runs: Arc::clone(&runs),
            })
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
        let (release, exit) = tokio::sync::oneshot::channel();
        registry
            .spawn(Critical { exit: Some(exit) })
            .await
            .expect("registration");

        let _ = release.send(());
        tokio::time::timeout(Duration::from_secs(5), registry.escalated())
            .await
            .expect("a critical task exit must resolve escalated()");
    }

    #[tokio::test(start_paused = true)]
    async fn reporting_task_exit_marks_unhealthy_without_escalating() {
        let registry = TaskRegistry::new(SupervisorSettings::default());
        registry.spawn(Reporter).await.expect("registration");

        assert!(
            tokio::time::timeout(Duration::from_secs(2), registry.escalated())
                .await
                .is_err(),
            "a report-only task must never escalate"
        );
        let snapshot = registry.snapshot().await;
        assert_eq!(snapshot.get(Reporter::NAME), Some(&TaskStatus::Unhealthy));
    }

    #[tokio::test(start_paused = true)]
    async fn exhausted_restart_budget_escalates_when_critical() {
        let registry = TaskRegistry::new(SupervisorSettings::default());
        registry
            .spawn(FlappingCritical)
            .await
            .expect("registration");

        tokio::time::timeout(Duration::from_secs(10), registry.escalated())
            .await
            .expect("exhausting the restart budget of a ShutdownProcess task must escalate");
    }

    #[tokio::test(start_paused = true)]
    async fn shutdown_suppresses_escalation() {
        let registry = TaskRegistry::new(SupervisorSettings::default());
        registry.spawn(CriticalPending).await.expect("registration");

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
        let (release, exit) = tokio::sync::oneshot::channel();
        registry
            .spawn(Critical { exit: Some(exit) })
            .await
            .expect("first registration");

        // The duplicate is rejected, and must not strip the critical mark off
        // the live task of the same name.
        let duplicate = registry.spawn(Critical { exit: None }).await;
        assert!(matches!(
            duplicate,
            Err(TaskRegistryError::DuplicateTaskName(name)) if name == Critical::NAME
        ));

        // The surviving task's own exit must still escalate.
        let _ = release.send(());
        tokio::time::timeout(Duration::from_secs(5), registry.escalated())
            .await
            .expect("the surviving task must still be treated as critical");
    }

    #[tokio::test(start_paused = true)]
    async fn duplicates_are_rejected_and_if_absent_is_idempotent() {
        let registry = TaskRegistry::new(SupervisorSettings::default());
        registry
            .spawn(Pending::<0>)
            .await
            .expect("first registration");

        let duplicate = registry.spawn(Pending::<0>).await;
        assert!(matches!(
            duplicate,
            Err(TaskRegistryError::DuplicateTaskName(name)) if name == Pending::<0>::NAME
        ));

        let first = registry
            .spawn_if_absent(Pending::<1>)
            .await
            .expect("first if-absent registration");
        assert!(first);
        let second = registry
            .spawn_if_absent(Pending::<1>)
            .await
            .expect("second if-absent registration");
        assert!(!second);
    }
}
