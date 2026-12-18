//! Redis-rs backend implementation for the redis_interface crate.
//!
//! This module contains the connection pool, subscriber, and publisher
//! implementations using the `redis` crate (redis-rs).

pub mod commands;
pub mod types;

use std::sync::{atomic, Arc};

use common_utils::{
    errors::CustomResult,
    external_service::{ExternalServiceEventEmitter, NoOpEventEmitter},
    request_context::RequestContext,
};
use error_stack::ResultExt;
use redis::AsyncCommands;
use tracing::Instrument;
pub use types::redis_value_to_option_string;

// ─── Cluster abstraction ────────────────────────────────────────────────────

/// An abstraction over standalone and cluster Redis connections.
/// Both variants implement the same async command interface, so all
/// Redis operations work transparently on either.
#[derive(Clone)]
pub enum RedisConn {
    Standalone(redis::aio::ConnectionManager),
    Cluster(redis::cluster_async::ClusterConnection),
}

impl redis::aio::ConnectionLike for RedisConn {
    fn req_packed_command<'a>(
        &'a mut self,
        cmd: &'a redis::Cmd,
    ) -> redis::RedisFuture<'a, redis::Value> {
        match self {
            Self::Standalone(c) => c.req_packed_command(cmd),
            Self::Cluster(c) => c.req_packed_command(cmd),
        }
    }

    fn req_packed_commands<'a>(
        &'a mut self,
        cmd: &'a redis::Pipeline,
        offset: usize,
        count: usize,
    ) -> redis::RedisFuture<'a, Vec<redis::Value>> {
        match self {
            Self::Standalone(c) => c.req_packed_commands(cmd, offset, count),
            Self::Cluster(c) => c.req_packed_commands(cmd, offset, count),
        }
    }

    fn get_db(&self) -> i64 {
        match self {
            Self::Standalone(c) => c.get_db(),
            Self::Cluster(c) => c.get_db(),
        }
    }
}

// ─── Subscriber client with auto-resubscribe ────────────────────────────────

/// A pub/sub subscriber that uses RESP3 push messages for both standalone and cluster.
///
/// Subscribe/unsubscribe calls go directly to the Redis connection.
/// A background task reads push messages and forwards them to the message channel.
///
/// Channel choice: both the push channel (driver → forwarder) and the message channel
/// (forwarder → handler) are **unbounded mpsc**, not broadcast. Each has exactly one
/// consumer, and losing an invalidation is expensive (the recovery is a full cache
/// flush), while the queues are bounded in practice by the invalidation publish rate —
/// admin/config writes, tens to hundreds of bytes per message. A burst therefore queues
/// and drains instead of overwriting unread entries (`Lagged`) and forcing a flush.
/// The connection-event channel stays a small broadcast: it carries loss-tolerant
/// signals where coalescing is desirable, and broadcast lets the consumer subscribe
/// whenever it spawns.
pub struct SubscriberClient {
    connection: SubscriberBackend,
    /// The single consuming end of the message channel. The handler locks it for as
    /// long as it runs; a respawned handler re-locks it and resumes from the queue,
    /// so no message is lost across a handler restart. The forwarder task owns the
    /// only sender, so the forwarder exiting closes the channel and the handler sees
    /// the end of the stream instead of starving silently.
    message_receiver: tokio::sync::Mutex<tokio::sync::mpsc::UnboundedReceiver<PubSubMessage>>,
    connection_event_sender:
        tokio::sync::broadcast::Sender<crate::types::SubscriberConnectionEvent>,
    pub is_subscriber_handler_spawned: Arc<atomic::AtomicBool>,
    /// Guards the keepalive task the application spawns on this subscriber, the same
    /// way `is_subscriber_handler_spawned` guards the message handler. Never reset:
    /// the keepalive loop never exits.
    pub is_keepalive_spawned: Arc<atomic::AtomicBool>,
}

/// Capacity of the connection-event channel. Events are rare (one per connection
/// drop), and a receiver that lags merely collapses several "delivery was interrupted"
/// signals into one, so a small buffer suffices.
const CONNECTION_EVENT_CHANNEL_CAPACITY: usize = 16;

