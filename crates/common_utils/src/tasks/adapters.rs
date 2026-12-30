//! The only file that knows which supervision backend is in use: it maps
//! [`super`]'s vocabulary ([`BackgroundTask`], [`RestartConfig`],
//! [`TaskStatus`]) onto the [`task_supervisor`] crate. Swapping the backend
//! must touch nothing else; no `task_supervisor` type may appear in a public
//! signature outside it.

use std::{
    collections::HashSet,
    future::Future,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};

use router_env::logger;
use task_supervisor::{
    CancellationToken, FailureKind, SupervisedTask, SupervisorBuilder, SupervisorEvent, TaskPolicy,
    TaskResult, TaskStatus as BackendStatus,
};

use super::{
    metrics,
    settings::{RestartConfig, RestartLimit, SupervisorSettings},
    BackgroundTask, TaskContext, TaskStatus,
};

/// Kept alive for the process lifetime: dropping the last clone shuts the
/// supervisor down.
pub(super) type BackendHandle = task_supervisor::SupervisorHandle;

pub(super) type BackendError = task_supervisor::SupervisorHandleError;

/// Distinguishes "name already registered" from "supervisor unavailable": the
/// duplicate check lives in the backend's task table.
pub(super) fn is_duplicate(error: &BackendError) -> bool {
    matches!(error, BackendError::TaskAlreadyExists(_))
}

/// Distinguishes "the run returned" from a genuine `Err`, so the restart
/// metric labels the reason faithfully.
const UNEXPECTED_RETURN_MSG: &str = "task returned unexpectedly";

/// Spawns the backend supervisor with the metrics + escalation listener
/// attached. Must be called within a tokio runtime.
pub(super) fn spawn_supervisor(
    defaults: &SupervisorSettings,
    critical: Arc<Mutex<HashSet<&'static str>>>,
    shutting_down: Arc<AtomicBool>,
    escalation: CancellationToken,
) -> BackendHandle {
    SupervisorBuilder::new()
        .with_restart_limit(
            defaults.max_consecutive_failures,
            defaults.stable_run_threshold(),
        )
        .with_base_restart_delay(defaults.backoff_base())
        .with_max_restart_delay(defaults.backoff_max())
        .with_event_listener(move |event| {
            handle_event(event, &critical, &shutting_down, &escalation);
        })
        .spawn()
}

/// Backend policy for one task: defaults plus its override.
pub(super) fn build_policy(defaults: &SupervisorSettings, config: &RestartConfig) -> TaskPolicy {
    let mut policy = TaskPolicy::new()
        .with_base_restart_delay(
            config
                .backoff_base
                .unwrap_or_else(|| defaults.backoff_base()),
        )
        .with_max_restart_delay(config.backoff_max.unwrap_or_else(|| defaults.backoff_max()));
    policy = match config
        .restart_limit
        .unwrap_or(RestartLimit::Limited(defaults.max_consecutive_failures))
    {
        RestartLimit::Limited(max) => {
            policy.with_restart_limit(max, defaults.stable_run_threshold())
        }
        RestartLimit::Unlimited => policy
            .with_unlimited_restarts()
            .with_healthy_after(defaults.stable_run_threshold()),
    };
    policy
}

/// One-shot policy: never restarted, so any exit immediately surfaces as a
/// death event for the listener to act on.
pub(super) fn one_shot_policy(defaults: &SupervisorSettings) -> TaskPolicy {
    TaskPolicy::new().with_restart_limit(0, defaults.stable_run_threshold())
}

/// Adapts a restarting [`BackgroundTask`]: the backend reuses one value across
/// restarts, matching `run`'s `&mut self`, and the attempt counter lives here.
/// A clean return becomes an error — a process-lifetime task that stops running
/// is a failure — unless cancellation was requested.
pub(super) struct RestartingAdapter<T> {
    task: T,
    attempt: u32,
}

impl<T: BackgroundTask> RestartingAdapter<T> {
    pub(super) fn new(task: T) -> Self {
        Self { task, attempt: 0 }
    }
}

impl<T: BackgroundTask> SupervisedTask for RestartingAdapter<T> {
    fn run(&mut self, cancel: CancellationToken) -> impl Future<Output = TaskResult> + Send {
        let context = TaskContext {
            attempt: self.attempt,
            cancelled: cancel.clone(),
        };
        self.attempt = self.attempt.saturating_add(1);
        async move {
            match cancel.run_until_cancelled(self.task.run(context)).await {
                Some(()) => Err(UNEXPECTED_RETURN_MSG.into()),
                None => Ok(()),
            }
        }
    }
}

/// Adapts a one-shot [`BackgroundTask`]: its exit is reported as a failure, so
/// the listener can escalate, unless cancellation was requested.
pub(super) struct OneShotAdapter<T> {
    task: Option<T>,
}

impl<T: BackgroundTask> OneShotAdapter<T> {
    pub(super) fn new(task: T) -> Self {
        Self { task: Some(task) }
    }
}

impl<T: BackgroundTask> SupervisedTask for OneShotAdapter<T> {
    fn run(&mut self, cancel: CancellationToken) -> impl Future<Output = TaskResult> + Send {
        let context = TaskContext {
            attempt: 0,
            cancelled: cancel.clone(),
        };
        let mut task = self.task.take();
        async move {
            match task.as_mut() {
                Some(task) => match cancel.run_until_cancelled(task.run(context)).await {
                    Some(()) => Err(UNEXPECTED_RETURN_MSG.into()),
                    None => Ok(()),
                },
                // Unreachable: one-shot tasks are registered with restarts
                // disabled, so a second run is never scheduled.
                None => Ok(()),
            }
        }
    }
}

