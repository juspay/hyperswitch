#[cfg(all(feature = "stripe", feature = "v1"))]
pub mod compatibility;
pub mod configs;
pub mod connection;
pub mod connector;
pub mod consts;
pub mod core;
pub mod cors;
pub mod db;
#[cfg(feature = "deja")]
pub mod deja_boot;
pub mod env;
pub mod locale;
pub(crate) mod macros;

pub mod routes;
pub mod workflows;

#[cfg(feature = "olap")]
pub mod analytics;
pub mod analytics_validator;
pub mod events;
pub mod middleware;
pub mod services;
pub mod types;
pub mod utils;

use actix_web::{
    body::MessageBody,
    dev::{Server, ServerHandle, ServiceFactory, ServiceRequest},
    middleware::ErrorHandlers,
};
use http::StatusCode;
use hyperswitch_interfaces::secrets_interface::secret_state::SecuredSecret;
use router_env::tracing::Instrument;
use routes::{AppState, SessionState};
use storage_impl::errors::ApplicationResult;
use tokio::sync::{mpsc, oneshot};

pub use self::env::logger;
pub(crate) use self::macros::*;
use crate::{configs::settings, core::errors};

#[cfg(feature = "deja")]
struct SuperpositionDejaRecordingSampler {
    superposition_service: std::sync::Arc<external_services::superposition::SuperpositionClient>,
    superposition_enabled: bool,
    record_key: String,
    timeout_ms: u64,
    /// Decision when the sampling source cannot answer (superposition
    /// disabled, lookup error, or timeout): `true` → don't record
    /// (production-safe default), `false` → record (demo/dev rigs that must
    /// never silently produce an empty tape).
    fail_closed: bool,
}

#[cfg(feature = "deja")]
impl router_env::request_id::RequestRecordingSampler for SuperpositionDejaRecordingSampler {
    fn should_record(
        &self,
        facts: router_env::request_id::RequestRecordingFacts,
    ) -> router_env::request_id::RequestRecordingSamplerFuture<'_> {
        // No sampling source to consult: the configured failure default
        // decides, exactly as it does for lookup errors and timeouts below.
        // This is a process-lifetime condition, so it warns once.
        let failure_default = !self.fail_closed;
        if !self.superposition_enabled {
            static NO_SAMPLING_SOURCE: std::sync::Once = std::sync::Once::new();
            NO_SAMPLING_SOURCE.call_once(|| {
                router_env::logger::warn!(
                    failure_default,
                    "Deja recording sampler has no sampling source (Superposition is not \
                     configured); every request resolves to the configured failure default"
                );
            });
            return Box::pin(async move { failure_default });
        }

        let superposition_service = std::sync::Arc::clone(&self.superposition_service);
        let record_key = self.record_key.clone();
        let timeout_ms = self.timeout_ms.max(1);
        Box::pin(async move {
            let context = external_services::superposition::ConfigContext::new()
                .with("method", &facts.method)
                .with("path", &facts.path);
            let lookup = superposition_service.get_config_value::<bool>(
                &record_key,
                Some(&context),
                Some(&facts.request_id),
            );

            match tokio::time::timeout(std::time::Duration::from_millis(timeout_ms), lookup).await {
                Ok(Ok(decision)) => decision,
                Ok(Err(error)) => {
                    router_env::logger::warn!(
                        error = ?error,
                        request_id = %facts.request_id,
                        failure_default,
                        "Failed to resolve Deja recording sampler decision; using configured failure default"
                    );
                    failure_default
                }
                Err(_elapsed) => {
                    router_env::logger::warn!(
                        timeout_ms,
                        request_id = %facts.request_id,
                        failure_default,
                        "Timed out resolving Deja recording sampler decision; using configured failure default"
                    );
                    failure_default
                }
            }
        })
    }
}

#[cfg(feature = "mimalloc")]
#[global_allocator]
static ALLOC: mimalloc::MiMalloc = mimalloc::MiMalloc;

// Import translate fn in root
use crate::locale::{_rust_i18n_t, _rust_i18n_try_translate};