enum SubscriberBackend {
    Standalone {
        connection: redis::aio::ConnectionManager,
    },
    Cluster {
        // Mutex required because ClusterConnection::subscribe/unsubscribe
        // needs &mut self, unlike ConnectionManager which can be cloned
        connection: tokio::sync::Mutex<redis::cluster_async::ClusterConnection>,
    },
}

/// Represents a message received from a pub/sub channel.
#[derive(Clone, Debug)]
pub struct PubSubMessage {
    pub channel: String,
    pub value: crate::types::RedisValue,
}

impl PubSubMessage {
    /// Attempts to extract a [`PubSubMessage`] from a RESP3 push info.
    ///
    /// Returns `None` if the push kind is not `Message`, or if the
    /// channel name or payload cannot be extracted from the data.
    fn from_push_info(push_info: &redis::PushInfo) -> Option<Self> {
        if push_info.kind != redis::PushKind::Message {
            return None;
        }

        // RESP3 pub/sub message format:
        //   data[0] = channel name (string)
        //   data[1] = message payload (any Value)
        let channel_value = push_info.data.first()?;
        let channel = match channel_value {
            redis::Value::BulkString(bytes) => String::from_utf8_lossy(bytes).into_owned(),
            redis::Value::SimpleString(string) => string.clone(),
            redis::Value::VerbatimString { text, .. } => text.clone(),
            // Non-string variants are not valid channel names in the RESP3
            // pub/sub protocol. Reject the message rather than fabricating
            // a default channel name.
            redis::Value::Nil
            | redis::Value::Int(_)
            | redis::Value::Okay
            | redis::Value::Double(_)
            | redis::Value::Boolean(_)
            | redis::Value::BigNumber(_)
            | redis::Value::Array(_)
            | redis::Value::Map(_)
            | redis::Value::Set(_)
            | redis::Value::Attribute { .. }
            | redis::Value::Push { .. }
            | redis::Value::ServerError(_) => {
                tracing::warn!(
                    ?channel_value,
                    "Pub/sub channel name is not a string variant — malformed push data"
                );
                return None;
            }
            // Catch-all for future variants added to the non-exhaustive enum
            _ => {
                tracing::warn!(
                    ?channel_value,
                    "Unknown Value variant in pub/sub channel name — malformed push data"
                );
                return None;
            }
        };

        if channel.is_empty() {
            tracing::warn!("Pub/sub channel name is empty — malformed push data");
            return None;
        }

        let payload = match push_info.data.get(1) {
            Some(value) => value.clone(),
            None => {
                tracing::warn!(
                    ?push_info,
                    "Pub/sub message has no payload — malformed push data"
                );
                return None;
            }
        };

        Some(Self {
            channel,
            value: crate::types::RedisValue::new(payload),
        })
    }
}

impl SubscriberClient {
    pub(crate) async fn new(
        conf: &crate::types::RedisSettings,
    ) -> CustomResult<Self, crate::errors::RedisError> {
        let (push_sender, push_receiver) =
            tokio::sync::mpsc::unbounded_channel::<redis::PushInfo>();

        let connection = match conf.cluster_enabled {
            true => Self::create_cluster_backend(conf, push_sender.clone()).await?,
            false => Self::create_standalone_backend(conf, push_sender.clone()).await?,
        };

        let (message_sender, message_receiver) =
            tokio::sync::mpsc::unbounded_channel::<PubSubMessage>();
        let (connection_event_sender, _) =
            tokio::sync::broadcast::channel(CONNECTION_EVENT_CHANNEL_CAPACITY);

        tokio::spawn(
            Self::run(
                push_receiver,
                message_sender,
                connection_event_sender.clone(),
            )
            .in_current_span(),
        );

        Ok(Self {
            connection,
            message_receiver: tokio::sync::Mutex::new(message_receiver),
            connection_event_sender,
            is_subscriber_handler_spawned: Arc::new(atomic::AtomicBool::new(false)),
            is_keepalive_spawned: Arc::new(atomic::AtomicBool::new(false)),
        })
    }

