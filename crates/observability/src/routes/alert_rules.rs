//! Alert rule handlers. Dashboard users call them with their JWT, which the router checks.

use actix_web::{web, HttpRequest, HttpResponse};
use api_models::observability::alert_manager::alert_rules::{
    AlertRuleCreateRequest, AlertRuleUpdateRequest,
};

use crate::{auth, core, services, state::AppState};

/// The router permission for reading rules, granted by the `AlertsView` group.
const READ_PERMISSION: &str = "MerchantAlertRead";
/// The router permission for creating, updating and deleting rules, granted by `AlertsManage`.
const WRITE_PERMISSION: &str = "MerchantAlertWrite";

pub async fn list(state: web::Data<AppState>, request: HttpRequest) -> HttpResponse {
    services::server_wrap(
        state.get_ref().clone(),
        &request,
        (),
        core::alert_rules::list,
        &auth::JwtAuth {
            permission: READ_PERMISSION,
        },
    )
    .await
}

pub async fn get(
    state: web::Data<AppState>,
    request: HttpRequest,
    id: web::Path<String>,
) -> HttpResponse {
    services::server_wrap(
        state.get_ref().clone(),
        &request,
        id.into_inner(),
        core::alert_rules::get,
        &auth::JwtAuth {
            permission: READ_PERMISSION,
        },
    )
    .await
}

pub async fn create(
    state: web::Data<AppState>,
    request: HttpRequest,
    payload: web::Json<AlertRuleCreateRequest>,
) -> HttpResponse {
    services::server_wrap(
        state.get_ref().clone(),
        &request,
        payload.into_inner(),
        core::alert_rules::create,
        &auth::JwtAuth {
            permission: WRITE_PERMISSION,
        },
    )
    .await
}

pub async fn update(
    state: web::Data<AppState>,
    request: HttpRequest,
    id: web::Path<String>,
    payload: web::Json<AlertRuleUpdateRequest>,
) -> HttpResponse {
    services::server_wrap(
        state.get_ref().clone(),
        &request,
        (id.into_inner(), payload.into_inner()),
        core::alert_rules::update,
        &auth::JwtAuth {
            permission: WRITE_PERMISSION,
        },
    )
    .await
}

pub async fn delete(
    state: web::Data<AppState>,
    request: HttpRequest,
    id: web::Path<String>,
) -> HttpResponse {
    services::server_wrap(
        state.get_ref().clone(),
        &request,
        id.into_inner(),
        core::alert_rules::delete,
        &auth::JwtAuth {
            permission: WRITE_PERMISSION,
        },
    )
    .await
}