/// Header Constants
pub mod headers {
    pub const ACCEPT: &str = "Accept";
    pub const ACCEPT_LANGUAGE: &str = "Accept-Language";
    pub const KEY: &str = "key";
    pub const API_KEY: &str = "API-KEY";
    pub const APIKEY: &str = "apikey";
    pub const X_CC_API_KEY: &str = "X-CC-Api-Key";
    pub const API_TOKEN: &str = "Api-Token";
    pub const AUTHORIZATION: &str = "Authorization";
    pub const CONTENT_TYPE: &str = "Content-Type";
    pub const DATE: &str = "Date";
    pub const IDEMPOTENCY_KEY: &str = "Idempotency-Key";
    pub const NONCE: &str = "nonce";
    pub const TIMESTAMP: &str = "Timestamp";
    pub const TOKEN: &str = "token";
    pub const USER_AGENT: &str = "User-Agent";
    pub const X_API_KEY: &str = "X-API-KEY";
    pub const X_API_VERSION: &str = "X-ApiVersion";
    pub const X_FORWARDED_FOR: &str = "X-Forwarded-For";
    pub const X_MERCHANT_ID: &str = "X-Merchant-Id";
    pub const X_INTERNAL_API_KEY: &str = "X-Internal-Api-Key";
    pub const X_ORGANIZATION_ID: &str = "X-Organization-Id";
    pub const X_LOGIN: &str = "X-Login";
    pub const X_TRANS_KEY: &str = "X-Trans-Key";
    pub const X_VERSION: &str = "X-Version";
    pub const X_CC_VERSION: &str = "X-CC-Version";
    pub const X_ACCEPT_VERSION: &str = "X-Accept-Version";
    pub const X_DATE: &str = "X-Date";
    pub const X_WEBHOOK_SIGNATURE: &str = "X-Webhook-Signature-512";
    pub const X_REQUEST_ID: &str = "X-Request-Id";
    pub const X_PROFILE_ID: &str = "X-Profile-Id";
    pub const STRIPE_COMPATIBLE_WEBHOOK_SIGNATURE: &str = "Stripe-Signature";
    pub const STRIPE_COMPATIBLE_CONNECT_ACCOUNT: &str = "Stripe-Account";
    pub const X_CLIENT_VERSION: &str = "X-Client-Version";
    pub const X_CLIENT_SOURCE: &str = "X-Client-Source";
    pub const X_PAYMENT_CONFIRM_SOURCE: &str = "X-Payment-Confirm-Source";
    pub const CONTENT_LENGTH: &str = "Content-Length";
    pub const BROWSER_NAME: &str = "x-browser-name";
    pub const X_CLIENT_PLATFORM: &str = "x-client-platform";
    pub const X_MERCHANT_DOMAIN: &str = "x-merchant-domain";
    pub const X_APP_ID: &str = "x-app-id";
    pub const X_REDIRECT_URI: &str = "x-redirect-uri";
    pub const X_TENANT_ID: &str = "x-tenant-id";
    pub const X_FINGERPRINT_ID: &str = "x-fingerprint-id";
    pub const X_CLIENT_SECRET: &str = "X-Client-Secret";
    pub const X_CUSTOMER_ID: &str = "X-Customer-Id";
    pub const X_CONNECTED_MERCHANT_ID: &str = "x-connected-merchant-id";
    // Header value for X_CONNECTOR_HTTP_STATUS_CODE differs by version.
    // Constant name is kept the same for consistency across versions.
    #[cfg(feature = "v1")]
    pub const X_CONNECTOR_HTTP_STATUS_CODE: &str = "connector_http_status_code";
    #[cfg(feature = "v2")]
    pub const X_CONNECTOR_HTTP_STATUS_CODE: &str = "x-connector-http-status-code";

    pub const X_REFERENCE_ID: &str = "X-Reference-Id";
}

pub mod pii {
    //! Personal Identifiable Information protection.

    pub(crate) use common_utils::pii::Email;
    #[doc(inline)]
    pub use hyperswitch_masking::*;
}