    async fn create_standalone_backend(
        conf: &crate::types::RedisSettings,
        push_sender: tokio::sync::mpsc::UnboundedSender<redis::PushInfo>,
    ) -> CustomResult<SubscriberBackend, crate::errors::RedisError> {
        let redis_client = conf.build_standalone_client()?;

        let config = conf
            .build_connection_manager_config()
            .set_push_sender(push_sender)
            .set_automatic_resubscription();

        let connection = redis::aio::ConnectionManager::new_with_config(redis_client, config)
            .await
            .change_context(crate::errors::RedisError::RedisConnectionError)
            .attach_printable_lazy(|| {
                format!(
                    "Failed to create subscriber connection for {}:{}",
                    conf.host, conf.port
                )
            })?;

        Ok(SubscriberBackend::Standalone { connection })
    }

    async fn create_cluster_backend(
        conf: &crate::types::RedisSettings,
        push_sender: tokio::sync::mpsc::UnboundedSender<redis::PushInfo>,
    ) -> CustomResult<SubscriberBackend, crate::errors::RedisError> {
        let nodes = conf.normalize_cluster_urls();

        let mut cluster_builder = conf
            .build_cluster_client_builder(nodes)?
            .push_sender(push_sender);

        if conf.max_in_flight_commands > 0 {
            cluster_builder =
                cluster_builder.connection_concurrency_limit(conf.max_in_flight_commands);
        }

        let connection = cluster_builder
            .build()
            .change_context(crate::errors::RedisError::RedisConnectionError)?
            .get_async_connection()
            .await
            .change_context(crate::errors::RedisError::RedisConnectionError)?;

        Ok(SubscriberBackend::Cluster {
            connection: tokio::sync::Mutex::new(connection),
        })
    }

    pub async fn subscribe(&self, channel: &str) -> CustomResult<(), crate::errors::RedisError> {
        match &self.connection {
            SubscriberBackend::Standalone { connection } => connection
                .clone()
                .subscribe(channel)
                .await
                .change_context(crate::errors::RedisError::SubscribeError),
            SubscriberBackend::Cluster { connection } => connection
                .lock()
                .await
                .subscribe(channel)
                .await
                .change_context(crate::errors::RedisError::SubscribeError),
        }
    }

    pub async fn unsubscribe(&self, channel: &str) -> CustomResult<(), crate::errors::RedisError> {
        match &self.connection {
            SubscriberBackend::Standalone { connection } => connection
                .clone()
                .unsubscribe(channel)
                .await
                .change_context(crate::errors::RedisError::SubscribeError),
            SubscriberBackend::Cluster { connection } => connection
                .lock()
                .await
                .unsubscribe(channel)
                .await
                .change_context(crate::errors::RedisError::SubscribeError),
        }
    }

    /// Sends a `PING` over the subscriber's own connection.
    ///
    /// The command pool's health check exercises a different set of sockets, so this is
    /// the only traffic the subscriber connection ever carries after the boot-time
    /// `SUBSCRIBE`s. Pinging it periodically serves two purposes:
    ///
    /// - **Prevention**: intermediaries (e.g. an Envoy sidecar) close idle TCP
    ///   connections; PING/PONG resets their idle timers. On cluster, redis-rs routes
    ///   `PING` to all primaries, keeping every physical node connection warm —
    ///   including the one holding the subscription.
    /// - **Recovery**: cluster connection recovery in redis-rs is triggered only by a
    ///   failing request on that connection, so a failed PING is exactly what makes it
    ///   refresh connections and replay the tracked `SUBSCRIBE`s. (Standalone:
    ///   `ConnectionManager` reconnects and resubscribes on the failed command too.)
    pub async fn ping(&self) -> CustomResult<(), crate::errors::RedisError> {
        match &self.connection {
            SubscriberBackend::Standalone { connection } => connection
                .clone()
                .ping::<String>()
                .await
                .map(|_| ())
                .change_context(crate::errors::RedisError::RedisConnectionError)
                .attach_printable("Subscriber connection ping failed"),
            SubscriberBackend::Cluster { connection } => connection
                .lock()
                .await
                .ping::<String>()
                .await
                .map(|_| ())
                .change_context(crate::errors::RedisError::RedisConnectionError)
                .attach_printable("Subscriber connection ping failed"),
        }
    }