pub(super) fn map_status(status: BackendStatus) -> TaskStatus {
    match status {
        BackendStatus::Running => TaskStatus::Running,
        BackendStatus::Restarting | BackendStatus::Stopping => TaskStatus::Restarting,
        BackendStatus::Completed | BackendStatus::Killed => TaskStatus::Stopped,
        // `Dead` plus any variant a future backend version may add: the
        // conservative reading is "not known to be running".
        _ => TaskStatus::Unhealthy,
    }
}

fn failure_reason(failure: &FailureKind) -> &'static str {
    match failure {
        FailureKind::Error(message) if message.starts_with(UNEXPECTED_RETURN_MSG) => "returned",
        FailureKind::Error(_) => "errored",
        FailureKind::Panicked(_) => "panicked",
        _ => "stop_timed_out",
    }
}

/// Runs inline on the supervisor loop: records metrics per lifecycle
/// transition, and raises the escalation token when a critical task dies
/// outside graceful shutdown. Every variant is matched explicitly; the
/// wildcard exists only because the enum is `#[non_exhaustive]`.
fn handle_event(
    event: &SupervisorEvent,
    critical: &Mutex<HashSet<&'static str>>,
    shutting_down: &AtomicBool,
    escalation: &CancellationToken,
) {
    match event {
        SupervisorEvent::TaskStarted {
            task, generation, ..
        } => {
            metrics::BACKGROUND_TASK_UP.record(
                1,
                router_env::metric_attributes!(("task", task.to_string())),
            );
            logger::debug!(task = %task, generation, "Background task run started");
        }
        SupervisorEvent::TaskFailed {
            task,
            failure,
            delay,
            ..
        } => {
            metrics::BACKGROUND_TASK_UP.record(
                0,
                router_env::metric_attributes!(("task", task.to_string())),
            );
            metrics::BACKGROUND_TASK_RESTARTS.add(
                1,
                router_env::metric_attributes!(
                    ("task", task.to_string()),
                    ("reason", failure_reason(failure))
                ),
            );
            logger::warn!(
                task = %task,
                failure = %failure,
                restart_delay = ?delay,
                "Background task failed; restarting with backoff"
            );
        }
        SupervisorEvent::TaskDead { task, failure, .. } => {
            metrics::BACKGROUND_TASK_UP.record(
                0,
                router_env::metric_attributes!(("task", task.to_string())),
            );
            let is_critical = critical
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .contains(&**task);
            if shutting_down.load(Ordering::SeqCst) {
                logger::info!(
                    task = %task,
                    "Background task exited during graceful shutdown; not escalating"
                );
            } else if is_critical {
                metrics::BACKGROUND_TASK_ESCALATIONS.add(
                    1,
                    router_env::metric_attributes!(
                        ("task", task.to_string()),
                        ("action", "shutdown_process")
                    ),
                );
                logger::error!(
                    task = %task,
                    failure = %failure,
                    "Critical background task died; escalating to process shutdown"
                );
                escalation.cancel();
            } else {
                metrics::BACKGROUND_TASK_ESCALATIONS.add(
                    1,
                    router_env::metric_attributes!(
                        ("task", task.to_string()),
                        ("action", "report_only")
                    ),
                );
                logger::error!(
                    task = %task,
                    failure = %failure,
                    "Background task died and will not be restarted; marked unhealthy"
                );
            }
        }
        SupervisorEvent::TaskCompleted { task, .. } => {
            metrics::BACKGROUND_TASK_UP.record(
                0,
                router_env::metric_attributes!(("task", task.to_string())),
            );
            // The adapters convert every unexpected exit into a failure, so a
            // clean completion only happens when a run observed its
            // cancellation token during graceful shutdown.
            logger::info!(task = %task, "Background task run completed cleanly");
        }
        SupervisorEvent::TaskKilled {
            task, timed_out, ..
        } => {
            metrics::BACKGROUND_TASK_UP.record(
                0,
                router_env::metric_attributes!(("task", task.to_string())),
            );
            // The registry exposes no kill operation, so this only fires for
            // the supervisor's own cancellations during shutdown; `timed_out`
            // means the run had to be dropped at its stop timeout instead of
            // exiting on its own.
            logger::info!(task = %task, timed_out, "Background task run stopped");
        }
        SupervisorEvent::TaskRemoved { task, .. } => {
            metrics::BACKGROUND_TASK_UP.record(
                0,
                router_env::metric_attributes!(("task", task.to_string())),
            );
            // The registry exposes no remove operation; a removal reaching
            // this listener means the backend did something this layer does
            // not model.
            logger::warn!(task = %task, "Background task slot removed from the supervisor");
        }
        // Unreachable for every variant that exists today — TaskStarted,
        // TaskFailed, TaskDead, TaskCompleted, TaskKilled, and TaskRemoved all
        // have explicit arms above. `SupervisorEvent` is `#[non_exhaustive]`,
        // so the compiler requires a catch-all for variants a backend upgrade
        // may add (E0004 without it); log those rather than silently dropping
        // telemetry, so the gap is visible and this match gets extended.
        unknown_event => {
            logger::warn!(
                event = ?unknown_event,
                "Unhandled supervisor lifecycle event; the supervision backend emitted a \
                 variant this layer does not map"
            );
        }
    }
}