pub fn mk_app(
    state: AppState,
    request_body_limit: usize,
) -> actix_web::App<
    impl ServiceFactory<
        ServiceRequest,
        Config = (),
        Response = actix_web::dev::ServiceResponse<impl MessageBody>,
        Error = actix_web::Error,
        InitError = (),
    >,
> {
    // The recording sampler exists exactly when the process records: record
    // mode always consults the sampling source per request, every other mode
    // has nothing to sample.
    #[cfg(feature = "deja")]
    let deja_recording_sampler: Option<
        std::sync::Arc<dyn router_env::request_id::RequestRecordingSampler>,
    > = matches!(state.conf.deja.mode, settings::DejaMode::Record).then(|| {
        // `validate()` is a configuration check, not a reachability one; it
        // catches a record-mode deployment with no sampling source at all.
        let superposition_enabled = state.conf.superposition.get_inner().validate().is_ok();
        if !superposition_enabled {
            router_env::logger::error!(
                fail_closed = state.conf.deja.sampler.fail_closed,
                "Deja is in record mode but Superposition is not configured; the recording \
                 sampler has no policy to consult and every request will resolve to the \
                 configured failure default"
            );
        }
        let sampler: std::sync::Arc<dyn router_env::request_id::RequestRecordingSampler> =
            std::sync::Arc::new(SuperpositionDejaRecordingSampler {
                superposition_service: state.superposition_service.clone(),
                superposition_enabled,
                record_key: state
                    .conf
                    .deja
                    .sampler
                    .record_key
                    .as_deref()
                    .filter(|record_key| !record_key.is_empty())
                    .unwrap_or("deja_record")
                    .to_owned(),
                timeout_ms: state.conf.deja.sampler.timeout_ms,
                fail_closed: state.conf.deja.sampler.fail_closed,
            });
        sampler
    });

    let mut server_app = get_application_builder(
        request_body_limit,
        state.conf.cors.clone(),
        state.conf.trace_header.clone(),
        #[cfg(feature = "deja")]
        deja_recording_sampler,
    );

    #[cfg(feature = "dummy_connector")]
    {
        use routes::DummyConnector;
        server_app = server_app.service(DummyConnector::server(state.clone()));
    }

    #[cfg(any(feature = "olap", feature = "oltp"))]
    {
        #[cfg(feature = "olap")]
        {
            // This is a more specific route as compared to `MerchantConnectorAccount`
            // so it is registered before `MerchantConnectorAccount`.
            #[cfg(feature = "v1")]
            {
                server_app = server_app
                    .service(routes::ProfileNew::server(state.clone()))
                    .service(routes::Forex::server(state.clone()))
                    .service(routes::ProfileAcquirer::server(state.clone()));
            }

            server_app = server_app.service(routes::Profile::server(state.clone()));
        }
        #[cfg(all(feature = "olap", feature = "v1"))]
        {
            server_app = server_app.service(routes::HierarchicalResources::server(state.clone()));
        }
        #[cfg(feature = "olap")]
        {
            server_app = server_app.service(routes::IpAllowlist::server(state.clone()));
        }
        server_app = server_app
            .service(routes::Payments::server(state.clone()))
            .service(routes::Customers::server(state.clone()))
            .service(routes::Configs::server(state.clone()))
            .service(routes::MerchantConnectorAccount::server(state.clone()))
            .service(routes::RelayWebhooks::server(state.clone()))
            .service(routes::Webhooks::server(state.clone()))
            .service(routes::Hypersense::server(state.clone()))
            .service(routes::ExternalService::server(state.clone()))
            .service(routes::Relay::server(state.clone()))
            .service(routes::ThreeDsDecisionRule::server(state.clone()));

        #[cfg(feature = "oltp")]
        {
            server_app = server_app.service(routes::PaymentMethods::server(state.clone()));
        }

        #[cfg(all(feature = "v2", feature = "oltp"))]
        {
            server_app = server_app
                .service(routes::PaymentMethodSession::server(state.clone()))
                .service(routes::Refunds::server(state.clone()));
        }
        #[cfg(all(feature = "v2", feature = "oltp", feature = "tokenization_v2"))]
        {
            server_app = server_app.service(routes::Tokenization::server(state.clone()));
        }
        #[cfg(feature = "v1")]
        {
            server_app = server_app
                .service(routes::Refunds::server(state.clone()))
                .service(routes::Mandates::server(state.clone()))
                .service(routes::Authentication::server(state.clone()))
                .service(routes::SdkConfig::server(state.clone()))
                .service(routes::SuperpositionProxy::server(state.clone()))
                .service(routes::OfferEngine::server(state.clone()));
        }
    }

    #[cfg(all(feature = "oltp", feature = "v2"))]
    {
        server_app = server_app.service(routes::ClientSecret::server(state.clone()))
    }
    #[cfg(all(feature = "oltp", feature = "v1"))]
    {
        server_app = server_app.service(routes::Poll::server(state.clone()))
    }
    #[cfg(all(feature = "oltp", feature = "v1"))]
    {
        server_app = server_app.service(routes::TelephoneOrder::server(state.clone()))
    }

    #[cfg(feature = "olap")]
    {
        server_app = server_app
            .service(routes::Organization::server(state.clone()))
            .service(routes::MerchantAccount::server(state.clone()))
            .service(routes::User::server(state.clone()))
            .service(routes::ApiKeys::server(state.clone()))
            .service(routes::Routing::server(state.clone()))
            .service(routes::UnifiedConnectorService::server(state.clone()));

        #[cfg(all(feature = "olap", any(feature = "v1", feature = "v2")))]
        {
            server_app = server_app.service(routes::Verify::server(state.clone()));
        }

        #[cfg(feature = "v1")]
        {
            server_app = server_app
                .service(routes::Files::server(state.clone()))
                .service(routes::Disputes::server(state.clone()))
                .service(routes::Blocklist::server(state.clone()))
                .service(routes::CardIssuers::server(state.clone()))
                .service(routes::Subscription::server(state.clone()))
                .service(routes::Gsm::server(state.clone()))
                .service(routes::ApplePayCertificatesMigration::server(state.clone()))
                .service(routes::PaymentLink::server(state.clone()))
                .service(routes::ConnectorOnboarding::server(state.clone()))
                .service(routes::Analytics::server(state.clone()))
                .service(routes::WebhookEvents::server(state.clone()))
                .service(routes::FeatureMatrix::server(state.clone()))
                .service(routes::Embedded::server(state.clone()));
        }

        #[cfg(feature = "v2")]
        {
            server_app = server_app
                .service(routes::UserDeprecated::server(state.clone()))
                .service(routes::ProcessTrackerDeprecated::server(state.clone()))
                .service(routes::ProcessTracker::server(state.clone()))
                .service(routes::Gsm::server(state.clone()))
                .service(routes::RevenueRecovery::server(state.clone()))
                .service(routes::Analytics::server(state.clone()));
        }
    }

    #[cfg(all(feature = "payouts", feature = "v1"))]
    {
        server_app = server_app
            .service(routes::Payouts::server(state.clone()))
            .service(routes::PayoutLink::server(state.clone()));
    }

    #[cfg(all(feature = "stripe", feature = "v1"))]
    {
        server_app = server_app
            .service(routes::StripeApis::server(state.clone()))
            .service(routes::Cards::server(state.clone()));
    }

    #[cfg(all(feature = "oltp", feature = "v2"))]
    {
        server_app = server_app.service(routes::Proxy::server(state.clone()));
    }

    server_app = server_app.service(routes::Cache::server(state.clone()));
    server_app = server_app.service(routes::Health::server(state.clone()));
    // Registered at the end because this entry has an empty scope
    #[cfg(feature = "olap")]
    {
        server_app = server_app.service(routes::Oidc::server(state.clone()));
    }
    server_app
}