    /// Locks and returns the single consuming end of the message channel.
    ///
    /// The guard is intended to be held for the lifetime of the message handler; the
    /// channel is unbounded, so messages queue losslessly while no handler holds it
    /// (including across a handler restart). A second concurrent caller blocks until
    /// the current handler releases the lock.
    pub async fn message_receiver(
        &self,
    ) -> tokio::sync::MutexGuard<'_, tokio::sync::mpsc::UnboundedReceiver<PubSubMessage>> {
        self.message_receiver.lock().await
    }

    /// Receiver of connection-lifecycle events on the subscriber connection, so the
    /// application can recover from delivery gaps (see
    /// [`SubscriberConnectionEvent`](crate::types::SubscriberConnectionEvent)).
    pub fn connection_event_rx(
        &self,
    ) -> tokio::sync::broadcast::Receiver<crate::types::SubscriberConnectionEvent> {
        self.connection_event_sender.subscribe()
    }

    /// Background task that reads RESP3 push messages from the driver's push channel
    /// and forwards them as [`PubSubMessage`]s to the message channel.
    ///
    /// Both channels are unbounded mpsc, so this path never drops a message. The loop
    /// exits when the push channel is closed (i.e. the underlying Redis connection has
    /// dropped permanently); dropping `message_sender` on exit closes the message
    /// channel, so the handler observes the end of the stream rather than starving.
    async fn run(
        mut push_receiver: tokio::sync::mpsc::UnboundedReceiver<redis::PushInfo>,
        message_sender: tokio::sync::mpsc::UnboundedSender<PubSubMessage>,
        connection_event_sender: tokio::sync::broadcast::Sender<
            crate::types::SubscriberConnectionEvent,
        >,
    ) {
        while let Some(info) = push_receiver.recv().await {
            Self::handle_push_info(&info, &message_sender, &connection_event_sender);
        }
        tracing::error!(
            "Push channel closed — connection dropped permanently; subscriber forwarder \
             task exiting, no further messages will be received"
        );
    }

    /// Parses a single push message and, if it is a pub/sub `Message`,
    /// forwards it to the message channel. Non-message push kinds
    /// (e.g. `Subscribe`, `Unsubscribe`) are logged at warn level and ignored.
    fn handle_push_info(
        push_info: &redis::PushInfo,
        message_sender: &tokio::sync::mpsc::UnboundedSender<PubSubMessage>,
        connection_event_sender: &tokio::sync::broadcast::Sender<
            crate::types::SubscriberConnectionEvent,
        >,
    ) {
        match PubSubMessage::from_push_info(push_info) {
            Some(msg) => {
                if let Err(error) = message_sender.send(msg) {
                    // Only possible if the receiver itself was dropped — which should
                    // not happen while the SubscriberClient is alive.
                    tracing::error!(
                        ?error,
                        "Failed to forward pub/sub message — message receiver dropped"
                    );
                }
            }
            None if push_info.kind == redis::PushKind::Disconnection => {
                // The subscriber's TCP connection just died. On cluster, redis-rs
                // does nothing with this on its own — recovery happens only when a
                // later request on this connection fails (e.g. the keepalive ping) —
                // so this marks the start of an invalidation delivery gap. Alertable.
                tracing::error!(
                    "Subscriber connection dropped (RESP3 Disconnection push) — \
                     pub/sub delivery interrupted until the connection recovers"
                );
                // No receivers is fine: nothing has subscribed to connection events.
                let _ = connection_event_sender
                    .send(crate::types::SubscriberConnectionEvent::Disconnected);
            }
            None => {
                tracing::warn!(
                    kind = ?push_info.kind,
                    "Ignoring non-message push kind"
                );
            }
        }
    }
}

// ─── Publisher client ────────────────────────────────────────────────────────

/// A wrapper around a connection used for publishing messages.
pub struct PublisherClient {
    inner: RedisConn,
}

impl PublisherClient {
    pub(crate) fn new(connection: RedisConn) -> Self {
        Self { inner: connection }
    }

    pub async fn publish(
        &self,
        channel: &str,
        message: crate::types::RedisValue,
    ) -> CustomResult<usize, crate::errors::RedisError> {
        let mut conn = self.inner.clone();
        conn.publish::<_, _, usize>(channel, message)
            .await
            .change_context(crate::errors::RedisError::PublishError)
    }
}

