use actix_web::{web, HttpRequest, Responder};
use router_env::instrument;

use super::AppState;
use crate::{
    core,
    services::{api, auth::InternalApiKeyAuth},
};

#[instrument(skip_all)]
pub async fn run_due_alert_rules(
    state: web::Data<AppState>,
    http_req: HttpRequest,
) -> impl Responder {
    api::server_wrap(
        InternalApiKeyAuth,
        &http_req,
        state,
        |state, _auth| async move { core::metrics::run_due_alert_rules(state).await },
    )
    .await
}