/// Starts the server
///
/// # Panics
///
///  Unwrap used because without the value we can't start the server
#[allow(clippy::expect_used, clippy::unwrap_used)]
pub async fn start_server(
    conf: settings::Settings<SecuredSecret>,
    service_name: &'static str,
) -> ApplicationResult<Server> {
    logger::debug!(startup_config=?conf);
    untrusted_input::enforce_rules(
        conf.untrusted_input
            .request
            .enforced_rules
            .clone()
            .unwrap_or_default(),
    );
    let server = conf.server.clone();
    let (tx, rx) = oneshot::channel();
    let api_client = Box::new(services::ProxyClient::new(&conf.proxy).map_err(|error| {
        errors::ApplicationError::ApiClientError(error.current_context().clone())
    })?);
    let state = Box::pin(AppState::new(conf, tx, api_client, service_name)).await;
    core::configs::payment_callback::PaymentCallbackConfig::validate_at_startup(&state)
        .await
        .map_err(|error| {
            errors::ApplicationError::InvalidConfigurationValueError(format!("{error:?}"))
        })?;
    #[cfg(feature = "v1")]
    core::configs::connector_webhook_token::ConnectorWebhookTokenConfig::validate_at_startup(
        &state,
    )
    .await
    .map_err(|error| {
        errors::ApplicationError::InvalidConfigurationValueError(format!("{error:?}"))
    })?;

    // Spawn a thread for collecting metrics at fixed intervals. It has to run against the
    // caches the state built, not a set of its own.
    routes::metrics::bg_metrics_collector::spawn_metrics_collector(
        state
            .conf
            .log
            .telemetry
            .bg_metrics_collection_interval_in_secs,
        std::sync::Arc::clone(&state.caches),
        &state.task_registry,
    )
    .await;

    let task_registry = state.task_registry.clone();

    let request_body_limit = server.request_body_limit;

    let server_builder =
        actix_web::HttpServer::new(move || mk_app(state.clone(), request_body_limit))
            .bind((server.host.as_str(), server.port))?
            .workers(server.workers)
            .shutdown_timeout(server.shutdown_timeout)
            .keep_alive(Some(std::time::Duration::from_secs(server.keep_alive)))
            .client_request_timeout(std::time::Duration::from_millis(
                server.client_request_timeout,
            ))
            .client_disconnect_timeout(std::time::Duration::from_millis(
                server.client_disconnect_timeout,
            ));

    #[cfg(feature = "tls")]
    let server = match server.tls {
        None => server_builder.run(),
        Some(tls_conf) => {
            let cert_file =
                &mut std::io::BufReader::new(std::fs::File::open(tls_conf.certificate).map_err(
                    |err| errors::ApplicationError::InvalidConfigurationValueError(err.to_string()),
                )?);
            let key_file =
                &mut std::io::BufReader::new(std::fs::File::open(tls_conf.private_key).map_err(
                    |err| errors::ApplicationError::InvalidConfigurationValueError(err.to_string()),
                )?);

            let cert_chain = rustls_pemfile::certs(cert_file)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|err| {
                    errors::ApplicationError::InvalidConfigurationValueError(err.to_string())
                })?;

            let mut keys = rustls_pemfile::pkcs8_private_keys(key_file)
                .map(|key| key.map(rustls::pki_types::PrivateKeyDer::Pkcs8))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|err| {
                    errors::ApplicationError::InvalidConfigurationValueError(err.to_string())
                })?;

            // exit if no keys could be parsed
            if keys.is_empty() {
                return Err(errors::ApplicationError::InvalidConfigurationValueError(
                    "Could not locate PKCS8 private keys.".into(),
                ));
            }

            let config_builder = rustls::ServerConfig::builder().with_no_client_auth();
            let config = config_builder
                .with_single_cert(cert_chain, keys.remove(0))
                .map_err(|err| {
                    errors::ApplicationError::InvalidConfigurationValueError(err.to_string())
                })?;

            server_builder
                .bind_rustls_0_23(
                    (tls_conf.host.unwrap_or(server.host).as_str(), tls_conf.port),
                    config,
                )?
                .run()
        }
    };

    #[cfg(not(feature = "tls"))]
    let server = server_builder.run();

    if let Err(error) = task_registry
        .spawn_reporting(
            common_utils::tasks::TaskId::RedisErrorReceiver,
            receiver_for_error(rx, server.handle()),
        )
        .await
    {
        logger::error!(?error, "Failed to register the redis error receiver");
    }

    // A critical background task dying escalates to a graceful stop of this
    // server, so the orchestrator replaces the instance instead of it running
    // on without the dead task.
    let mut escalation_server = server.handle();
    let _task_handle = tokio::spawn(
        async move {
            task_registry.escalated().await;
            logger::error!("A critical background task died; stopping the server");
            escalation_server.stop_server().await;
        }
        .in_current_span(),
    );

    Ok(server)
}

