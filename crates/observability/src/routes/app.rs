//! The whole route tree, in one place.
//!
//! Every route this service serves is visible in this file — mirroring
//! `crates/router/src/routes/app.rs`, where each area is a unit struct with a `server()` returning
//! its [`Scope`]. Handlers live in the sibling modules; only the shape of the tree lives here, so
//! "what does this service expose, and what guards it?" is one file, not a search.
//!
//! Exposed as `Scope` factories rather than as an assembled `App` so that the standalone binary
//! and a future in-router mount share one definition and cannot drift.

use actix_multipart::form::MultipartFormConfig;
use actix_web::{web, Scope};
use common_types::alert_rules::MetricSource;

#[cfg(feature = "v1")]
use super::monitoring;
use crate::{
    errors::types::{ApiError, ApiErrorResponse},
    logger,
    routes::{
        alert_occurrence, alert_rules, alerts_info, blacklist, dictionary, evaluator, health_check,
        lifecycle_events, metadata, notify, rule_toggles, thresholds,
    },
    state::AppState,
};

/// The service's routes, all of them behind the internal API key except the alert rule routes,
/// which take a dashboard user's JWT.
pub struct Alerts;

impl Alerts {
    /// Build the guarded scope.
    ///
    /// Everything mounted here is authenticated. Anything that must be reachable without
    /// credentials belongs in [`Health`] instead — not as a path exception inside a guard, which
    /// is where auth bypasses come from.
    ///
    /// The path carries both facts: which channel, and which destination within it. The body is
    /// content only. See [`crate::types`] for why the destination is not a body field, and why a
    /// provider refusing a message comes back as a `200` rather than an error.
    pub fn server(state: AppState) -> Scope {
        let max_upload_bytes = state.conf.chat.get_inner().max_upload_bytes;

        web::scope("/alerts")
            .app_data(web::Data::new(state))
            .app_data(json_config())
            .app_data(multipart_config(max_upload_bytes))
            .service(
                web::scope("/chat")
                    .service(
                        web::resource("/notify/{destination}").route(web::post().to(notify::chat)),
                    )
                    .service(
                        web::resource("/update/{destination}")
                            .route(web::post().to(notify::chat_update)),
                    )
                    .service(
                        web::resource("/upload/{destination}")
                            .route(web::post().to(notify::chat_upload)),
                    ),
            )
            .service(web::scope("/email").service(
                web::resource("/notify/{destination}").route(web::post().to(notify::email)),
            ))
            .service(
                web::scope("/grafana/cloudwatch")
                    .service(
                        web::resource("/notify").route(web::post().to(|state, request| {
                            evaluator::notify(state, request, MetricSource::GrafanaCloudwatch)
                        })),
                    )
                    .service(
                        web::resource("/evaluate").route(web::get().to(|state, request| {
                            evaluator::evaluate(state, request, MetricSource::GrafanaCloudwatch)
                        })),
                    ),
            )
            .service(
                web::scope("/grafana/loki")
                    .service(
                        web::resource("/notify").route(web::post().to(|state, request| {
                            evaluator::notify(state, request, MetricSource::GrafanaLoki)
                        })),
                    )
                    .service(
                        web::resource("/evaluate").route(web::get().to(|state, request| {
                            evaluator::evaluate(state, request, MetricSource::GrafanaLoki)
                        })),
                    ),
            )
            .service(
                web::resource("/blacklist")
                    .route(web::get().to(blacklist::list))
                    .route(web::post().to(blacklist::upsert))
                    .route(web::delete().to(blacklist::delete)),
            )
            .service(
                web::resource("/dictionary")
                    .route(web::get().to(dictionary::list))
                    .route(web::put().to(dictionary::upsert)),
            )
            .service(
                web::resource("/lifecycle_events").route(web::get().to(lifecycle_events::list)),
            )
            .service(
                web::resource("/lifecycle_events/batch")
                    .route(web::post().to(lifecycle_events::replace_batch)),
            )
            .service(web::resource("/metadata").route(web::get().to(metadata::list)))
            .service(web::resource("/metadata/{id}").route(web::patch().to(metadata::patch)))
            .service(web::resource("/rule_toggles").route(web::get().to(rule_toggles::list)))
            .service(
                web::resource("/rule_toggles/{rule_id}").route(web::put().to(rule_toggles::set)),
            )
            .service(
                web::resource("/rules")
                    .route(web::get().to(alert_rules::list))
                    .route(web::post().to(alert_rules::create)),
            )
            .service(
                web::resource("/rules/{id}")
                    .route(web::get().to(alert_rules::get))
                    .route(web::put().to(alert_rules::update))
                    .route(web::delete().to(alert_rules::delete)),
            )
            .service(
                web::resource("/thresholds")
                    .route(web::get().to(thresholds::list))
                    .route(web::post().to(thresholds::upsert))
                    .route(web::delete().to(thresholds::delete)),
            )
            .service(
                web::resource("/occurrences")
                    .route(web::get().to(alert_occurrence::alert_occurrence_list)),
            )
            .service(
                web::resource("/occurrences/{id}")
                    .route(web::get().to(alert_occurrence::alert_occurrence_retrieve)),
            )
            .service(
                web::scope("/alerts_manager")
                    .service(web::resource("/info").route(web::post().to(alerts_info::create))),
            )
    }
}

