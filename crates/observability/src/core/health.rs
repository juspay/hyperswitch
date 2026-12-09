use std::collections::HashMap;

use api_models::observability::health_check::HealthCheckResponse;
use error_stack::ResultExt;

use crate::{
    db::health_check::HealthCheckDbInterface,
    errors::ObservabilityAppError,
    routes::AppState,
    services::metrics::MetricsSources,
    types::{ApplicationResponse, ObservabilityResponse},
};

pub async fn health_check() -> ObservabilityResponse<()> {
    Ok(ApplicationResponse::TextPlain("OK".to_string()))
}

pub async fn deep_health_check(state: AppState) -> ObservabilityResponse<HealthCheckResponse> {
    state.store.health_check_db().await.change_context(
        ObservabilityAppError::DependencyUnhealthy {
            component: "database".to_owned(),
        },
    )?;

    let settings = state.conf.metrics.get_inner();
    let mut grafana = HashMap::new();
    // Without a Grafana URL no rule can be evaluated, so Grafana is not a dependency.
    if settings.grafana.base_url.is_some() {
        let metrics = MetricsSources::from_settings(&state);
        for source in settings.datasources.keys() {
            metrics.health_check(*source).await.change_context(
                ObservabilityAppError::DependencyUnhealthy {
                    component: source.to_string(),
                },
            )?;
            grafana.insert(*source, true);
        }
    }

    Ok(ApplicationResponse::json(HealthCheckResponse {
        database: true,
        grafana,
    }))
}
