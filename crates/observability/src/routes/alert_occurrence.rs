use actix_web::{web, HttpRequest, Responder};
use api_models::observability::alert_occurrence::{
    AlertLabelListConstraints, AlertOccurrenceListRequest,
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
pub async fn list_alert_occurrences(
    state: web::Data<AppState>,
    http_req: HttpRequest,
    payload: web::Json<AlertOccurrenceListRequest>,
) -> impl Responder {
    api::server_wrap(
        state,
        &http_req,
        |state, _auth| async move {
            core::alert_occurrence::list_alert_occurrences(state, payload.into_inner()).await
        },
        HyperswitchJwtAuth {
            permission: Permission::MerchantAlertRead,
        },
    )
    .await
}

#[instrument(skip_all)]
pub async fn get_alert_occurrence_by_id(
    state: web::Data<AppState>,
    http_req: HttpRequest,
    id: web::Path<String>,
) -> impl Responder {
    api::server_wrap(
        state,
        &http_req,
        |state, _auth| async move {
            core::alert_occurrence::get_alert_occurrence_by_id(state, id.into_inner()).await
        },
        HyperswitchJwtAuth {
            permission: Permission::MerchantAlertRead,
        },
    )
    .await
}

#[instrument(skip_all)]
pub async fn list_alert_labels_by_occurrence_id(
    state: web::Data<AppState>,
    http_req: HttpRequest,
    constraints: web::Query<AlertLabelListConstraints>,
) -> impl Responder {
    api::server_wrap(
        state,
        &http_req,
        |state, _auth| async move {
            core::alert_occurrence::list_alert_labels_by_occurrence_id(
                state,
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
