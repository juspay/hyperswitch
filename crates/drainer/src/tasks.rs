//! The drainer's background tasks.

use common_utils::tasks::{BackgroundTask, EscalationAction, TaskContext, TaskKind};
use tokio::sync::{mpsc, oneshot};

use crate::{handler::Handler, logger};

/// Watches the drainer's redis connection and signals when redis is down.
pub struct RedisErrorWatchdog {
    /// The connection to watch.
    pub redis: std::sync::Arc<redis_interface::RedisConnectionPool>,
    /// Fired when redis is deemed unreachable; `None` once consumed.
    pub shutdown_signal: Option<oneshot::Sender<()>>,
}

impl BackgroundTask for RedisErrorWatchdog {
    const NAME: &'static str = "redis_error_watchdog";
    /// A drainer that cannot reach redis has nothing to drain, and without
    /// this that would go unnoticed.
    const ESCALATION: EscalationAction = EscalationAction::ShutdownProcess;

    fn kind(&self) -> TaskKind {
        // `on_error` signals and returns, and the signal sends once.
        TaskKind::OneShot
    }

    async fn run(&mut self, _context: TaskContext) {
        if let Some(signal) = self.shutdown_signal.take() {
            self.redis.on_error(signal).await
        }
    }
}

/// Forwards the redis-down signal into the drainer's shutdown channel.
///
/// TODO: belt-and-braces — the critical [`RedisErrorWatchdog`] already
/// escalates to the same shutdown; remove once supervision has soaked in
/// production.
pub struct RedisErrorReceiver {
    /// Fires when redis is deemed unreachable.
    pub signal: Option<oneshot::Receiver<()>>,
    /// The channel that starts a graceful shutdown.
    pub shutdown_channel: mpsc::Sender<()>,
}

impl BackgroundTask for RedisErrorReceiver {
    const NAME: &'static str = "redis_error_receiver";
    /// Only forwards a signal the watchdog already escalates on.
    const ESCALATION: EscalationAction = EscalationAction::ReportOnly;

    fn kind(&self) -> TaskKind {
        // The signal arrives once.
        TaskKind::OneShot
    }

    async fn run(&mut self, _context: TaskContext) {
        let Some(signal) = self.signal.take() else {
            return;
        };
        match signal.await {
            Ok(()) => {
                logger::error!("The redis server failed");
                let _ = self.shutdown_channel.send(()).await.map_err(|err| {
                    logger::error!("Failed to send signal to the shutdown channel {err}")
                });
            }
            Err(err) => {
                logger::error!("Channel receiver error {err}");
            }
        }
    }
}

/// On shutdown, waits for in-flight stream tasks to finish, then stops the
/// drain loop.
pub struct ShutdownListener {
    /// The handler whose drain loop is stopped once the wait completes.
    pub handler: Handler,
    /// Receives the shutdown request; `None` once consumed.
    pub shutdown_request: Option<mpsc::Receiver<()>>,
}

impl BackgroundTask for ShutdownListener {
    const NAME: &'static str = "shutdown_listener";
    /// A dead listener degrades graceful shutdown to a hard kill — escalating
    /// would cause the very kill it avoids.
    const ESCALATION: EscalationAction = EscalationAction::ReportOnly;

    fn kind(&self) -> TaskKind {
        // Shutdown happens once, and the receiver is consumed once.
        TaskKind::OneShot
    }

    async fn run(&mut self, _context: TaskContext) {
        if let Some(request) = self.shutdown_request.take() {
            self.handler.shutdown_listener(request).await
        }
    }
}

/// Serves the drainer's health-check endpoints.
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
