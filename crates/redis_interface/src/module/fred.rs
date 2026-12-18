//! Fred backend implementation for the redis_interface crate.
//!
//! This module contains the connection pool, subscriber, and publisher
//! implementations using the `fred` crate.

pub mod commands;
pub mod types;

use std::sync::{atomic, Arc};

use common_utils::{
    errors::CustomResult,
    external_service::{ExternalServiceEventEmitter, NoOpEventEmitter},
    request_context::RequestContext,
};
use error_stack::ResultExt;
use fred::{
    clients::Transaction,
    interfaces::{ClientLike, EventInterface, PubsubInterface},
    prelude::TransactionInterface,
    rustls,
};
use tracing::Instrument;

use crate::types::RedisValue;

// ─── RedisClient (publisher) ────────────────────────────────────────────────

pub struct RedisClient {
    inner: fred::prelude::RedisClient,
}

impl RedisClient {
    pub async fn new(
        config: fred::types::RedisConfig,
        reconnect_policy: fred::types::ReconnectPolicy,
        perf: fred::types::PerformanceConfig,
    ) -> CustomResult<Self, crate::errors::RedisError> {
        let client =
            fred::prelude::RedisClient::new(config, Some(perf), None, Some(reconnect_policy));
        client.connect();
        client
            .wait_for_connect()
            .await
            .change_context(crate::errors::RedisError::RedisConnectionError)?;
        Ok(Self { inner: client })
    }

    pub async fn publish(
        &self,
        channel: &str,
        message: RedisValue,
    ) -> CustomResult<usize, crate::errors::RedisError> {
        self.inner
            .publish(channel, message.into_inner())
            .await
            .change_context(crate::errors::RedisError::PublishError)
    }
}

impl std::ops::Deref for RedisClient {
    type Target = fred::prelude::RedisClient;
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

// ─── SubscriberClient ────────────────────────────────────────────────────────

/// Represents a message received from a pub/sub channel.
#[derive(Clone, Debug)]
pub struct PubSubMessage {
    pub channel: String,
    pub value: RedisValue,
}

pub struct SubscriberClient {
    inner: fred::clients::SubscriberClient,
    pub is_subscriber_handler_spawned: Arc<atomic::AtomicBool>,
    /// Guards the keepalive task the application spawns on this subscriber, the same
    /// way `is_subscriber_handler_spawned` guards the message handler. Never reset:
    /// the keepalive loop never exits.
    pub is_keepalive_spawned: Arc<atomic::AtomicBool>,
    /// The single consuming end of the message channel (unbounded mpsc, matching the
    /// redis-rs backend). The handler locks it for as long as it runs; a respawned
    /// handler re-locks it and resumes from the queue, so no message is lost across a
    /// handler restart. The forwarder task owns the only sender, so the forwarder
    /// exiting closes the channel and the handler sees the end of the stream instead
    /// of starving silently. fred's own channel feeding the forwarder remains a
    /// broadcast (fixed by fred's API); its drops surface as `MessagesDropped`
    /// connection events.
    message_receiver: tokio::sync::Mutex<tokio::sync::mpsc::UnboundedReceiver<PubSubMessage>>,
    connection_event_sender:
        tokio::sync::broadcast::Sender<crate::types::SubscriberConnectionEvent>,
}

/// Capacity of the connection-event channel. Events are rare (one per connection
/// drop/reconnect), and a receiver that lags merely collapses several "delivery was
/// interrupted" signals into one, so a small buffer suffices.
const CONNECTION_EVENT_CHANNEL_CAPACITY: usize = 16;

impl SubscriberClient {
    pub async fn new(
        config: fred::types::RedisConfig,
        reconnect_policy: fred::types::ReconnectPolicy,
        perf: fred::types::PerformanceConfig,
    ) -> CustomResult<Self, crate::errors::RedisError> {
        let client =
            fred::clients::SubscriberClient::new(config, Some(perf), None, Some(reconnect_policy));
        client.connect();
        client
            .wait_for_connect()
            .await
            .change_context(crate::errors::RedisError::RedisConnectionError)?;
        let (message_sender, message_receiver) =
            tokio::sync::mpsc::unbounded_channel::<PubSubMessage>();
        let (connection_event_sender, _) =
            tokio::sync::broadcast::channel(CONNECTION_EVENT_CHANNEL_CAPACITY);

        // Auto-spawn the message forwarding task, just like the redis-rs backend.
        // This reads from fred's internal message broadcast and forwards to our
        // unbounded message channel, so callers can use `message_receiver()`.
        let fred_rx = client.message_rx();
        tokio::spawn(
            Self::forward_messages(fred_rx, message_sender, connection_event_sender.clone())
                .in_current_span(),
        );

        // Bridge fred's connection-lifecycle notifications into connection events, so
        // the application can recover from delivery gaps. Subscribed after
        // `wait_for_connect`, so the reconnect notification fred also emits on first
        // connecting is normally not observed; racing into it is harmless — it only
        // signals a flush of still-empty caches.
        let error_rx = client.error_rx();
        let reconnect_rx = client.reconnect_rx();
        tokio::spawn(
            Self::forward_connection_events(
                error_rx,
                reconnect_rx,
                connection_event_sender.clone(),
            )
            .in_current_span(),
        );

        Ok(Self {
            inner: client,
            is_subscriber_handler_spawned: Arc::new(atomic::AtomicBool::new(false)),
            is_keepalive_spawned: Arc::new(atomic::AtomicBool::new(false)),
            message_receiver: tokio::sync::Mutex::new(message_receiver),
            connection_event_sender,
        })
    }

