use actix_web::{web, HttpRequest, Responder};
use api_models::observability::monitoring::GrafanaAuthRequest;
use router_env::instrument;

use super::AppState;
use crate::{
    core,
    services::{
        api,
        auth::{HyperswitchJwtAuth, NoAuth, Permission},
    },
};

#[instrument(skip_all)]
pub async fn authorize_grafana_user(
    state: web::Data<AppState>,
    http_req: HttpRequest,
    payload: web::Json<GrafanaAuthRequest>,
) -> impl Responder {
    api::server_wrap(
        state,
        &http_req,
        |state, _auth| async move {
            core::monitoring::authorize_grafana_user(state, payload.into_inner()).await
        },
        NoAuth,
    )
    .await
}

#[instrument(skip_all)]
pub async fn create_grafana_session(
    state: web::Data<AppState>,
    http_req: HttpRequest,
    id: web::Path<String>,
) -> impl Responder {
    api::server_wrap(
        state,
        &http_req,
        |state, token| async move {
            core::monitoring::create_grafana_session(state, id.into_inner(), token).await
        },
        HyperswitchJwtAuth {
            permission: Permission::MerchantMonitoringRead,
        },
    )
    .await
}
