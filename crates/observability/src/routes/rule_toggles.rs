use actix_web::{web, HttpRequest, Responder};
use api_models::observability::alert_manager::rule_toggles::RuleToggleSetRequest;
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
        |state, _auth| async move { core::rule_toggles::list(state).await },
    )
    .await
}

#[instrument(skip_all)]
pub async fn set(
    state: web::Data<AppState>,
    http_req: HttpRequest,
    rule_id: web::Path<String>,
    payload: web::Json<RuleToggleSetRequest>,
) -> impl Responder {
    api::server_wrap(
        InternalApiKeyAuth,
        &http_req,
        state,
        |state, _auth| async move {
            core::rule_toggles::set(state, rule_id.into_inner(), payload.into_inner()).await
        },
    )
    .await
}
