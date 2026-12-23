//! The only file that is allowed to know which supervision backend is in use.
//!
//! Everything here translates between the crate-public vocabulary in
//! [`super`] (factories returning `Future<Output = ()>`, [`RestartConfig`],
//! [`TaskStatus`]) and the [`task_supervisor`] crate. Swapping the backend —
//! or replacing it with a hand-rolled loop — must only ever touch this file;
//! no `task_supervisor` type may appear in a public signature outside it.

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
    task_fn, CancellationToken, FailureKind, SupervisedTask, SupervisorBuilder, SupervisorEvent,
    TaskPolicy, TaskStatus as BackendStatus,
};

use super::{
    metrics,
    settings::{RestartConfig, RestartLimit, SupervisorSettings},
    TaskContext, TaskStatus,
};

/// Backend handle stored by the registry. Kept alive for the process lifetime:
/// dropping the last clone shuts the supervisor down.
pub(super) type BackendHandle = task_supervisor::SupervisorHandle;

pub(super) type BackendError = task_supervisor::SupervisorHandleError;

/// Marker prefix distinguishing "the forever-task's future returned" from a
/// genuine `Err` so the restart metric can label the reason faithfully.
const UNEXPECTED_RETURN_MSG: &str = "task returned unexpectedly";

/// Spawns the backend supervisor configured from `defaults`, with the metrics +
/// escalation event listener attached.
///
/// Must be called within a tokio runtime.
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

/// Builds the backend policy for one task from the defaults plus its override.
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

/// Policy for one-shot tasks (critical / reporting): never restarted, so any
/// exit immediately surfaces as a death event for the listener to act on.
pub(super) fn one_shot_policy(defaults: &SupervisorSettings) -> TaskPolicy {
    TaskPolicy::new().with_restart_limit(0, defaults.stable_run_threshold())
}

/// Adapts a re-invocable factory into a forever-task.
///
/// The factory runs once per attempt with a fresh [`TaskContext`]; the attempt
/// counter lives in the adapter, which the backend reuses across restarts. A
/// clean return of the factory's future is converted into an error — a
/// process-lifetime task that stops running is a failure — unless cancellation
/// was requested, in which case the run completes cleanly.
pub(super) fn restarting_task<F, Fut>(mut factory: F) -> impl SupervisedTask
where
    F: FnMut(TaskContext) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let mut attempt: u32 = 0;
    task_fn(move |cancel: CancellationToken| {
        let context = TaskContext {
            attempt,
            cancelled: cancel.clone(),
        };
        attempt = attempt.saturating_add(1);
        let fut = factory(context);
        async move {
            match cancel.run_until_cancelled(fut).await {
                Some(()) => Err(UNEXPECTED_RETURN_MSG.into()),
                None => Ok(()),
            }
        }
    })
}

/// Adapts a one-shot future into a supervised task that reports its exit as a
/// failure (so the listener can escalate), unless the exit happened because
/// cancellation was requested during graceful shutdown.
pub(super) fn one_shot_task<Fut>(fut: Fut) -> impl SupervisedTask
where
    Fut: Future<Output = ()> + Send + 'static,
{
    let mut slot = Some(fut);
    task_fn(move |cancel: CancellationToken| {
        let fut = slot.take();
        async move {
            match fut {
                Some(fut) => match cancel.run_until_cancelled(fut).await {
                    Some(()) => Err(UNEXPECTED_RETURN_MSG.into()),
                    None => Ok(()),
                },
                // Unreachable: one-shot tasks are registered with restarts
                // disabled, so a second run is never scheduled.
                None => Ok(()),
            }
        }
    })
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

/// Runs inline on the supervisor loop: records metrics for every lifecycle
/// transition and raises the escalation token when a critical task dies
/// outside graceful shutdown.
fn handle_event(
    event: &SupervisorEvent,
    critical: &Mutex<HashSet<&'static str>>,
    shutting_down: &AtomicBool,
    escalation: &CancellationToken,
) {
    match event {
        SupervisorEvent::TaskStarted { task, .. } => {
            metrics::BACKGROUND_TASK_UP.record(
                1,
                router_env::metric_attributes!(("task", task.to_string())),
            );
        }
        SupervisorEvent::TaskFailed { task, failure, .. } => {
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
        SupervisorEvent::TaskCompleted { task, .. } | SupervisorEvent::TaskRemoved { task, .. } => {
            metrics::BACKGROUND_TASK_UP.record(
                0,
                router_env::metric_attributes!(("task", task.to_string())),
            );
        }
        SupervisorEvent::TaskKilled { task, .. } => {
            metrics::BACKGROUND_TASK_UP.record(
                0,
                router_env::metric_attributes!(("task", task.to_string())),
            );
        }
        // `SupervisorEvent` is non-exhaustive; future variants carry no state
        // this layer tracks.
        _ => {}
    }
}