    /// Background task that reads from fred's internal message stream and
    /// forwards each message to the unbounded message channel.
    ///
    /// fred's internal channel is a broadcast (fixed by fred's API), so it can drop
    /// messages under lag; that is the fred backend's only remaining channel-loss
    /// point, and it is surfaced as a `MessagesDropped` connection event so the
    /// keepalive flushes the caches. From here on the path is lossless.
    async fn forward_messages(
        mut fred_rx: tokio::sync::broadcast::Receiver<fred::types::Message>,
        message_sender: tokio::sync::mpsc::UnboundedSender<PubSubMessage>,
        connection_event_sender: tokio::sync::broadcast::Sender<
            crate::types::SubscriberConnectionEvent,
        >,
    ) {
        loop {
            match fred_rx.recv().await {
                Ok(msg) => {
                    let channel = msg.channel.to_string();
                    let value = RedisValue::new(msg.value);
                    if let Err(error) = message_sender.send(PubSubMessage { channel, value }) {
                        // Only possible if the receiver itself was dropped — which
                        // should not happen while the SubscriberClient is alive.
                        tracing::error!(
                            ?error,
                            "Failed to forward pub/sub message — message receiver dropped"
                        );
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(count)) => {
                    // The dropped messages are unrecoverable — pub/sub has no replay —
                    // and their keys are unknowable. Alertable (error level + lag
                    // metric), and the connection event lets the keepalive flush the
                    // caches so reads repopulate.
                    #[cfg(feature = "metrics")]
                    crate::metrics::IMC_PUBSUB_LAG_EVENTS
                        .add(1, router_env::metric_attributes!(("hop", "push")));
                    tracing::error!(count, "Push receiver lagged — dropped messages");
                    let _ = connection_event_sender
                        .send(crate::types::SubscriberConnectionEvent::MessagesDropped);
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                    break;
                }
            }
        }
        tracing::error!(
            "Push channel closed — connection dropped permanently; subscriber forwarder \
             task exiting, no further messages will be received"
        );
    }

    /// Background task bridging fred's connection-lifecycle notifications into
    /// [`SubscriberConnectionEvent`](crate::types::SubscriberConnectionEvent)s, so a
    /// delivery gap is observable even when it opens and closes between two keepalive
    /// pings (fred reconnects on its own, so a short outage may never fail a ping).
    async fn forward_connection_events(
        mut error_rx: tokio::sync::broadcast::Receiver<fred::error::RedisError>,
        mut reconnect_rx: tokio::sync::broadcast::Receiver<fred::types::Server>,
        connection_event_sender: tokio::sync::broadcast::Sender<
            crate::types::SubscriberConnectionEvent,
        >,
    ) {
        loop {
            let event = tokio::select! {
                error = error_rx.recv() => match error {
                    Ok(error) => {
                        tracing::error!(
                            ?error,
                            "Subscriber connection error — pub/sub delivery interrupted \
                             until the connection recovers"
                        );
                        crate::types::SubscriberConnectionEvent::Disconnected
                    }
                    // A lagged receiver still knows events occurred, which is all that
                    // matters here.
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        crate::types::SubscriberConnectionEvent::Disconnected
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                },
                server = reconnect_rx.recv() => match server {
                    Ok(server) => {
                        tracing::error!(
                            ?server,
                            "Subscriber reconnected — anything published during the \
                             outage was lost"
                        );
                        crate::types::SubscriberConnectionEvent::Reconnected
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        crate::types::SubscriberConnectionEvent::Reconnected
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                },
            };
            // No receivers is fine: nothing has subscribed to connection events.
            let _ = connection_event_sender.send(event);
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

    pub async fn subscribe(&self, channel: &str) -> CustomResult<(), crate::errors::RedisError> {
        // Spawns a task that will automatically re-subscribe to any channels
        // or channel patterns used by the client (fred-specific).
        self.inner.manage_subscriptions();

        self.inner
            .subscribe(channel)
            .await
            .change_context(crate::errors::RedisError::SubscribeError)
    }

    pub async fn unsubscribe(&self, channel: &str) -> CustomResult<(), crate::errors::RedisError> {
        self.inner
            .unsubscribe(channel)
            .await
            .change_context(crate::errors::RedisError::SubscribeError)
    }

    /// Sends a `PING` over the subscriber's own connection, keeping it warm through
    /// intermediaries that close idle TCP connections and surfacing a dead connection
    /// as a failed command.
    pub async fn ping(&self) -> CustomResult<(), crate::errors::RedisError> {
        self.inner
            .ping::<()>()
            .await
            .change_context(crate::errors::RedisError::RedisConnectionError)
            .attach_printable("Subscriber connection ping failed")
    }
}

impl std::ops::Deref for SubscriberClient {
    type Target = fred::clients::SubscriberClient;
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

// ─── Connection pool ─────────────────────────────────────────────────────────

pub struct RedisConnectionPool {
    pub pool: Arc<fred::prelude::RedisPool>,
    pub key_prefix: String,
    pub config: Arc<RedisConfig>,
    pub subscriber: Arc<SubscriberClient>,
    pub publisher: Arc<RedisClient>,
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

    pub fn get_transaction(&self) -> Transaction {
        self.redis_conn.pool.next().multi()
    }
}

fn redis_tls_client_config(
    root_store: rustls::RootCertStore,
) -> CustomResult<rustls::ClientConfig, crate::errors::RedisError> {
    // Other application dependencies can enable another Rustls provider.
    // Select Fred 8's ring backend locally rather than relying on global state.
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let builder = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .change_context(crate::errors::RedisError::RedisConnectionError)
        .attach_printable("Failed to configure TLS protocol versions for Redis")?;

    Ok(builder
        .with_root_certificates(root_store)
        .with_no_client_auth())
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
        let redis_connection_url = match conf.cluster_enabled {
            true => format!(
                "redis-cluster://{}:{}?{}",
                conf.host,
                conf.port,
                conf.cluster_urls
                    .iter()
                    .flat_map(|url| vec!["&", url])
                    .skip(1)
                    .collect::<String>()
            ),
            false => format!("redis://{}:{}", conf.host, conf.port,),
        };
        let mut config = fred::types::RedisConfig::from_url(&redis_connection_url)
            .change_context(crate::errors::RedisError::RedisConnectionError)?;

        // Fred 8 tried configured and cached cluster nodes when reconnecting.
        // Preserve that behavior instead of adopting Fred 9's new default.
        if let fred::types::ServerConfig::Clustered { policy, .. } = &mut config.server {
            *policy = fred::types::ClusterDiscoveryPolicy::UseCache;
        }

        // ACL / AUTH credentials apply to standalone and cluster alike.
        config.username = conf.auth_username().map(ToOwned::to_owned);
        config.password = conf.auth_password().map(ToOwned::to_owned);

        if conf.tls_enabled {
            let root_store = match conf.read_tls_ca_certificates()? {
                // Verify the server against the CA certificate(s) from the
                // configured PEM file instead of the platform's trusted roots.
                Some(ca_pem) => {
                    use rustls::{
                        pki_types::{pem::PemObject, CertificateDer},
                        RootCertStore,
                    };

                    let certificates = CertificateDer::pem_slice_iter(&ca_pem)
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(|error| {
                            error_stack::report!(crate::errors::RedisError::InvalidConfiguration(
                                format!("Failed to parse the Redis CA certificate file: {error}")
                            ))
                        })?;

                    if certificates.is_empty() {
                        return Err(error_stack::report!(
                            crate::errors::RedisError::InvalidConfiguration(
                                "The Redis CA certificate file contains no PEM certificates"
                                    .to_string()
                            )
                        ));
                    }

                    let mut root_store = RootCertStore::empty();
                    for certificate in certificates {
                        root_store.add(certificate).change_context(
                            crate::errors::RedisError::InvalidConfiguration(
                                "Invalid certificate in the Redis CA certificate file".to_string(),
                            ),
                        )?;
                    }

                    root_store
                }
                // Verify the server against the platform's trusted CA roots.
                None => {
                    let system_certs = rustls_native_certs::load_native_certs()
                        .change_context(crate::errors::RedisError::RedisConnectionError)
                        .attach_printable("Failed to build the TLS configuration for Redis")?;
                    let mut root_store = rustls::RootCertStore::empty();
                    for certificate in system_certs {
                        root_store
                            .add(certificate)
                            .change_context(crate::errors::RedisError::RedisConnectionError)
                            .attach_printable("Failed to build the TLS configuration for Redis")?;
                    }
                    root_store
                }
            };
            let tls_connector =
                fred::types::TlsConnector::from(redis_tls_client_config(root_store)?);
            config.tls = Some(tls_connector.into());
        }

        let perf = fred::types::PerformanceConfig {
            auto_pipeline: conf.auto_pipeline,
            default_command_timeout: std::time::Duration::from_secs(conf.default_command_timeout),
            max_feed_count: conf.max_feed_count,
            backpressure: fred::types::BackpressureConfig {
                disable_auto_backpressure: conf.disable_auto_backpressure,
                max_in_flight_commands: u64::try_from(conf.max_in_flight_commands)
                    .unwrap_or(u64::MAX),
                policy: fred::types::BackpressurePolicy::Drain,
            },
            broadcast_channel_capacity: conf.broadcast_channel_capacity,
        };

        let connection_config = fred::types::ConnectionConfig {
            unresponsive: fred::types::UnresponsiveConfig {
                max_timeout: Some(std::time::Duration::from_secs(conf.unresponsive_timeout)),
                interval: std::time::Duration::from_secs(conf.unresponsive_check_interval),
            },
            ..fred::types::ConnectionConfig::default()
        };

        if !conf.use_legacy_version {
            config.version = fred::types::RespVersion::RESP3;
        }
        config.tracing = fred::types::TracingConfig::new(true);
        config.blocking = fred::types::Blocking::Error;
        let reconnect_policy = fred::types::ReconnectPolicy::new_constant(
            conf.reconnect_max_attempts,
            conf.reconnect_delay,
        );

        let subscriber =
            SubscriberClient::new(config.clone(), reconnect_policy.clone(), perf.clone()).await?;

        let publisher =
            RedisClient::new(config.clone(), reconnect_policy.clone(), perf.clone()).await?;

        let pool = fred::prelude::RedisPool::new(
            config,
            Some(perf),
            Some(connection_config),
            Some(reconnect_policy),
            conf.pool_size,
        )
        .change_context(crate::errors::RedisError::RedisConnectionError)?;

        pool.connect();
        pool.wait_for_connect()
            .await
            .change_context(crate::errors::RedisError::RedisConnectionError)?;

        let config = RedisConfig::from(conf);

        Ok(Self {
            pool: Arc::new(pool),
            config: Arc::new(config),
            is_redis_available: Arc::new(atomic::AtomicBool::new(true)),
            subscriber: Arc::new(subscriber),
            publisher: Arc::new(publisher),
            key_prefix: String::default(),
            event_emitter,
        })
    }

    pub fn clone(&self, key_prefix: &str) -> Self {
        Self {
            pool: Arc::clone(&self.pool),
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
        // Deja replay isolation: during REPLAY, namespace every physical key
        // by the active correlation so each test case's store is isolated — no
        // cross-case collisions and no read-modify-write double-apply, which is
        // what makes it safe to Execute stateful redis ops against the seeded
        // store. The harness seeds each correlation under the same
        // `{correlation}:{physical}` namespace. Inert during record and when no
        // correlation is in scope, so recorded keys and normal operation are
        // unchanged (and for Substitute ops the real command never runs anyway).
        #[cfg(feature = "deja")]
        if let Some(corr) = deja::replay_key_namespace() {
            return format!("{corr}:{physical}");
        }
        physical
    }

    pub async fn on_error(&self, tx: tokio::sync::oneshot::Sender<()>) {
        use futures::StreamExt;
        use tokio_stream::wrappers::BroadcastStream;

        let error_rxs: Vec<BroadcastStream<fred::error::RedisError>> = self
            .pool
            .clients()
            .iter()
            .map(|client| BroadcastStream::new(client.error_rx()))
            .collect();

        let mut error_rx = futures::stream::select_all(error_rxs);
        loop {
            if let Some(Ok(error)) = error_rx.next().await {
                tracing::error!(?error, "Redis protocol or connection error");
                if self.pool.state() == fred::types::ClientState::Disconnected {
                    if tx.send(()).is_err() {
                        tracing::error!("The redis shutdown signal sender failed to signal");
                    }
                    self.is_redis_available
                        .store(false, atomic::Ordering::SeqCst);
                    break;
                }
            }
        }
    }

    pub async fn on_unresponsive(&self) {
        let _ = self.pool.clients().iter().map(|client| {
            client.on_unresponsive(|server| {
                tracing::warn!(redis_server =?server.host, "Redis server is unresponsive");
                Ok(())
            })
        });
    }
}

// ─── RedisConfig ─────────────────────────────────────────────────────────────

pub struct RedisConfig {
    pub(crate) default_ttl: u32,
    pub(crate) default_stream_read_count: u64,
    pub(crate) default_hash_ttl: u32,
    pub(crate) cluster_enabled: bool,
}

impl From<&crate::types::RedisSettings> for RedisConfig {
    fn from(config: &crate::types::RedisSettings) -> Self {
        Self {
            default_ttl: config.default_ttl,
            default_stream_read_count: config.stream_read_count,
            default_hash_ttl: config.default_hash_ttl,
            cluster_enabled: config.cluster_enabled,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::rustls;

    #[test]
    fn redis_tls_client_builds_without_provider_auto_selection() {
        let config = super::redis_tls_client_config(rustls::RootCertStore::empty())
            .expect("Redis TLS config must work even when multiple providers are compiled");
        let server_name = rustls::pki_types::ServerName::try_from("redis.example.com")
            .expect("valid Redis server name");
        let client = rustls::ClientConnection::new(Arc::new(config), server_name)
            .expect("Redis TLS client must use its explicitly configured provider");

        assert!(client.wants_write());
    }
}
