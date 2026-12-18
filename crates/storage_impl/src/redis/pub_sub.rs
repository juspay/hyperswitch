use std::sync::{atomic, Arc};

use error_stack::ResultExt;
use redis_interface::{errors as redis_errors, RedisValue};
use router_env::{logger, tracing::Instrument};

use crate::{
    metrics,
    redis::cache::{CacheKey, CacheKind, CacheRedact, Caches},
};

/// How often the keepalive task pings the subscriber connection. Must stay well under
/// intermediary TCP idle timeouts (an Istio/Envoy sidecar defaults to 1 hour) so the
/// otherwise-idle subscriber connection is never torn down under us.
const SUBSCRIBER_KEEPALIVE_INTERVAL: std::time::Duration = std::time::Duration::from_secs(30);

/// How long a keepalive ping may run before it is counted as failed.
const SUBSCRIBER_KEEPALIVE_PING_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

#[async_trait::async_trait]
pub trait PubSubInterface {
    /// Subscribes to `channel`, spawning the handler that applies incoming invalidations to
    /// `caches` if it is not already running.
    async fn subscribe(
        &self,
        channel: &str,
        caches: Arc<Caches>,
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
    ) -> error_stack::Result<(), redis_errors::RedisError> {
        self.subscriber.subscribe(channel).await?;

        // Spawn only one thread handling all the published messages to different channels.
        //
        // The handler is process-wide while stores are per tenant, so the caches it is given
        // must be the same set every tenant's store reads from — otherwise whichever tenant
        // subscribed first would be the only one whose entries ever get invalidated.
        if self
            .subscriber
            .is_subscriber_handler_spawned
            .compare_exchange(
                false,
                true,
                atomic::Ordering::SeqCst,
                atomic::Ordering::SeqCst,
            )
            .is_ok()
        {
            let redis_clone = self.clone();
            let handler_caches = Arc::clone(&caches);
            let _task_handle = tokio::spawn(
                async move {
                    // The handler loops forever in normal operation, so reaching this
                    // point at all means invalidations are no longer being applied:
                    // log it loudly whatever the return value, and release the guard
                    // so a later `subscribe` call can respawn the handler.
                    let result = redis_clone.on_message(handler_caches).await;
                    logger::error!(
                        ?result,
                        "IMC invalidation handler exited — in-memory cache invalidation \
                         is dead until the handler is respawned"
                    );
                    redis_clone
                        .subscriber
                        .is_subscriber_handler_spawned
                        .store(false, atomic::Ordering::SeqCst);
                }
                .in_current_span(),
            );
        }

        // Keepalive for the subscriber connection: without it the connection carries no
        // traffic after the boot-time SUBSCRIBEs, so an intermediary's idle timeout can
        // silently kill it — and on cluster, redis-rs only recovers a connection when a
        // request on it fails, which a starved subscriber never issues.
        if self
            .subscriber
            .is_keepalive_spawned
            .compare_exchange(
                false,
                true,
                atomic::Ordering::SeqCst,
                atomic::Ordering::SeqCst,
            )
            .is_ok()
        {
            let subscriber = Arc::clone(&self.subscriber);
            let _task_handle =
                tokio::spawn(subscriber_keepalive(subscriber, caches).in_current_span());
        }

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
        loop {
            let message = match rx.recv().await {
                Ok(message) => message,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(missed)) => {
                    // `missed` invalidations were overwritten before we read them.
                    // Which keys they named is unknowable and pub/sub has no replay,
                    // so the only safe action is to drop everything and let reads
                    // repopulate. The stream has skipped ahead; the next `recv`
                    // resumes from what is still buffered.
                    metrics::IMC_PUBSUB_LAG_EVENTS
                        .add(1, router_env::metric_attributes!(("hop", "message")));
                    metrics::IMC_PUBSUB_FULL_FLUSHES
                        .add(1, router_env::metric_attributes!(("reason", "handler_lag")));
                    logger::error!(
                        missed,
                        "Invalidation handler lagged; clearing all in-memory caches"
                    );
                    caches.invalidate_all();
                    continue;
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                    logger::error!("Invalidation message channel closed; handler exiting");
                    return Err(error_stack::report!(
                        redis_errors::RedisError::OnMessageError
                    ))
                    .attach_printable("pub/sub message channel closed");
                }
            };

            let channel_name = message.channel.to_string();
            logger::debug!("Received message on channel: {channel_name}");

            if channel_name != caches.invalidation_channel {
                logger::debug!("Received message from unknown channel: {channel_name}");
                continue;
            }

            metrics::IMC_INVALIDATION_RECEIVED.add(1, &[]);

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

            metrics::IMC_INVALIDATION_APPLIED.add(1, &[]);

            logger::debug!(
                key_prefix=?message.tenant,
                channel_name=?channel_name,
                "Done invalidating {}",
                key.key
            );
        }
    }
}