// TODO: belt-and-braces alongside task supervision. The redis watchdog is registered
// as a critical task, so its exit after signalling redis-down already escalates to
// the same stop through the registry; this oneshot path stays as the battle-tested
// fallback until supervision has soaked in production, then it can be removed.
pub async fn receiver_for_error(rx: oneshot::Receiver<()>, mut server: impl Stop) {
    match rx.await {
        Ok(_) => {
            logger::error!("The redis server failed ");
            server.stop_server().await;
        }
        Err(err) => {
            logger::error!("Channel receiver error: {err}");
        }
    }
}

#[async_trait::async_trait]
pub trait Stop {
    async fn stop_server(&mut self);
}

#[async_trait::async_trait]
impl Stop for ServerHandle {
    async fn stop_server(&mut self) {
        let _ = self.stop(true).await;
    }
}
#[async_trait::async_trait]
impl Stop for mpsc::Sender<()> {
    async fn stop_server(&mut self) {
        let _ = self.send(()).await.map_err(|err| logger::error!("{err}"));
    }
}

pub fn get_application_builder(
    request_body_limit: usize,
    cors: settings::CorsSettings,
    trace_header: settings::TraceHeaderConfig,
    #[cfg(feature = "deja")] deja_recording_sampler: Option<
        std::sync::Arc<dyn router_env::request_id::RequestRecordingSampler>,
    >,
) -> actix_web::App<
    impl ServiceFactory<
        ServiceRequest,
        Config = (),
        Response = actix_web::dev::ServiceResponse<impl MessageBody>,
        Error = actix_web::Error,
        InitError = (),
    >,
