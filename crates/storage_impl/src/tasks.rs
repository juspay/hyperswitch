//! The background tasks this crate's stores run. Declared here rather than per
//! binary: any process that builds a [`RouterStore`](crate::RouterStore) gets
//! them, and how they behave is this layer's business.

use std::sync::Arc;

use common_utils::tasks::{
    BackgroundTask, EscalationAction, RestartConfig, RestartLimit, TaskContext, TaskKind,
};
use router_env::logger;

use crate::{
    metrics,
    redis::{cache::Caches, pub_sub::PubSubInterface},
};

/// Applies redis pub/sub cache invalidations to the in-memory caches.
///
/// Process-wide even though stores are per tenant: the caches must be the set
/// every tenant's store reads from, or only the first tenant to subscribe would
/// ever see invalidations.
pub struct ImcSubscriber {
    /// Carries the invalidations. A fresh receiver per run is what makes a
    /// restart a repair.
    pub redis: Arc<redis_interface::RedisConnectionPool>,
    /// The caches invalidations are applied to.
    pub caches: Arc<Caches>,
}

impl BackgroundTask for ImcSubscriber {
    const NAME: &'static str = "imc_subscriber";
    /// Briefly-stale entries beat dropping the process, and a restart flushes
    /// what it may have missed.
    const ESCALATION: EscalationAction = EscalationAction::ReportOnly;

    fn kind(&self) -> TaskKind {
        // Unlimited: serving stale entries indefinitely is worse than retrying
        // forever, and the only exit — a broken broadcast channel — is what a
        // fresh subscription repairs.
        TaskKind::Restarting(RestartConfig {
            restart_limit: Some(RestartLimit::Unlimited),
            ..Default::default()
        })
    }

    async fn run(&mut self, context: TaskContext) {
        if context.attempt > 0 {
            // Pub/sub has no replay, so anything published while this was down
            // is gone and the stale keys are unknowable. Flush all; reads
            // repopulate.
            metrics::IMC_PUBSUB_FULL_FLUSHES.add(
                1,
                router_env::metric_attributes!(("reason", "task_restart")),
            );
            logger::error!(
                attempt = context.attempt,
                "In-memory cache invalidation handler restarted; clearing all in-memory \
                 caches to cover invalidations missed while it was down"
            );
            self.caches.invalidate_all();
        }
        if let Err(pubsub_error) = self.redis.on_message(Arc::clone(&self.caches)).await {
            logger::error!(?pubsub_error);
        }
    }
}

/// Watches the redis connection and signals when redis is unreachable.
///
/// TODO: `shutdown_signal` is belt-and-braces — this task's exit already
/// escalates to the same shutdown. Kept as the battle-tested fallback until
/// supervision has soaked in production, then the sender can go from its chain
/// (`AppState::new` → `get_cache_store` → here) along with each binary's
/// `RedisErrorReceiver`.
pub struct RedisErrorWatchdog {
    /// The pool to watch.
    pub redis: Arc<redis_interface::RedisConnectionPool>,
    /// Fired when redis is deemed unreachable; `None` once consumed.
    pub shutdown_signal: Option<tokio::sync::oneshot::Sender<()>>,
}

impl BackgroundTask for RedisErrorWatchdog {
    const NAME: &'static str = "redis_error_watchdog";
    /// Nothing else turns "redis is down" into a shutdown, so losing this would
    /// leave the process serving without its backing store, unnoticed.
    const ESCALATION: EscalationAction = EscalationAction::ShutdownProcess;

    fn kind(&self) -> TaskKind {
        // `on_error` signals and returns, and the signal sends once; a restart
        // would watch with no way to report.
        TaskKind::OneShot
    }

    async fn run(&mut self, _context: TaskContext) {
        if let Some(signal) = self.shutdown_signal.take() {
            self.redis.on_error(signal).await;
        }
    }
}