/// Periodically pings the subscriber connection, watches its connection-lifecycle
/// events, and flushes the in-memory caches once delivery recovers after a gap.
///
/// The ping serves double duty. It keeps the otherwise-idle subscriber connection warm
/// through intermediaries that close idle TCP connections, and — because connection
/// recovery is triggered by a failing request — a ping that fails is itself what makes
/// the client reconnect and replay the tracked `SUBSCRIBE`s. Pinging continues through
/// failures, each tick a fresh recovery attempt.
///
/// Connection events catch the gaps pings cannot: both backends reconnect on their own
/// (fred by policy, redis-rs standalone via `ConnectionManager`), so a connection that
/// drops and recovers between two ticks never fails a ping, yet anything published while
/// it was down is gone.
///
/// Either signal marks a flush as pending; the flush itself runs on the first successful
/// ping afterwards, once the connection — and its replayed subscriptions — are known to
/// be back. Every message published during the gap is gone (pub/sub has no replay), so
/// the whole in-memory cache set is flushed and reads repopulate it.
async fn subscriber_keepalive(
    subscriber: Arc<redis_interface::SubscriberClient>,
    caches: Arc<Caches>,
) {
    let mut connection_events = subscriber.connection_event_rx();
    // The sender lives in `subscriber`, which this task holds, so the channel closing is
    // unreachable in practice; degrade to ping-only detection if it somehow does.
    let mut connection_events_open = true;
    let mut flush_pending = false;
    let mut flush_reason = "ping_recovery";

    loop {
        tokio::select! {
            _ = tokio::time::sleep(SUBSCRIBER_KEEPALIVE_INTERVAL) => {
                let ping_result = match tokio::time::timeout(
                    SUBSCRIBER_KEEPALIVE_PING_TIMEOUT,
                    subscriber.ping(),
                )
                .await
                {
                    Ok(result) => result,
                    Err(_elapsed) => Err(error_stack::report!(
                        redis_errors::RedisError::RedisConnectionError
                    ))
                    .attach_printable("subscriber keepalive ping timed out"),
                };

                match ping_result {
                    Ok(()) => {
                        if flush_pending {
                            metrics::IMC_PUBSUB_FULL_FLUSHES.add(
                                1,
                                router_env::metric_attributes!(("reason", flush_reason)),
                            );
                            logger::error!(
                                flush_reason,
                                "Subscriber connection recovered after a delivery gap; \
                                 clearing all in-memory caches to cover invalidations \
                                 missed during the outage"
                            );
                            caches.invalidate_all();
                            flush_pending = false;
                            flush_reason = "ping_recovery";
                        }
                    }
                    Err(error) => {
                        flush_pending = true;
                        metrics::IMC_SUBSCRIBER_PING_FAILURES.add(1, &[]);
                        logger::error!(
                            ?error,
                            "Subscriber keepalive ping failed — invalidation delivery at \
                             risk on this pod until the connection recovers"
                        );
                    }
                }
            }
            event = connection_events.recv(), if connection_events_open => {
                match event {
                    Ok(event) => {
                        flush_pending = true;
                        flush_reason = "connection_event";
                        logger::error!(
                            ?event,
                            "Subscriber connection event — in-memory caches will be \
                             flushed after the next successful keepalive ping"
                        );
                    }
                    // A lagged receiver still knows a gap occurred, which is all that
                    // matters here.
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        flush_pending = true;
                        flush_reason = "connection_event";
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                        logger::warn!(
                            "Subscriber connection event channel closed; keepalive \
                             continues with ping-only gap detection"
                        );
                        connection_events_open = false;
                    }
                }
            }
        }
    }
}

#[async_trait::async_trait]
impl PubSubInterface for redis_interface::RedisConnectionWithContext {
    async fn subscribe(
        &self,
        channel: &str,
        caches: Arc<Caches>,
    ) -> error_stack::Result<(), redis_errors::RedisError> {
        self.redis_conn.subscribe(channel, caches).await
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
