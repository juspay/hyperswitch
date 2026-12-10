pub mod core;
pub mod db;
pub mod domain;
pub mod domain_models;
pub mod errors;
pub mod routes;
pub mod secrets_transformers;
pub mod services;
pub mod settings;
pub mod types;
pub mod utils;

use std::sync::Arc;

use actix_web::{dev::Server, http::StatusCode, middleware::ErrorHandlers, web};
use error_stack::ResultExt;
use hyperswitch_interfaces::secrets_interface::secret_state::SecuredSecret;
use router_env::logger;

pub use crate::routes::AppState;
use crate::services::router_client::RouterClient;

const X_REQUEST_ID: &str = "x-request-id";

pub fn register_routes(cfg: &mut web::ServiceConfig, state: AppState) {
    cfg.service(routes::Health::server(state.clone()));
    cfg.service(routes::Alerts::server(state));
}

pub async fn build_state(
    conf: settings::Settings<SecuredSecret>,
) -> errors::ObservabilityResult<AppState> {
    let secret_management_client = conf
        .secrets_management
        .get_secret_management_client()
        .await
        .change_context(errors::ConfigurationError::SecretsResolutionFailed)?;
    let conf = secrets_transformers::fetch_raw_secrets(conf, &*secret_management_client)
        .await
        .change_context(errors::ConfigurationError::SecretsResolutionFailed)?;
    let store = db::Store::new(conf.database.get_inner()).await?;
    let router_transport = conf.router.as_ref().and_then(|config| {
        match RouterClient::new(config.base_url.clone(), &config.tenant_id, &conf.proxy) {
            Ok(client) => Some(Arc::new(client)),
            Err(_) => {
                logger::error!("Router client unavailable; the deep health check reports it down");
                None
            }
        }
    });
    Ok(AppState {
        store,
        conf,
        router_transport,
    })
}

pub fn start_server(state: AppState) -> errors::ObservabilityResult<(Server, u16)> {
    let server = state.conf.server.clone();
    let listener = std::net::TcpListener::bind((server.host.as_str(), server.port))
        .map_err(errors::ConfigurationError::from)?;
    let port = listener
        .local_addr()
        .map_err(errors::ConfigurationError::from)?
        .port();
    let web_server = actix_web::HttpServer::new(move || {
        let state = state.clone();
        actix_web::App::new()
            .configure(|cfg| register_routes(cfg, state))
            .default_service(web::route().to(errors::default_handler))
            .wrap(ErrorHandlers::new().handler(
                StatusCode::METHOD_NOT_ALLOWED,
                errors::custom_error_handlers,
            ))
            .wrap(router_env::tracing_actix_web::TracingLogger::<
                router_env::CustomRootSpanBuilder,
            >::new())
            .wrap(router_env::RequestIdentifier::new(X_REQUEST_ID))
    })
    .listen(listener)
    .map_err(errors::ConfigurationError::from)?
    .workers(server.workers)
    .shutdown_timeout(server.shutdown_timeout)
    .run();
    Ok((web_server, port))
}
