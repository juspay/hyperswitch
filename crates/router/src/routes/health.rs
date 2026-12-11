#[cfg(feature = "olap")]
use std::{
    cell::Cell,
    collections::{BTreeMap, HashMap},
    future::Future,
    sync::LazyLock,
    time::Instant,
};

use actix_web::{web, HttpRequest};
use api_models::health_check::RouterHealthCheckResponse;
#[cfg(feature = "olap")]
use api_models::health_check::{
    ComponentHealth, HealthState, OlapComponent, OlapHealthCheckResponse,
};
#[cfg(feature = "olap")]
use common_utils::id_type::TenantId;
use router_env::{instrument, logger, Flow};

use super::app;
#[cfg(feature = "olap")]
use crate::{consts, core::errors::CustomResult};
use crate::{
    core::{api_locking, health_check::HealthCheckInterface},
    errors::{self, RouterResponse},
    routes::metrics,
    services::{api, authentication as auth},
};
/// .
// #[logger::instrument(skip_all, name = "name1", level = "warn", fields( key1 = "val1" ))]
#[instrument(skip_all, fields(flow = ?Flow::HealthCheck))]
// #[actix_web::get("/health")]
pub async fn health() -> impl actix_web::Responder {
    metrics::HEALTH_METRIC.add(1, &[]);
    logger::info!("Health was called");

    actix_web::HttpResponse::Ok().body("health is good")
}

#[instrument(skip_all, fields(flow = ?Flow::DeepHealthCheck))]
pub async fn deep_health_check(
    state: web::Data<app::AppState>,
    request: HttpRequest,
) -> impl actix_web::Responder {
    metrics::HEALTH_METRIC.add(1, &[]);

    let flow = Flow::DeepHealthCheck;

    Box::pin(api::server_wrap(
        flow,
        state,
        &request,
        (),
        |state, _: (), _, _| deep_health_check_func(state),
        &auth::NoAuth,
        api_locking::LockAction::NotApplicable,
    ))
    .await
}

async fn deep_health_check_func(
    state: app::SessionState,
) -> RouterResponse<RouterHealthCheckResponse> {
    logger::info!("Deep health check was called");

    logger::debug!("Database health check begin");

    let db_status = state.health_check_db().await.map_err(|error| {
        let message = error.to_string();
        error.change_context(errors::ApiErrorResponse::HealthCheckError {
            component: "Database",
            message,
        })
    })?;

    logger::debug!("Database health check end");

    logger::debug!("Redis health check begin");

    let redis_status = state.health_check_redis().await.map_err(|error| {
        let message = error.to_string();
        error.change_context(errors::ApiErrorResponse::HealthCheckError {
            component: "Redis",
            message,
        })
    })?;

    logger::debug!("Redis health check end");

    logger::debug!("Locker health check begin");

    let locker_status = state.health_check_locker().await.map_err(|error| {
        let message = error.to_string();
        error.change_context(errors::ApiErrorResponse::HealthCheckError {
            component: "Locker",
            message,
        })
    })?;

    logger::debug!("Locker health check end");

    logger::debug!("Analytics health check begin");

    #[cfg(feature = "olap")]
    let analytics_status = state.health_check_analytics().await.map_err(|error| {
        let message = error.to_string();
        error.change_context(errors::ApiErrorResponse::HealthCheckError {
            component: "Analytics",
            message,
        })
    })?;

    logger::debug!("Analytics health check end");

    logger::debug!("gRPC health check begin");

    #[cfg(feature = "dynamic_routing")]
    let grpc_health_check = state.health_check_grpc().await.map_err(|error| {
        let message = error.to_string();
        error.change_context(errors::ApiErrorResponse::HealthCheckError {
            component: "gRPC services",
            message,
        })
    })?;

    logger::debug!("gRPC health check end");

    logger::debug!("Decision Engine health check begin");

    #[cfg(feature = "dynamic_routing")]
    let decision_engine_health_check =
        state
            .health_check_decision_engine()
            .await
            .map_err(|error| {
                let message = error.to_string();
                error.change_context(errors::ApiErrorResponse::HealthCheckError {
                    component: "Decision Engine service",
                    message,
                })
            })?;

    logger::debug!("Decision Engine health check end");

    logger::debug!("Opensearch health check begin");

    #[cfg(feature = "olap")]
    let opensearch_status = state.health_check_opensearch().await.map_err(|error| {
        let message = error.to_string();
        error.change_context(errors::ApiErrorResponse::HealthCheckError {
            component: "Opensearch",
            message,
        })
    })?;

    logger::debug!("Opensearch health check end");

    logger::debug!("Outgoing Request health check begin");

    let outgoing_check = state.health_check_outgoing().await.map_err(|error| {
        let message = error.to_string();
        error.change_context(errors::ApiErrorResponse::HealthCheckError {
            component: "Outgoing Request",
            message,
        })
    })?;

    logger::debug!("Outgoing Request health check end");

    logger::debug!("Unified Connector Service health check begin");

    let unified_connector_service_status = state
        .health_check_unified_connector_service()
        .await
        .map_err(|error| {
            let message = error.to_string();
            error.change_context(errors::ApiErrorResponse::HealthCheckError {
                component: "Unified Connector Service",
                message,
            })
        })?;

    logger::debug!("Unified Connector Service health check end");

    let response = RouterHealthCheckResponse {
        database: db_status.into(),
        redis: redis_status.into(),
        vault: locker_status.into(),
        #[cfg(feature = "olap")]
        analytics: analytics_status.into(),
        #[cfg(feature = "olap")]
        opensearch: opensearch_status.into(),
        outgoing_request: outgoing_check.into(),
        #[cfg(feature = "dynamic_routing")]
        grpc_health_check,
        #[cfg(feature = "dynamic_routing")]
        decision_engine: decision_engine_health_check.into(),
        unified_connector_service: unified_connector_service_status.into(),
    };

    Ok(api::ApplicationResponse::Json(response))
}