// ─── Connection pool ─────────────────────────────────────────────────────────

pub struct RedisConnectionPool {
    pub pool: RedisConn,
    pub key_prefix: String,
    pub config: Arc<RedisConfig>,
    pub subscriber: Arc<SubscriberClient>,
    pub publisher: Arc<PublisherClient>,
    pub is_redis_available: Arc<atomic::AtomicBool>,
    pub event_emitter: Arc<dyn ExternalServiceEventEmitter>,
}

/// A request-scoped Redis handle.
///
/// Wraps the shared [`RedisConnectionPool`] and carries the request ID of the
/// execution that created it, so per-roundtrip events can be correlated back to
/// the originating API request.
#[derive(Clone)]
pub struct RedisConnectionWithContext {
    pub redis_conn: Arc<RedisConnectionPool>,
    pub request_id: Option<String>,
}

impl RedisConnectionWithContext {
    pub fn new(pool: Arc<RedisConnectionPool>, context: &dyn RequestContext) -> Self {
        Self {
            redis_conn: pool,
            request_id: context.request_id().map(str::to_owned),
        }
    }

    pub fn new_without_context(pool: Arc<RedisConnectionPool>) -> Self {
        Self {
            redis_conn: pool,
            request_id: None,
        }
    }
}

impl RedisConnectionPool {
    /// Create a new Redis connection
    pub async fn new_without_event_emitter(
        conf: &crate::types::RedisSettings,
    ) -> CustomResult<Self, crate::errors::RedisError> {
        Self::new(conf, Arc::new(NoOpEventEmitter)).await
    }

    pub async fn new(
        conf: &crate::types::RedisSettings,
        event_emitter: Arc<dyn ExternalServiceEventEmitter>,
    ) -> CustomResult<Self, crate::errors::RedisError> {
        let (pool, subscriber, publisher) = match conf.cluster_enabled {
            true => {
                let nodes = conf.normalize_cluster_urls();

                let mut pool_builder = conf.build_cluster_client_builder(nodes.clone())?;

                if conf.max_in_flight_commands > 0 {
                    pool_builder =
                        pool_builder.connection_concurrency_limit(conf.max_in_flight_commands);
                }

                let pool_conn = pool_builder
                    .build()
                    .change_context(crate::errors::RedisError::RedisConnectionError)
                    .attach_printable_lazy(|| {
                        format!(
                            "Failed to create Redis cluster client for {}:{}",
                            conf.host, conf.port
                        )
                    })?
                    .get_async_connection()
                    .await
                    .change_context(crate::errors::RedisError::RedisConnectionError)
                    .attach_printable_lazy(|| {
                        format!(
                            "Failed to connect to Redis cluster at {}:{}",
                            conf.host, conf.port
                        )
                    })?;

                let pool = RedisConn::Cluster(pool_conn);

                let publisher_builder = conf.build_cluster_client_builder(nodes)?;

                let publisher_conn = publisher_builder
                    .build()
                    .change_context(crate::errors::RedisError::RedisConnectionError)
                    .attach_printable_lazy(|| {
                        format!(
                            "Failed to create Redis cluster pub/sub client for {}:{}",
                            conf.host, conf.port
                        )
                    })?
                    .get_async_connection()
                    .await
                    .change_context(crate::errors::RedisError::RedisConnectionError)
                    .attach_printable_lazy(|| {
                        format!(
                            "Failed to connect Redis cluster pub/sub at {}:{}",
                            conf.host, conf.port
                        )
                    })?;

                let publisher = Arc::new(PublisherClient::new(RedisConn::Cluster(publisher_conn)));

                let subscriber = Arc::new(SubscriberClient::new(conf).await?);

                (pool, subscriber, publisher)
            }
            false => {
                let client = conf.build_standalone_client().attach_printable_lazy(|| {
                    format!(
                        "Failed to open Redis client for {}:{}",
                        conf.host, conf.port
                    )
                })?;

                let mut pool_config = conf.build_connection_manager_config();

                if conf.max_in_flight_commands > 0 {
                    pool_config = pool_config.set_pipeline_buffer_size(conf.max_in_flight_commands);
                }

                let conn = redis::aio::ConnectionManager::new_with_config(client, pool_config)
                    .await
                    .change_context(crate::errors::RedisError::RedisConnectionError)
                    .attach_printable_lazy(|| {
                        format!("Failed to connect to Redis at {}:{}", conf.host, conf.port)
                    })?;

                let pool = RedisConn::Standalone(conn);

                let base_client = conf.build_standalone_client().attach_printable_lazy(|| {
                    format!(
                        "Failed to open Redis pub/sub client for {}:{}",
                        conf.host, conf.port
                    )
                })?;

                let subscriber = Arc::new(SubscriberClient::new(conf).await?);

                let publisher_conn = redis::aio::ConnectionManager::new(base_client)
                    .await
                    .change_context(crate::errors::RedisError::RedisConnectionError)
                    .attach_printable_lazy(|| {
                        format!(
                            "Failed to create publisher connection for {}:{}",
                            conf.host, conf.port
                        )
                    })?;
                let publisher =
                    Arc::new(PublisherClient::new(RedisConn::Standalone(publisher_conn)));

                (pool, subscriber, publisher)
            }
        };

        let config = RedisConfig::from(conf);

        Ok(Self {
            pool,
            config: Arc::new(config),
            is_redis_available: Arc::new(atomic::AtomicBool::new(true)),
            subscriber,
            publisher,
            key_prefix: String::default(),
            event_emitter,
        })
    }

