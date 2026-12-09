use actix_web::{web, HttpRequest, Responder};
use common_enums::observability::alert_rules::MetricSource;
use router_env::instrument;

use super::AppState;
use crate::{
    core,
    services::{api, auth::InternalApiKeyAuth},
};

#[instrument(skip_all)]
pub async fn evaluate_grafana_cloudwatch(
    state: web::Data<AppState>,
    http_req: HttpRequest,
) -> impl Responder {
    api::server_wrap(
        InternalApiKeyAuth,
        &http_req,
        state,
        |state, _auth| async move {
            core::metrics::evaluate(state, MetricSource::GrafanaCloudwatch).await
        },
    )
    .await
}

#[instrument(skip_all)]
pub async fn evaluate_grafana_loki(
    state: web::Data<AppState>,
    http_req: HttpRequest,
) -> impl Responder {
    api::server_wrap(
        InternalApiKeyAuth,
        &http_req,
        state,
        |state, _auth| async move {
            core::metrics::evaluate(state, MetricSource::GrafanaLoki).await
        },
    )
    .await
}