#[cfg(feature = "olap")]
#[instrument(skip_all, fields(flow = ?Flow::OlapHealthCheck))]
pub async fn olap_health_check(
    state: web::Data<app::AppState>,
    request: HttpRequest,
) -> impl actix_web::Responder {
    metrics::HEALTH_METRIC.add(1, &[]);

    // server_wrap can only return a JSON body with 200, so the closure records whether the
    // report is healthy here, and the status is set on the response afterwards
    let healthy = &Cell::new(true);

    let mut response = Box::pin(api::server_wrap(
        Flow::OlapHealthCheck,
        state,
        &request,
        (),
        move |state, _: (), _, _| olap_health_report(state, healthy),
        &auth::NoAuth,
        api_locking::LockAction::NotApplicable,
    ))
    .await;

    if !healthy.get() {
        *response.status_mut() = actix_web::http::StatusCode::SERVICE_UNAVAILABLE;
    }
    response
}

#[cfg(feature = "olap")]
async fn olap_health_report(
    state: app::SessionState,
    healthy: &Cell<bool>,
) -> RouterResponse<OlapHealthCheckResponse> {
    let report = cached_olap_health_check(&state).await;
    healthy.set(report.is_healthy());
    Ok(api::ApplicationResponse::Json(report))
}

/// Last report per tenant. The lock is held while a report is refreshed, so concurrent callers
/// wait for that one refresh instead of each calling out to every dependency.
#[cfg(feature = "olap")]
static OLAP_HEALTH_CACHE: LazyLock<
    tokio::sync::Mutex<HashMap<TenantId, (Instant, OlapHealthCheckResponse)>>,
> = LazyLock::new(Default::default);

#[cfg(feature = "olap")]
async fn cached_olap_health_check(state: &app::SessionState) -> OlapHealthCheckResponse {
    let mut cache = OLAP_HEALTH_CACHE.lock().await;
    if let Some((checked_at, report)) = cache.get(&state.tenant.tenant_id) {
        if checked_at.elapsed() < consts::OLAP_HEALTH_CACHE_TTL {
            return report.clone();
        }
    }
    let report = Box::pin(olap_health_check_func(state)).await;
    cache.insert(
        state.tenant.tenant_id.clone(),
        (Instant::now(), report.clone()),
    );
    report
}

/// Runs every OLAP stack check concurrently; a failure never stops the others
#[cfg(feature = "olap")]
async fn olap_health_check_func(state: &app::SessionState) -> OlapHealthCheckResponse {
    logger::info!("OLAP health check was called");

    let (
        database,
        redis,
        clickhouse,
        opensearch,
        kafka,
        superposition,
        encryption_service,
        file_storage,
        email,
        process_tracker,
        identity_provider,
    ) = tokio::join!(
        probe(OlapComponent::Database, state.health_check_db()),
        probe(OlapComponent::Redis, state.health_check_redis()),
        probe(OlapComponent::Clickhouse, state.health_check_analytics()),
        probe(OlapComponent::Opensearch, state.health_check_opensearch()),
        probe(OlapComponent::Kafka, state.health_check_kafka()),
        probe(
            OlapComponent::Superposition,
            state.health_check_superposition()
        ),
        probe(
            OlapComponent::EncryptionService,
            state.health_check_encryption_service()
        ),
        probe(
            OlapComponent::FileStorage,
            state.health_check_file_storage()
        ),
        probe(OlapComponent::Email, state.health_check_email()),
        probe(
            OlapComponent::ProcessTracker,
            state.health_check_process_tracker()
        ),
        probe(
            OlapComponent::IdentityProvider,
            state.health_check_identity_provider()
        ),
    );

    OlapHealthCheckResponse::new(BTreeMap::from([
        database,
        redis,
        clickhouse,
        opensearch,
        kafka,
        superposition,
        encryption_service,
        file_storage,
        email,
        process_tracker,
        identity_provider,
    ]))
}

/// Runs one check under the timeout and turns its outcome into a component result.
/// The full error goes to the logs; the response only carries its one-line summary.
#[cfg(feature = "olap")]
async fn probe<E: error_stack::Context>(
    component: OlapComponent,
    check: impl Future<Output = CustomResult<HealthState, E>>,
) -> (OlapComponent, ComponentHealth) {
    let start = Instant::now();
    let outcome = tokio::time::timeout(consts::DEEP_HEALTH_CHECK_TIMEOUT, check).await;
    let latency_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);

    let health = match outcome {
        Ok(Ok(HealthState::Running)) => ComponentHealth::up(latency_ms),
        Ok(Ok(HealthState::NotApplicable)) => ComponentHealth::not_applicable(),
        Ok(Ok(HealthState::Error)) => {
            ComponentHealth::down(latency_ms, "Check reported an error".to_owned())
        }
        Ok(Err(error)) => {
            logger::error!(?component, ?error, "OLAP health check component failed");
            ComponentHealth::down(latency_ms, error.current_context().to_string())
        }
        Err(_) => {
            logger::error!(?component, "OLAP health check component timed out");
            ComponentHealth::down(latency_ms, "Timed out".to_owned())
        }
    };

    (component, health)
}