    pub fn clone(&self, key_prefix: &str) -> Self {
        Self {
            pool: self.pool.clone(),
            key_prefix: key_prefix.to_string(),
            config: Arc::clone(&self.config),
            subscriber: Arc::clone(&self.subscriber),
            publisher: Arc::clone(&self.publisher),
            is_redis_available: Arc::clone(&self.is_redis_available),
            event_emitter: Arc::clone(&self.event_emitter),
        }
    }

    /// Prefix `key` with this pool's tenant key prefix.
    pub fn add_prefix(&self, key: &str) -> String {
        let physical = if self.key_prefix.is_empty() {
            key.to_string()
        } else {
            format!("{}:{}", self.key_prefix, key)
        };
        #[cfg(feature = "deja")]
        if let Some(corr) = deja::replay_key_namespace() {
            return format!("{corr}:{physical}");
        }
        physical
    }

    /// Monitor for connection errors.
    /// When Redis is unreachable for longer than `max_failure_threshold_seconds` seconds,
    /// signals via the oneshot sender and marks redis as unavailable.
    pub async fn on_error(&self, tx: tokio::sync::oneshot::Sender<()>) {
        let check_interval = self
            .config
            .unresponsive_check_interval
            .max(crate::constant::redis_rs_commands::MIN_ERROR_CHECK_INTERVAL_SECS);
        let max_unreachable_secs = self.config.max_failure_threshold_seconds;
        let mut first_failure_at: Option<std::time::Instant> = None;

        loop {
            tokio::time::sleep(std::time::Duration::from_secs(check_interval)).await;
            let mut conn = self.pool.clone();

            // Timeout the ping so we can check threshold frequently,
            // even when ConnectionManager is retrying internally
            let result = tokio::time::timeout(
                std::time::Duration::from_secs(check_interval),
                conn.ping::<String>(),
            )
            .await;

            let ping_ok = matches!(result, Ok(Ok(_)));

            if ping_ok {
                if first_failure_at.is_some() {
                    tracing::info!("Redis connection restored");
                }
                first_failure_at = None;
            } else {
                let now = std::time::Instant::now();
                let first_failure = *first_failure_at.get_or_insert(now);
                let unreachable_secs = now.duration_since(first_failure).as_secs();

                if unreachable_secs >= u64::from(max_unreachable_secs) {
                    tracing::error!(
                        "Redis has been unreachable for {}s (threshold: {}s), shutting down",
                        unreachable_secs,
                        max_unreachable_secs
                    );
                    if let Err(error) = tx.send(()) {
                        tracing::warn!(
                            ?error,
                            "Failed to send shutdown signal — receiver already dropped"
                        );
                    }
                    self.is_redis_available
                        .store(false, atomic::Ordering::SeqCst);
                    break;
                }

                tracing::warn!(
                    "Redis unreachable for {}s (threshold: {}s), reconnecting",
                    unreachable_secs,
                    max_unreachable_secs
                );
            }
        }
    }
}

