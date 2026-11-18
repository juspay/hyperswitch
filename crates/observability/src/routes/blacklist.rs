use actix_web::{web, HttpRequest, Responder};
use api_models::observability::alert_manager::blacklist::{
    BlacklistDeleteRequest, BlacklistUpsertRequest,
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
        |state, _auth| async move { core::blacklist::list(state).await },
    )
    .await
}

#[instrument(skip_all)]
pub async fn upsert(
    state: web::Data<AppState>,
    http_req: HttpRequest,
    payload: web::Json<BlacklistUpsertRequest>,
) -> impl Responder {
    api::server_wrap(
        InternalApiKeyAuth,
        &http_req,
        state,
        |state, _auth| async move { core::blacklist::upsert(state, payload.into_inner()).await },
    )
    .await
}

#[instrument(skip_all)]
pub async fn delete(
    state: web::Data<AppState>,
    http_req: HttpRequest,
    payload: web::Json<BlacklistDeleteRequest>,
) -> impl Responder {
    api::server_wrap(
        InternalApiKeyAuth,
        &http_req,
        state,
        |state, _auth| async move { core::blacklist::delete(state, payload.into_inner()).await },
    )
    .await
}