> {
    let json_cfg = actix_web::web::JsonConfig::default()
        .limit(request_body_limit)
        .content_type_required(true)
        .error_handler(utils::error_parser::custom_json_error_handler);

    let multipart_cfg = actix_multipart::form::MultipartFormConfig::default()
        .memory_limit(consts::MULTIPART_MEMORY_LIMIT);

    let request_identifier = router_env::RequestIdentifier::new(&trace_header.header_name)
        .use_incoming_id({
            #[cfg(feature = "deja")]
            {
                if deja::replay_is_active() {
                    router_env::IdReuse::UseIncoming
                } else {
                    trace_header.id_reuse_strategy
                }
            }
            #[cfg(not(feature = "deja"))]
            {
                trace_header.id_reuse_strategy
            }
        });

    #[cfg(feature = "deja")]
    let request_identifier = match deja_recording_sampler {
        Some(sampler) => request_identifier.with_recording_sampler(sampler),
        None => request_identifier,
    };

    actix_web::App::new()
        .app_data(json_cfg)
        .app_data(multipart_cfg)
        .wrap(ErrorHandlers::new().handler(
            StatusCode::NOT_FOUND,
            errors::error_handlers::custom_error_handlers,
        ))
        .wrap(ErrorHandlers::new().handler(
            StatusCode::METHOD_NOT_ALLOWED,
            errors::error_handlers::custom_error_handlers,
        ))
        .wrap(middleware::default_response_headers())
        .wrap(cors::cors(cors))
        // this middleware works only for Http1.1 requests
        .wrap(middleware::Http400RequestDetailsLogger)
        .wrap(middleware::AddAcceptLanguageHeader)
        .wrap(middleware::RequestResponseMetrics)
        .wrap(middleware::LogSpanInitializer)
        .wrap(router_env::tracing_actix_web::TracingLogger::<
            router_env::CustomRootSpanBuilder,
        >::new())
        .wrap(request_identifier)
}