// ─── RedisSettings helpers (redis-rs backend only) ────────────────────────────

impl crate::types::RedisSettings {
    /// Normalize cluster URLs by prepending the scheme matching the configured
    /// transport security (`redis://`, or `rediss://` when TLS is enabled) if
    /// the scheme is missing.
    pub(crate) fn normalize_cluster_urls(&self) -> Vec<String> {
        self.cluster_urls
            .iter()
            .map(|url| {
                if url.starts_with("redis://") || url.starts_with("rediss://") {
                    url.clone()
                } else {
                    format!("{}://{url}", self.redis_url_scheme())
                }
            })
            .collect()
    }

    /// Convert `reconnect_max_attempts` to `usize`.
    ///
    /// Logs a warning and falls back to [`crate::constant::redis_rs_commands::DEFAULT_RECONNECT_MAX_ATTEMPTS`]
    /// when the value overflows.
    pub(crate) fn reconnect_max_attempts_as_usize(&self) -> usize {
        usize::try_from(self.reconnect_max_attempts).unwrap_or_else(|_| {
            tracing::warn!(
                "reconnect_max_attempts ({}) exceeds usize, using default ({})",
                self.reconnect_max_attempts,
                crate::constant::redis_rs_commands::DEFAULT_RECONNECT_MAX_ATTEMPTS
            );
            crate::constant::redis_rs_commands::DEFAULT_RECONNECT_MAX_ATTEMPTS
        })
    }

    /// The URL scheme matching the configured transport security.
    fn redis_url_scheme(&self) -> &'static str {
        if self.tls_enabled {
            "rediss"
        } else {
            "redis"
        }
    }

    /// Build standalone connection info with RESP3 protocol from host and port.
    pub(crate) fn build_standalone_connection_info(
        &self,
    ) -> CustomResult<redis::ConnectionInfo, crate::errors::RedisError> {
        use error_stack::ResultExt;
        use redis::IntoConnectionInfo;

        let connection_url = format!("{}://{}:{}", self.redis_url_scheme(), self.host, self.port);
        let mut connection_info = connection_url
            .as_str()
            .into_connection_info()
            .change_context(crate::errors::RedisError::RedisConnectionError)?;

        let mut redis_settings = connection_info
            .redis_settings()
            .clone()
            .set_protocol(redis::ProtocolVersion::RESP3);

        if let Some(username) = self.auth_username() {
            redis_settings = redis_settings.set_username(username);
        }
        if let Some(password) = self.auth_password() {
            redis_settings = redis_settings.set_password(password);
        }

        connection_info = connection_info.set_redis_settings(redis_settings);

        Ok(connection_info)
    }

    /// Build a standalone [`redis::Client`] from these settings.
    ///
    /// When a CA certificate file is configured, the client verifies the
    /// server certificate against it instead of the platform's trusted roots.
    pub(crate) fn build_standalone_client(
        &self,
    ) -> CustomResult<redis::Client, crate::errors::RedisError> {
        use error_stack::ResultExt;

        let connection_info = self.build_standalone_connection_info()?;

        match self.read_tls_ca_certificates()? {
            Some(root_cert) => redis::Client::build_with_tls(
                connection_info,
                redis::TlsCertificates {
                    client_tls: None,
                    root_cert: Some(root_cert),
                },
            )
            .change_context(crate::errors::RedisError::RedisConnectionError),
            None => redis::Client::open(connection_info)
                .change_context(crate::errors::RedisError::RedisConnectionError),
        }
    }

    /// Build the connection manager configuration from these settings.
    ///
    /// Sets reconnection retries, minimum delay, and optional response timeout.
    pub(crate) fn build_connection_manager_config(&self) -> redis::aio::ConnectionManagerConfig {
        let mut config = redis::aio::ConnectionManagerConfig::new()
            .set_number_of_retries(self.reconnect_max_attempts_as_usize())
            .set_min_delay(std::time::Duration::from_millis(u64::from(
                self.reconnect_delay,
            )));

        if self.default_command_timeout > 0 {
            config = config.set_response_timeout(Some(std::time::Duration::from_secs(
                self.default_command_timeout,
            )));
        }

        config
    }

    /// Build a cluster client builder with common configuration.
    ///
    /// Sets retries, retry wait, response timeout, and RESP3 protocol.
    pub(crate) fn build_cluster_client_builder(
        &self,
        nodes: Vec<String>,
    ) -> CustomResult<redis::cluster::ClusterClientBuilder, crate::errors::RedisError> {
        let mut builder = redis::cluster::ClusterClient::builder(nodes)
            .retries(self.reconnect_max_attempts)
            .min_retry_wait(u64::from(self.reconnect_delay))
            .response_timeout(std::time::Duration::from_secs(
                self.default_command_timeout.max(1),
            ))
            .use_protocol(redis::ProtocolVersion::RESP3);

        if let Some(username) = self.auth_username() {
            builder = builder.username(username);
        }
        if let Some(password) = self.auth_password() {
            builder = builder.password(password);
        }
        if self.tls_enabled {
            builder = builder.tls(redis::TlsMode::Secure);
            if let Some(root_cert) = self.read_tls_ca_certificates()? {
                builder = builder.certs(redis::TlsCertificates {
                    client_tls: None,
                    root_cert: Some(root_cert),
                });
            }
        }

        Ok(builder)
    }
}

