//! What a supervised background task is: identity, policy and body in one type.
//!
//! This crate defines no tasks of its own. Each crate that runs background work
//! declares one type per task — in a `tasks` module, so the set is readable in
//! one place — and registers it with
//! [`TaskRegistry::spawn`](super::TaskRegistry::spawn).

use std::future::Future;

use super::{settings::RestartConfig, EscalationAction, TaskContext};

/// How the supervisor runs a task.
#[derive(Clone, Copy, Debug)]
pub enum TaskKind {
    /// Re-runs [`run`](BackgroundTask::run) with backoff whenever it exits; any
    /// exit, a clean return included, counts as a failure.
    Restarting(RestartConfig),
    /// Runs once. For work holding resources that can only be moved once — an
    /// actix `Server`, a `oneshot::Receiver` — which is why such a task's
    /// fields are typically `Option<T>` that `run` takes.
    OneShot,
}

/// One supervised process-lifetime background task.
///
/// Implemented on a struct whose fields are the task's dependencies, so it can
/// be constructed wherever those become available:
///
/// ```ignore
/// pub struct CacheWarmer {
///     pub caches: Arc<Caches>,
///     pub interval: Duration,
/// }
///
/// impl BackgroundTask for CacheWarmer {
///     const NAME: &'static str = "cache_warmer";
///     // A cold cache is slow, not wrong.
///     const ESCALATION: EscalationAction = EscalationAction::ReportOnly;
///
///     fn kind(&self) -> TaskKind {
///         TaskKind::Restarting(RestartConfig::default())
///     }
///
///     async fn run(&mut self, _context: TaskContext) {
///         loop {
///             self.caches.warm().await;
///             tokio::time::sleep(self.interval).await;
///         }
///     }
/// }
///
/// registry.spawn(CacheWarmer { caches, interval }).await?;
/// ```
pub trait BackgroundTask: Send + 'static {
    /// Label in logs and metrics. Must be unique per process — the supervisor
    /// keys its task table by it — and stable across releases, since
    /// dashboards are built on it.
    const NAME: &'static str;

    /// What happens when this task dies for good: `ShutdownProcess` if the
    /// process cannot correctly run without it, `ReportOnly` if its absence
    /// only degrades things.
    const ESCALATION: EscalationAction;

    /// Whether the supervisor restarts this task, and with what budget.
    fn kind(&self) -> TaskKind;

    /// The task's body. `&mut self` because the value is reused across
    /// restarts, so state a task carries between attempts lives in its fields;
    /// `context.attempt` distinguishes a fresh start from a recovery.
    fn run(&mut self, context: TaskContext) -> impl Future<Output = ()> + Send;
}
