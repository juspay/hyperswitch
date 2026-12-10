use std::time::Duration;

use actix_web::http::StatusCode;
use api_models::observability::health_check::{GrafanaHealthResponse, HealthCheckResponse};
use common_enums::observability::alert_rules::MetricSource;
use error_stack::{report, ResultExt};
use router_env::logger;

use crate::{
    db::health_check::HealthCheckDbInterface,
    errors::health::HealthCheckError,
    routes::AppState,
    services::metrics::MetricsSources,
    types::{ApplicationResponse, ObservabilityResponse},
};

/// Longest one check may take: a dependency that hangs is reported down instead of holding the
/// response.
const CHECK_TIMEOUT: Duration = Duration::from_secs(5);

/// A dependency of this service. `check` has one arm for each, saying how it is checked.
#[derive(Clone, Copy, Debug)]
enum HealthComponent {
    Database,
    Grafana,
    GrafanaCloudwatch,
    GrafanaLoki,
}

pub async fn health_check() -> ObservabilityResponse<()> {
    Ok(ApplicationResponse::TextPlain("OK".to_string()))
}

/// Runs every check at once, so one response names every dependency that is down.
pub async fn deep_health_check(state: AppState) -> ObservabilityResponse<HealthCheckResponse> {
    let (database, grafana, cloudwatch, loki) = futures::join!(
        check(&state, HealthComponent::Database),
        check(&state, HealthComponent::Grafana),
        check(&state, HealthComponent::GrafanaCloudwatch),
        check(&state, HealthComponent::GrafanaLoki),
    );
    let healthy = [database, grafana, cloudwatch, loki]
        .into_iter()
        .flatten()
        .all(|healthy| healthy);

    Ok(ApplicationResponse::Json {
        data: HealthCheckResponse {
            // Always configured, so always checked.
            database: database.unwrap_or(false),
            grafana: grafana.map(|server| GrafanaHealthResponse {
                server,
                cloudwatch,
                loki,
            }),
        },
        status: if healthy {
            StatusCode::OK
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        },
    })
}

/// `None` when the dependency is not configured. The cause of a failure is logged, never
/// returned: the route is unauthenticated, and causes can name AWS accounts, roles and hosts.
async fn check(state: &AppState, component: HealthComponent) -> Option<bool> {
    if !is_configured(state, component) {
        return None;
    }
    let health_check = async {
        match component {
            // `SELECT 1` on a connection from the pool.
            HealthComponent::Database => state
                .store
                .select_one()
                .await
                .change_context(HealthCheckError::DatabaseUnreachable),
            // Grafana's `GET /api/health`: its web server answers and it can reach its database.
            HealthComponent::Grafana => MetricsSources::from_settings(state)
                .grafana_server_health()
                .await
                .change_context(HealthCheckError::GrafanaUnhealthy),
            // Grafana's datasource test: `ListMetrics` and `DescribeLogGroups` with the
            // datasource's AWS credentials, in its default region.
            HealthComponent::GrafanaCloudwatch => MetricsSources::from_settings(state)
                .test_datasource(MetricSource::GrafanaCloudwatch)
                .await
                .change_context(HealthCheckError::DatasourceUnhealthy),
            // Grafana's datasource test: the query `vector(1)+vector(1)` on the Loki server.
            HealthComponent::GrafanaLoki => MetricsSources::from_settings(state)
                .test_datasource(MetricSource::GrafanaLoki)
                .await
                .change_context(HealthCheckError::DatasourceUnhealthy),
        }
    };
    let result = actix_web::rt::time::timeout(CHECK_TIMEOUT, health_check)
        .await
        .unwrap_or_else(|_| Err(report!(HealthCheckError::TimedOut)));

    Some(match result {
        Ok(()) => true,
        Err(error) => {
            logger::error!(?component, ?error, "Deep health check failed");
            false
        }
    })
}

fn is_configured(state: &AppState, component: HealthComponent) -> bool {
    let metrics = state.conf.metrics.get_inner();
    // Without a Grafana URL no rule can be evaluated, so Grafana is not a dependency.
    let grafana = metrics.grafana.base_url.is_some();
    match component {
        HealthComponent::Database => true,
        HealthComponent::Grafana => grafana,
        HealthComponent::GrafanaCloudwatch => {
            grafana
                && metrics
                    .datasources
                    .contains_key(&MetricSource::GrafanaCloudwatch)
        }
        HealthComponent::GrafanaLoki => {
            grafana && metrics.datasources.contains_key(&MetricSource::GrafanaLoki)
        }
    }
}
