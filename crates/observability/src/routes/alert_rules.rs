use actix_web::{web, HttpRequest, Responder};
use api_models::observability::alert_rules::{
    AlertRuleCreateRequest, AlertRuleDatapointsConstraints, AlertRuleUpdateRequest,
};
use router_env::instrument;

use super::AppState;
use crate::{
    core,
    services::{
        api,
        auth::{HyperswitchJwtAuth, Permission},
    },
};

#[instrument(skip_all)]
pub async fn list_alert_rules(state: web::Data<AppState>, http_req: HttpRequest) -> impl Responder {
    api::server_wrap(
        state,
        &http_req,
        |state, _auth| async move { core::alert_rules::list_alert_rules(state).await },
        HyperswitchJwtAuth {
            permission: Permission::MerchantAlertRead,
        },
    )
    .await
}

#[instrument(skip_all)]
pub async fn get_alert_rule_by_id(
    state: web::Data<AppState>,
    http_req: HttpRequest,
    id: web::Path<String>,
) -> impl Responder {
    api::server_wrap(
        state,
        &http_req,
        |state, _auth| async move {
            core::alert_rules::get_alert_rule_by_id(state, id.into_inner()).await
        },
        HyperswitchJwtAuth {
            permission: Permission::MerchantAlertRead,
        },
    )
    .await
}

#[instrument(skip_all)]
pub async fn create_alert_rule(
    state: web::Data<AppState>,
    http_req: HttpRequest,
    payload: web::Json<AlertRuleCreateRequest>,
) -> impl Responder {
    api::server_wrap(
        state,
        &http_req,
        |state, _auth| async move {
            core::alert_rules::create_alert_rule(state, payload.into_inner()).await
        },
        HyperswitchJwtAuth {
            permission: Permission::MerchantAlertWrite,
        },
    )
    .await
}

#[instrument(skip_all)]
pub async fn update_alert_rule(
    state: web::Data<AppState>,
    http_req: HttpRequest,
    id: web::Path<String>,
    payload: web::Json<AlertRuleUpdateRequest>,
) -> impl Responder {
    api::server_wrap(
        state,
        &http_req,
        |state, _auth| async move {
            core::alert_rules::update_alert_rule(state, id.into_inner(), payload.into_inner()).await
        },
        HyperswitchJwtAuth {
            permission: Permission::MerchantAlertWrite,
        },
    )
    .await
}

#[instrument(skip_all)]
pub async fn get_alert_rule_datapoints(
    state: web::Data<AppState>,
    http_req: HttpRequest,
    id: web::Path<String>,
    constraints: web::Query<AlertRuleDatapointsConstraints>,
) -> impl Responder {
    api::server_wrap(
        state,
        &http_req,
        |state, _auth| async move {
            core::alert_rules::get_alert_rule_datapoints(
                state,
                id.into_inner(),
                constraints.into_inner(),
            )
            .await
        },
        HyperswitchJwtAuth {
            permission: Permission::MerchantAlertRead,
        },
    )
    .await
}
