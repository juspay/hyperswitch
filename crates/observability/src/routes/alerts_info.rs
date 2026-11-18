use actix_web::{web, HttpRequest, Responder};
use api_models::observability::alert_manager::alerts_info::AlertsInfoCreateRequest;
use router_env::instrument;

use super::AppState;
use crate::{
    core,
    services::{api, auth::InternalApiKeyAuth},
};

#[instrument(skip_all)]
pub async fn create(
    state: web::Data<AppState>,
    http_req: HttpRequest,
    payload: web::Json<AlertsInfoCreateRequest>,
) -> impl Responder {
    api::server_wrap(
        InternalApiKeyAuth,
        &http_req,
        state,
        |state, _auth| async move {
            core::alerts_info::create_alert_info(state, payload.into_inner()).await
        },
    )
    .await
}
