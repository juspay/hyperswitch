//! Compile-time catalog of every background task in the workspace.
//!
//! The registry and the spawn seams accept only these identifiers — never free
//! strings — so the complete set of things that can run in the background is
//! defined here at compile time, visible in one place, typo-proof, and stable
//! as metric labels. Adding a background task means adding a variant here
//! first; the exhaustive `name` matches then force the catalog to stay
//! complete.

/// A supervised process-lifetime task: spawned at startup, expected to run for
/// the life of the process, registered with a
/// [`TaskRegistry`](super::TaskRegistry).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TaskId {
    /// Applies redis pub/sub cache invalidations to the process-wide in-memory
    /// caches (router and scheduler).
    ImcSubscriber,
    /// Watches the redis connection; redis being down escalates to a process
    /// shutdown (all binaries).
    RedisErrorWatchdog,
    /// Forwards the redis-down signal into the binary's shutdown channel.
    RedisErrorReceiver,
    /// Records in-memory cache size metrics on an interval (router).
    BgMetricsCollector,
    /// The health-check HTTP server of the scheduler / drainer; its death
    /// stops the process rather than leaving it running without probes.
    HealthServer,
    /// Drainer: waits for in-flight stream tasks to finish during graceful
    /// shutdown.
    ShutdownListener,
    /// Exercises a forever-task whose future returns cleanly.
    #[cfg(test)]
    TestCleanExit,
    /// Exercises panic containment and restart.
    #[cfg(test)]
    TestPanicker,
    /// Exercises escalation on a critical task's exit.
    #[cfg(test)]
    TestCritical,
    /// Exercises the report-only policy.
    #[cfg(test)]
    TestReporter,
    /// Exercises escalation after an exhausted restart budget.
    #[cfg(test)]
    TestFlappingCritical,
    /// Exercises escalation suppression during graceful shutdown.
    #[cfg(test)]
    TestCriticalDuringShutdown,
    /// Exercises duplicate-name rejection.
    #[cfg(test)]
    TestUnique,
    /// Exercises `spawn_restarting_once` idempotency.
    #[cfg(test)]
    TestPerTenant,
}

impl TaskId {
    /// The task's stable identifier in logs and metric labels.
    pub const fn name(self) -> &'static str {
        match self {
            Self::ImcSubscriber => "imc_subscriber",
            Self::RedisErrorWatchdog => "redis_error_watchdog",
            Self::RedisErrorReceiver => "redis_error_receiver",
            Self::BgMetricsCollector => "bg_metrics_collector",
            Self::HealthServer => "health_server",
            Self::ShutdownListener => "shutdown_listener",
            #[cfg(test)]
            Self::TestCleanExit => "test_clean_exit",
            #[cfg(test)]
            Self::TestPanicker => "test_panicker",
            #[cfg(test)]
            Self::TestCritical => "test_critical",
            #[cfg(test)]
            Self::TestReporter => "test_reporter",
            #[cfg(test)]
            Self::TestFlappingCritical => "test_flapping_critical",
            #[cfg(test)]
            Self::TestCriticalDuringShutdown => "test_critical_during_shutdown",
            #[cfg(test)]
            Self::TestUnique => "test_unique",
            #[cfg(test)]
            Self::TestPerTenant => "test_per_tenant",
        }
    }

    /// Inverse of [`name`](Self::name), for mapping the backend's string keys
    /// back into the catalog.
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        match name {
            "imc_subscriber" => Some(Self::ImcSubscriber),
            "redis_error_watchdog" => Some(Self::RedisErrorWatchdog),
            "redis_error_receiver" => Some(Self::RedisErrorReceiver),
            "bg_metrics_collector" => Some(Self::BgMetricsCollector),
            "health_server" => Some(Self::HealthServer),
            "shutdown_listener" => Some(Self::ShutdownListener),
            #[cfg(test)]
            "test_clean_exit" => Some(Self::TestCleanExit),
            #[cfg(test)]
            "test_panicker" => Some(Self::TestPanicker),
            #[cfg(test)]
            "test_critical" => Some(Self::TestCritical),
            #[cfg(test)]
            "test_reporter" => Some(Self::TestReporter),
            #[cfg(test)]
            "test_flapping_critical" => Some(Self::TestFlappingCritical),
            #[cfg(test)]
            "test_critical_during_shutdown" => Some(Self::TestCriticalDuringShutdown),
            #[cfg(test)]
            "test_unique" => Some(Self::TestUnique),
            #[cfg(test)]
            "test_per_tenant" => Some(Self::TestPerTenant),
            _ => None,
        }
    }
}

