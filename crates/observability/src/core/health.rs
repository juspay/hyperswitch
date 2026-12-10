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
    services::metrics::grafana::GrafanaClient,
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
    let metrics = state.conf.metrics.get_inner();
    let grafana = GrafanaClient::new(metrics.grafana.clone(), state.conf.proxy.clone());
    let health_check = async {
        Some(match component {
            HealthComponent::Database => state
                .store
                .select_one()
                .await
                .change_context(HealthCheckError::DatabaseUnreachable),
            HealthComponent::Grafana => {
                metrics.grafana.base_url.as_ref()?;
                grafana
                    .server_health()
                    .await
                    .change_context(HealthCheckError::GrafanaUnhealthy)
            }
            HealthComponent::GrafanaCloudwatch => {
                let datasource = metrics.datasources.get(&MetricSource::GrafanaCloudwatch)?;
                grafana
                    .test_datasource(&datasource.uid)
                    .await
                    .change_context(HealthCheckError::DatasourceUnhealthy)
            }
            HealthComponent::GrafanaLoki => {
                let datasource = metrics.datasources.get(&MetricSource::GrafanaLoki)?;
                grafana
                    .test_datasource(&datasource.uid)
                    .await
                    .change_context(HealthCheckError::DatasourceUnhealthy)
            }
        })
    };
    let result = match actix_web::rt::time::timeout(CHECK_TIMEOUT, health_check).await {
        Ok(None) => return None,
        Ok(Some(result)) => result,
        Err(_) => Err(report!(HealthCheckError::TimedOut)),
    };

    Some(match result {
        Ok(()) => true,
        Err(error) => {
            logger::error!(?component, ?error, "Deep health check failed");
            false
        }
    })
}
