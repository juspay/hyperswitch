use actix_web::{web, HttpRequest, Responder};
use api_models::observability::alert_manager::thresholds::{
    ThresholdDeleteRequest, ThresholdUpsertRequest,
};
use router_env::instrument;

use super::AppState;
use crate::{
    core,
    services::{api, auth::InternalApiKeyAuth},
};

#[instrument(skip_all)]
pub async fn list(state: web::Data<AppState>, http_req: HttpRequest) -> impl Responder {
    api::server_wrap(
        InternalApiKeyAuth,
        &http_req,
        state,
        |state, _auth| async move { core::thresholds::list(state).await },
    )
    .await
}

#[instrument(skip_all)]
pub async fn upsert(
    state: web::Data<AppState>,
    http_req: HttpRequest,
    payload: web::Json<ThresholdUpsertRequest>,
) -> impl Responder {
    api::server_wrap(
        InternalApiKeyAuth,
        &http_req,
        state,
        |state, _auth| async move { core::thresholds::upsert(state, payload.into_inner()).await },
    )
    .await
}

#[instrument(skip_all)]
pub async fn delete(
    state: web::Data<AppState>,
    http_req: HttpRequest,
    payload: web::Json<ThresholdDeleteRequest>,
) -> impl Responder {
    api::server_wrap(
        InternalApiKeyAuth,
        &http_req,
        state,
        |state, _auth| async move { core::thresholds::delete(state, payload.into_inner()).await },
    )
    .await
}
