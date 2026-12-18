use actix_web::{web, HttpRequest, Responder};
use api_models::observability::alert_action::{
    AlertActionCreateRequest, AlertActionListConstraints, AlertActionUpdateRequest,
};
use common_enums::PermissionGroup;
use router_env::instrument;

use super::AppState;
use crate::{
    core,
    services::{api, auth::HyperswitchJwtAuth},
};

#[instrument(skip_all)]
pub async fn create_alert_action(
    state: web::Data<AppState>,
    http_req: HttpRequest,
    payload: web::Json<AlertActionCreateRequest>,
) -> impl Responder {
    api::server_wrap(
        HyperswitchJwtAuth(&[PermissionGroup::AlertsManage]),
        &http_req,
        state,
        |state, _auth| async move {
            core::alert_action::create_alert_action(state, payload.into_inner()).await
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
        HyperswitchJwtAuth(&[PermissionGroup::AlertsView, PermissionGroup::AlertsManage]),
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
        HyperswitchJwtAuth(&[PermissionGroup::AlertsView, PermissionGroup::AlertsManage]),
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
    api::server_wrap(
        HyperswitchJwtAuth(&[PermissionGroup::AlertsManage]),
        &http_req,
        state,
        |state, _auth| async move {
            core::alert_action::update_alert_action(
                state,
                alert_action_id.into_inner(),
                payload.into_inner(),
            )
            .await
        },
    )
    .await
}
