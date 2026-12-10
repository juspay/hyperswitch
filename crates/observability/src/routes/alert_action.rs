use actix_web::{web, HttpRequest, Responder};
use api_models::observability::alert_action::{
    AlertActionCreateRequest, AlertActionListConstraints, AlertActionPriorityUpdateRequest,
    AlertActionUpdateRequest,
};
use router_env::instrument;

use super::AppState;
use crate::{
    core,
    services::{
        api,
        auth::{get_user_id_from_jwt, InternalApiKeyAuth},
    },
};

#[instrument(skip_all)]
pub async fn create_alert_action(
    state: web::Data<AppState>,
    http_req: HttpRequest,
    payload: web::Json<AlertActionCreateRequest>,
) -> impl Responder {
    let user_id = get_user_id_from_jwt(&http_req).unwrap_or_default();
    api::server_wrap(
        InternalApiKeyAuth,
        &http_req,
        state,
        |state, _auth| async move {
            core::alert_action::create_alert_action(state, user_id, payload.into_inner()).await
        },
    )
    .await
}

#[instrument(skip_all)]
pub async fn list_alert_actions(
    state: web::Data<AppState>,
    http_req: HttpRequest,
    constraints: web::Query<AlertActionListConstraints>,
) -> impl Responder {
    api::server_wrap(
        InternalApiKeyAuth,
        &http_req,
        state,
        |state, _auth| async move {
            core::alert_action::list_alert_actions(state, constraints.into_inner()).await
        },
    )
    .await
}

#[instrument(skip_all)]
pub async fn get_alert_action_by_id(
    state: web::Data<AppState>,
    http_req: HttpRequest,
    alert_action_id: web::Path<String>,
) -> impl Responder {
    api::server_wrap(
        InternalApiKeyAuth,
        &http_req,
        state,
        |state, _auth| async move {
            core::alert_action::get_alert_action_by_id(state, alert_action_id.into_inner()).await
        },
    )
    .await
}

#[instrument(skip_all)]
pub async fn update_alert_action(
    state: web::Data<AppState>,
    http_req: HttpRequest,
    alert_action_id: web::Path<String>,
    payload: web::Json<AlertActionUpdateRequest>,
) -> impl Responder {
    let user_id = get_user_id_from_jwt(&http_req).unwrap_or_default();
    api::server_wrap(
        InternalApiKeyAuth,
        &http_req,
        state,
        |state, _auth| async move {
            core::alert_action::update_alert_action(
                state,
                user_id,
                alert_action_id.into_inner(),
                payload.into_inner(),
            )
            .await
        },
    )
    .await
}

#[instrument(skip_all)]
pub async fn deactivate_alert_action(
    state: web::Data<AppState>,
    http_req: HttpRequest,
    alert_action_id: web::Path<String>,
) -> impl Responder {
    api::server_wrap(
        InternalApiKeyAuth,
        &http_req,
        state,
        |state, _auth| async move {
            core::alert_action::deactivate_alert_action(state, alert_action_id.into_inner()).await
        },
    )
    .await
}

#[instrument(skip_all)]
pub async fn update_alert_action_priority(
    state: web::Data<AppState>,
    http_req: HttpRequest,
    alert_action_id: web::Path<String>,
    payload: web::Json<AlertActionPriorityUpdateRequest>,
) -> impl Responder {
    api::server_wrap(
        InternalApiKeyAuth,
        &http_req,
        state,
        |state, _auth| async move {
            core::alert_action::update_alert_action_priority(
                state,
                alert_action_id.into_inner(),
                payload.into_inner(),
            )
            .await
        },
    )
    .await
}
