use std::{collections::HashMap, fmt::Debug, future::Future, time::Duration};

use actix_web::http::StatusCode;
use api_models::observability::health_check::HealthCheckResponse;
use router_env::logger;

use crate::{
    db::health_check::HealthCheckDbInterface,
    routes::AppState,
    services::metrics::MetricsSources,
    types::{ApplicationResponse, ObservabilityResponse},
};

/// Longest one check may take: a dependency that hangs is reported down instead of holding the
/// response.
const CHECK_TIMEOUT: Duration = Duration::from_secs(5);

pub async fn health_check() -> ObservabilityResponse<()> {
    Ok(ApplicationResponse::TextPlain("OK".to_string()))
}

/// Runs every check at once, so one response names every dependency that is down.
pub async fn deep_health_check(state: AppState) -> ObservabilityResponse<HealthCheckResponse> {
    let grafana = async {
        let settings = state.conf.metrics.get_inner();
        // Without a Grafana URL no rule can be evaluated, so Grafana is not a dependency.
        settings.grafana.base_url.as_ref()?;
        let metrics = MetricsSources::from_settings(&state);
        let checks = settings.datasources.keys().map(|source| {
            let metrics = &metrics;
            async move {
                let healthy = check(&source.to_string(), metrics.health_check(*source)).await;
                (*source, healthy)
            }
        });
        Some(
            futures::future::join_all(checks)
                .await
                .into_iter()
                .collect(),
        )
    };
    let router = async {
        state.conf.router.as_ref()?;
        Some(match &state.router_transport {
            Some(client) => check("router", client.health_check()).await,
            // The client could not be built at startup, which was logged then.
            None => false,
        })
    };
    let (database, grafana, router) = futures::join!(
        check("database", state.store.health_check_db()),
        grafana,
        router,
    );

    let healthy = database
        && grafana
            .iter()
            .flat_map(HashMap::values)
            .all(|healthy| *healthy)
        && router != Some(false);
    Ok(ApplicationResponse::Json {
        data: HealthCheckResponse {
            database,
            grafana,
            router,
        },
        status: if healthy {
            StatusCode::OK
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        },
    })
}

/// The cause is logged, never returned: the route is unauthenticated, and causes can name AWS
/// accounts, roles and hosts.
async fn check<E: Debug>(component: &str, check: impl Future<Output = Result<(), E>>) -> bool {
    match actix_web::rt::time::timeout(CHECK_TIMEOUT, check).await {
        Ok(Ok(())) => true,
        Ok(Err(error)) => {
            logger::error!(component, ?error, "Deep health check failed");
            false
        }
        Err(_) => {
            logger::error!(component, "Deep health check timed out");
            false
        }
    }
}
