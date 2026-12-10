use std::time::Duration;

use actix_web::http::StatusCode;
use api_models::observability::health_check::{GrafanaHealthResponse, HealthCheckResponse};
use common_enums::observability::alert_rules::MetricSource;
use error_stack::{report, ResultExt};
use futures::future::join_all;
use router_env::logger;
use strum::IntoEnumIterator;

use crate::{
    db::health_check::HealthCheckDbInterface,
    errors::health::HealthCheckError,
    routes::AppState,
    services::metrics::MetricsSources,
    types::{ApplicationResponse, ObservabilityResponse},
};

const CHECK_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, strum::EnumIter)]
enum HealthComponent {
    Database,
    Grafana,
    GrafanaCloudwatch,
    GrafanaLoki,
}

pub async fn health_check() -> ObservabilityResponse<()> {
    Ok(ApplicationResponse::TextPlain("OK".to_string()))
}

pub async fn deep_health_check(state: AppState) -> ObservabilityResponse<HealthCheckResponse> {
    let state = &state;
    let results = join_all(
        HealthComponent::iter()
            .map(|component| async move { (component, check(state, component).await) }),
    )
    .await;
    let healthy = results
        .iter()
        .filter_map(|(_, healthy)| *healthy)
        .all(|healthy| healthy);

    let (mut database, mut server, mut cloudwatch, mut loki) = (false, None, None, None);
    for (component, healthy) in results {
        match component {
            HealthComponent::Database => database = healthy.unwrap_or(false),
            HealthComponent::Grafana => server = healthy,
            HealthComponent::GrafanaCloudwatch => cloudwatch = healthy,
            HealthComponent::GrafanaLoki => loki = healthy,
        }
    }

    Ok(ApplicationResponse::Json {
        data: HealthCheckResponse {
            database,
            grafana: server.map(|server| GrafanaHealthResponse {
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

/// The cause of a failure is logged, never returned: the route is unauthenticated, and causes can
/// name AWS accounts, roles and hosts.
async fn check(state: &AppState, component: HealthComponent) -> Option<bool> {
    if !is_configured(state, component) {
        return None;
    }
    let health_check = async {
        match component {
            HealthComponent::Database => state
                .store
                .select_one()
                .await
                .change_context(HealthCheckError::DatabaseUnreachable),
            HealthComponent::Grafana => MetricsSources::from_settings(state)
                .grafana_server_health()
                .await
                .change_context(HealthCheckError::GrafanaUnhealthy),
            HealthComponent::GrafanaCloudwatch => MetricsSources::from_settings(state)
                .test_datasource(MetricSource::GrafanaCloudwatch)
                .await
                .change_context(HealthCheckError::DatasourceUnhealthy),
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
