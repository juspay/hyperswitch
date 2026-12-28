use std::sync::Arc;

use common_utils::tasks::{EscalationAction, RestartConfig, RestartLimit, TaskRegistry};
use error_stack::ResultExt;
use redis_interface::{errors as redis_errors, RedisValue};
use router_env::logger;

use crate::{
    metrics,
    redis::cache::{CacheKey, CacheKind, CacheRedact, Caches},
};

#[async_trait::async_trait]
pub trait PubSubInterface {
    /// Subscribes to `channel`, registering the handler that applies incoming
    /// invalidations to `caches` with the task registry if it is not already running.
    async fn subscribe(
        &self,
        channel: &str,
        caches: Arc<Caches>,
        task_registry: &TaskRegistry,
    ) -> error_stack::Result<(), redis_errors::RedisError>;

    async fn publish<'a>(
        &self,
        channel: &str,
        key: CacheKind<'a>,
    ) -> error_stack::Result<usize, redis_errors::RedisError>;

    async fn on_message(
        &self,
        caches: Arc<Caches>,
    ) -> error_stack::Result<(), redis_errors::RedisError>;
}

#[async_trait::async_trait]
impl PubSubInterface for Arc<redis_interface::RedisConnectionPool> {
    #[inline]
    async fn subscribe(
        &self,
        channel: &str,
        caches: Arc<Caches>,
        task_registry: &TaskRegistry,
    ) -> error_stack::Result<(), redis_errors::RedisError> {
        self.subscriber.subscribe(channel).await?;

        // One handler for all the published messages to the different channels. The
        // registration is idempotent because this runs once per tenant, while the
        // handler is process-wide: the caches it is given must be the same set every
        // tenant's store reads from — otherwise whichever tenant subscribed first
        // would be the only one whose entries ever get invalidated.
        //
        // Restarts are unlimited: a pod serving stale cache entries indefinitely is
        // strictly worse than retrying forever with backoff, and the handler only
        // exits when the subscriber's broadcast channel breaks, which a fresh
        // `on_message` subscription repairs.
        let redis_clone = self.clone();
        task_registry
            .spawn_restarting_if_absent(
                common_utils::tasks::TaskId::ImcSubscriber,
                Some(RestartConfig {
                    restart_limit: Some(RestartLimit::Unlimited),
                    escalation: EscalationAction::ReportOnly,
                    ..Default::default()
                }),
                move |context| {
                    let redis = redis_clone.clone();
                    let caches = Arc::clone(&caches);
                    async move {
                        if context.attempt > 0 {
                            // A restart means the handler was down for some window, and
                            // pub/sub has no replay: whatever was published meanwhile is
                            // gone, and the specific stale keys are unknowable. Flush
                            // everything; reads repopulate.
                            metrics::IMC_PUBSUB_FULL_FLUSHES.add(
                                1,
                                router_env::metric_attributes!(("reason", "task_restart")),
                            );
                            logger::error!(
                                attempt = context.attempt,
                                "In-memory cache invalidation handler restarted; clearing \
                                 all in-memory caches to cover invalidations missed while \
                                 it was down"
                            );
                            caches.invalidate_all();
                        }
                        if let Err(pubsub_error) = redis.on_message(caches).await {
                            logger::error!(?pubsub_error);
                        }
                    }
                },
            )
            .await
            .change_context(redis_errors::RedisError::SubscribeError)
            .attach_printable("Failed to register the in-memory cache invalidation handler")?;

        Ok(())
    }

    #[inline]
    async fn publish<'a>(
        &self,
        channel: &str,
        key: CacheKind<'a>,
    ) -> error_stack::Result<usize, redis_errors::RedisError> {
        let key = CacheRedact {
            kind: key,
            tenant: self.key_prefix.clone(),
        };

        self.publisher
            .publish(
                channel,
                RedisValue::try_from(key).change_context(redis_errors::RedisError::PublishError)?,
            )
            .await
            .change_context(redis_errors::RedisError::SubscribeError)
    }

    #[inline]
    async fn on_message(
        &self,
        caches: Arc<Caches>,
    ) -> error_stack::Result<(), redis_errors::RedisError> {
        logger::debug!("Started on message");
        let mut rx = self.subscriber.message_rx();
        while let Ok(message) = rx.recv().await {
            let channel_name = message.channel.to_string();
            logger::debug!("Received message on channel: {channel_name}");

            if channel_name != caches.invalidation_channel {
                logger::debug!("Received message from unknown channel: {channel_name}");
                continue;
            }

            let message = match CacheRedact::try_from(message.value)
                .change_context(redis_errors::RedisError::OnMessageError)
            {
                Ok(value) => value,
                Err(err) => {
                    logger::error!(value_conversion_err=?err);
                    continue;
                }
            };

            let key = CacheKey {
                key: message.kind.get_key_without_prefix().to_owned(),
                prefix: message.tenant.clone(),
            };
            for cache in caches.for_kind(&message.kind) {
                cache.remove(key.clone()).await;
            }

            logger::debug!(
                key_prefix=?message.tenant,
                channel_name=?channel_name,
                "Done invalidating {}",
                key.key
            );
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl PubSubInterface for redis_interface::RedisConnectionWithContext {
    async fn subscribe(
        &self,
        channel: &str,
        caches: Arc<Caches>,
        task_registry: &TaskRegistry,
    ) -> error_stack::Result<(), redis_errors::RedisError> {
        self.redis_conn
            .subscribe(channel, caches, task_registry)
            .await
    }

    async fn publish<'a>(
        &self,
        channel: &str,
        key: CacheKind<'a>,
    ) -> error_stack::Result<usize, redis_errors::RedisError> {
        self.redis_conn.publish(channel, key).await
    }

    async fn on_message(
        &self,
        caches: Arc<Caches>,
    ) -> error_stack::Result<(), redis_errors::RedisError> {
        self.redis_conn.on_message(caches).await
    }
}
