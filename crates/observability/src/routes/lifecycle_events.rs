use actix_web::{web, HttpRequest, Responder};
use api_models::observability::alert_manager::lifecycle_events::{
    LifecycleEventListConstraints, LifecycleEventsBatchRequest, LifecycleEventsQuery,
};
use router_env::instrument;

use super::AppState;
use crate::{
    core,
    services::{api, auth::InternalApiKeyAuth},
};

#[instrument(skip_all)]
pub async fn list(
    state: web::Data<AppState>,
    http_req: HttpRequest,
    query: web::Query<LifecycleEventsQuery>,
) -> impl Responder {
    api::server_wrap(
        InternalApiKeyAuth,
        &http_req,
        state,
        |state, _auth| async move { core::lifecycle_events::list(state, query.into_inner()).await },
    )
    .await
}

#[instrument(skip_all)]
pub async fn list_by_constraints(
    state: web::Data<AppState>,
    http_req: HttpRequest,
    payload: web::Json<LifecycleEventListConstraints>,
) -> impl Responder {
    api::server_wrap(
        InternalApiKeyAuth,
        &http_req,
        state,
        |state, _auth| async move {
            core::lifecycle_events::list_by_constraints(state, payload.into_inner()).await
        },
    )
    .await
}

#[instrument(skip_all)]
pub async fn replace_batch(
    state: web::Data<AppState>,
    http_req: HttpRequest,
    payload: web::Json<LifecycleEventsBatchRequest>,
) -> impl Responder {
    api::server_wrap(
        InternalApiKeyAuth,
        &http_req,
        state,
        |state, _auth| async move {
            core::lifecycle_events::replace_batch(state, payload.into_inner()).await
        },
    )
    .await
}