/// Make a malformed body render like every other error this service returns.
///
/// Without this, actix answers its own plain-text 400 and a caller has two error formats to parse
/// depending on how wrong it got things.
///
/// The parse failure itself goes to the log and not to the client, following
/// [`crate::services::server_wrap`]: serde's message quotes the offending part of the body, and a
/// body here carries merchant ids and payment volumes.
fn json_config() -> web::JsonConfig {
    web::JsonConfig::default().error_handler(|error, request| {
        logger::warn!(
            path = %request.path(),
            error = %error,
            "Request rejected: the body could not be parsed"
        );

        ApiErrorResponse::BadRequest(ApiError::new(
            "IR",
            4,
            "The request body could not be parsed",
        ))
        .into()
    })
}

fn multipart_config(max_upload_bytes: usize) -> MultipartFormConfig {
    MultipartFormConfig::default()
        .total_limit(max_upload_bytes)
        .memory_limit(max_upload_bytes)
        .error_handler(|error, request| {
            logger::warn!(
                path = %request.path(),
                error = %error,
                "Request rejected: the multipart body could not be parsed"
            );
            ApiErrorResponse::BadRequest(ApiError::new(
                "IR",
                4,
                "The request body could not be parsed",
            ))
            .into()
        })
}

/// The gateway-facing monitoring authorization route.
#[cfg(feature = "v1")]
pub struct Monitoring;

#[cfg(feature = "v1")]
impl Monitoring {
    /// Build the v1 gateway-facing route. The v2 Router does not expose these operations.
    pub fn server(state: AppState) -> Scope {
        web::scope("/monitoring")
            .app_data(web::Data::new(state))
            .service(web::resource("/grafana/auth").route(web::post().to(monitoring::authenticate)))
            .service(
                web::resource("/grafana/session/{id}").route(web::post().to(monitoring::session)),
            )
    }
}

/// Liveness, deliberately unauthenticated.
pub struct Health;

impl Health {
    /// Build the unguarded health scope.
    ///
    /// Separate from [`Alerts`] because probes do not carry credentials. Keeping it a distinct
    /// scope makes "unauthenticated" a structural property visible right here in the route tree,
    /// rather than a condition buried in a guard — so it stays true when someone adds `/healthz`,
    /// a trailing slash, or a route next to this one.
    pub fn server() -> Scope {
        web::scope("health").service(web::resource("").route(web::get().to(health_check::health)))
    }
}