/// Request-scoped fire-and-forget work spawned through
/// [`spawn_detached`](super::spawn_detached): one-shot by design, labelled in
/// the `DETACHED_TASK_SPAWNS` / `DETACHED_TASK_PANICS` metrics.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DetachedTaskId {
    /// Payment outgoing-webhook trigger (v1 and v2 payment flows).
    PaymentOutgoingWebhookTrigger,
    /// Refund outgoing-webhook trigger.
    RefundOutgoingWebhookTrigger,
    /// Payout outgoing-webhook trigger.
    PayoutOutgoingWebhookTrigger,
    /// Subscription outgoing-webhook trigger.
    SubscriptionOutgoingWebhookTrigger,
    /// Outgoing-webhook delivery triggered from the webhooks core itself.
    OutgoingWebhookTrigger,
    /// UCS shadow run of a payment flow, with its diff report.
    PaymentShadowUcsRun,
    /// UCS shadow run of a payout flow.
    PayoutShadowUcsRun,
    /// UCS shadow run of a dispute flow.
    DisputeShadowUcsRun,
    /// UCS shadow run of an incoming webhook.
    WebhookShadowUcsRun,
    /// UCS shadow run of a refund execute call.
    RefundExecuteShadowUcsRun,
    /// UCS shadow run of a refund sync call.
    RefundSyncShadowUcsRun,
    /// Payment-intent `state_metadata` update after a refund / dispute event.
    PaymentStateMetadataUpdate,
    /// Schedules the dispute-list sync task into the process tracker.
    DisputeListTaskSchedule,
    /// Re-enqueues the next dispute-list polling task.
    DisputeListRequeue,
    /// Dynamic-routing gateway score update.
    GatewayScoreUpdate,
    /// Compensating decrement of webhook rate-limit buckets.
    RateLimitBucketCompensation,
    /// User lineage-context update.
    UserLineageUpdate,
    /// Forex rates fetch and cache refresh.
    ForexRatesRefresh,
    /// Decision-service API call for api-key authentication.
    DecisionServiceCall,
    /// Saves the payment method after a payment response.
    SavePaymentMethod,
    /// Inserts a process-tracker task after payment confirmation.
    AddTaskToProcessTracker,
    /// Drainer: drains one redis stream's entries into the database.
    DrainerStreamHandler,
    /// Listens for registry escalation and stops the binary.
    TaskEscalationListener,
    /// Exercises detached panic containment.
    #[cfg(test)]
    TestDetached,
}

impl DetachedTaskId {
    /// The work's stable identifier in logs and metric labels.
    pub const fn name(self) -> &'static str {
        match self {
            Self::PaymentOutgoingWebhookTrigger => "payment_outgoing_webhook_trigger",
            Self::RefundOutgoingWebhookTrigger => "refund_outgoing_webhook_trigger",
            Self::PayoutOutgoingWebhookTrigger => "payout_outgoing_webhook_trigger",
            Self::SubscriptionOutgoingWebhookTrigger => "subscription_outgoing_webhook_trigger",
            Self::OutgoingWebhookTrigger => "outgoing_webhook_trigger",
            Self::PaymentShadowUcsRun => "payment_shadow_ucs_run",
            Self::PayoutShadowUcsRun => "payout_shadow_ucs_run",
            Self::DisputeShadowUcsRun => "dispute_shadow_ucs_run",
            Self::WebhookShadowUcsRun => "webhook_shadow_ucs_run",
            Self::RefundExecuteShadowUcsRun => "refund_execute_shadow_ucs_run",
            Self::RefundSyncShadowUcsRun => "refund_sync_shadow_ucs_run",
            Self::PaymentStateMetadataUpdate => "payment_state_metadata_update",
            Self::DisputeListTaskSchedule => "dispute_list_task_schedule",
            Self::DisputeListRequeue => "dispute_list_requeue",
            Self::GatewayScoreUpdate => "gateway_score_update",
            Self::RateLimitBucketCompensation => "rate_limit_bucket_compensation",
            Self::UserLineageUpdate => "user_lineage_update",
            Self::ForexRatesRefresh => "forex_rates_refresh",
            Self::DecisionServiceCall => "decision_service_call",
            Self::SavePaymentMethod => "save_payment_method",
            Self::AddTaskToProcessTracker => "add_task_to_process_tracker",
            Self::DrainerStreamHandler => "drainer_stream_handler",
            Self::TaskEscalationListener => "task_escalation_listener",
            #[cfg(test)]
            Self::TestDetached => "test_detached",
        }
    }
}
