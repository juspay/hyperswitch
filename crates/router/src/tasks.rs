//! The router's and scheduler's background tasks. Both binaries share one
//! [`AppState`](crate::routes::AppState) and so one registry; each task notes
//! which process runs it. The storage layer's tasks on the same registry live
//! in `storage_impl::tasks`.

use std::sync::Arc;

use common_utils::tasks::{BackgroundTask, EscalationAction, RestartConfig, TaskContext, TaskKind};
use storage_impl::redis::cache::Caches;

use crate::{logger, Stop};

const DEFAULT_BG_METRICS_COLLECTION_INTERVAL_IN_SECS: u16 = 15;

/// Records in-memory cache size metrics on an interval. Router only.
pub struct BgMetricsCollector {
    /// Must be the set the state built, not a set of its own.
    pub caches: Arc<Caches>,
    /// Seconds between collections; `None` takes the default.
    pub interval_in_secs: Option<u16>,
}

impl BackgroundTask for BgMetricsCollector {
    const NAME: &'static str = "bg_metrics_collector";
    /// Losing cache-size metrics degrades observability, nothing else.
    const ESCALATION: EscalationAction = EscalationAction::ReportOnly;

    fn kind(&self) -> TaskKind {
        TaskKind::Restarting(RestartConfig::default())
    }

    async fn run(&mut self, _context: TaskContext) {
        let interval = std::time::Duration::from_secs(
            self.interval_in_secs
                .unwrap_or(DEFAULT_BG_METRICS_COLLECTION_INTERVAL_IN_SECS)
                .into(),
        );
        loop {
            for instance in self.caches.all() {
                instance.record_size_metrics().await
            }
            tokio::time::sleep(interval).await
        }
    }
}

/// Stops the process once the redis watchdog reports redis is down. Generic
/// over how: the router passes the actix `ServerHandle`, the scheduler its
/// shutdown channel.
///
/// TODO: belt-and-braces — `storage_impl`'s critical `RedisErrorWatchdog`
/// already escalates to the same stop. Kept as the battle-tested fallback
/// until supervision has soaked in production.
pub struct RedisErrorReceiver<S: Stop> {
    /// Fires when redis is deemed unreachable.
    pub signal: Option<tokio::sync::oneshot::Receiver<()>>,
    /// How to stop this process; `None` once used.
    pub stopper: Option<S>,
}

impl<S: Stop + Send + 'static> BackgroundTask for RedisErrorReceiver<S> {
    const NAME: &'static str = "redis_error_receiver";
    /// Only forwards a signal the redis watchdog already escalates on.
    const ESCALATION: EscalationAction = EscalationAction::ReportOnly;

    fn kind(&self) -> TaskKind {
        // The signal arrives once, and stopping is terminal.
        TaskKind::OneShot
    }

    async fn run(&mut self, _context: TaskContext) {
        let (Some(signal), Some(mut stopper)) = (self.signal.take(), self.stopper.take()) else {
            return;
        };
        match signal.await {
            Ok(()) => {
                logger::error!("The redis server failed ");
                stopper.stop_server().await;
            }
            Err(error) => {
                logger::error!("Channel receiver error: {error}");
            }
        }
    }
}

/// Serves the scheduler's health-check endpoints. Scheduler only.
pub struct HealthServer {
    /// The running actix server; `None` once awaited.
    pub server: Option<actix_web::dev::Server>,
}

impl BackgroundTask for HealthServer {
    const NAME: &'static str = "health_server";
    /// A silent health endpoint hides the process from the orchestrator;
    /// better to exit and be replaced than run on unprobeable.
    const ESCALATION: EscalationAction = EscalationAction::ShutdownProcess;

    fn kind(&self) -> TaskKind {
        // An actix `Server` cannot be re-run once stopped.
        TaskKind::OneShot
    }

    async fn run(&mut self, _context: TaskContext) {
        if let Some(server) = self.server.take() {
            let _ = server.await;
            logger::error!("The health check probe stopped working!");
        }
    }
}