pub struct RedisConfig {
    pub(crate) default_ttl: u32,
    pub(crate) default_stream_read_count: u64,
    pub(crate) default_hash_ttl: u32,
    pub(crate) cluster_enabled: bool,
    pub(crate) unresponsive_check_interval: u64,
    pub(crate) max_failure_threshold_seconds: u32,
}

impl From<&crate::types::RedisSettings> for RedisConfig {
    fn from(config: &crate::types::RedisSettings) -> Self {
        Self {
            default_ttl: config.default_ttl,
            default_stream_read_count: config.stream_read_count,
            default_hash_ttl: config.default_hash_ttl,
            cluster_enabled: config.cluster_enabled,
            unresponsive_check_interval: config.unresponsive_check_interval,
            max_failure_threshold_seconds: config.max_failure_threshold_seconds,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::types::RedisSettings;

    #[test]
    fn test_standalone_connection_uses_plain_tcp_by_default() {
        let settings = RedisSettings::default();
        let connection_info = settings
            .build_standalone_connection_info()
            .expect("failed to build connection info");
        assert!(matches!(
            connection_info.addr(),
            redis::ConnectionAddr::Tcp(..)
        ));
    }

    #[test]
    fn test_standalone_connection_uses_tls_when_enabled() {
        let settings = RedisSettings {
            tls_enabled: true,
            ..RedisSettings::default()
        };
        let connection_info = settings
            .build_standalone_connection_info()
            .expect("failed to build connection info");
        assert!(matches!(
            connection_info.addr(),
            redis::ConnectionAddr::TcpTls {
                insecure: false,
                ..
            }
        ));
    }

    #[test]
    fn test_normalize_cluster_urls_uses_tls_scheme_when_enabled() {
        let settings = RedisSettings {
            tls_enabled: true,
            cluster_urls: vec![
                "127.0.0.1:7000".to_string(),
                "rediss://127.0.0.1:7001".to_string(),
            ],
            ..RedisSettings::default()
        };
        assert_eq!(
            settings.normalize_cluster_urls(),
            vec![
                "rediss://127.0.0.1:7000".to_string(),
                "rediss://127.0.0.1:7001".to_string(),
            ]
        );
    }

    #[test]
    fn test_normalize_cluster_urls_keeps_existing_schemes() {
        let settings = RedisSettings {
            cluster_urls: vec![
                "127.0.0.1:7000".to_string(),
                "redis://127.0.0.1:7001".to_string(),
                "rediss://127.0.0.1:7002".to_string(),
            ],
            ..RedisSettings::default()
        };
        assert_eq!(
            settings.normalize_cluster_urls(),
            vec![
                "redis://127.0.0.1:7000".to_string(),
                "redis://127.0.0.1:7001".to_string(),
                "rediss://127.0.0.1:7002".to_string(),
            ]
        );
    }
}
