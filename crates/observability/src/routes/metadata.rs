use actix_web::{web, HttpRequest, Responder};
use api_models::observability::alert_manager::metadata::{
    AlertMetadataListRequest, AlertMetadataPatchRequest,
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
        |state, _auth| async move { core::metadata::list(state).await },
    )
    .await
}

#[instrument(skip_all)]
pub async fn list_by_constraints(
    state: web::Data<AppState>,
    http_req: HttpRequest,
    payload: web::Json<AlertMetadataListRequest>,
) -> impl Responder {
    api::server_wrap(
        InternalApiKeyAuth,
        &http_req,
        state,
        |state, _auth| async move {
            core::metadata::list_by_constraints(state, payload.into_inner()).await
        },
    )
    .await
}

#[instrument(skip_all)]
pub async fn patch(
    state: web::Data<AppState>,
    http_req: HttpRequest,
    id: web::Path<String>,
    payload: web::Json<AlertMetadataPatchRequest>,
) -> impl Responder {
    api::server_wrap(
        InternalApiKeyAuth,
        &http_req,
        state,
        |state, _auth| async move {
            core::metadata::patch(state, id.into_inner(), payload.into_inner()).await
        },
    )
    .await
}
