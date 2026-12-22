use actix_web::{web, HttpRequest, Responder};
use api_models::observability::notifier::NotifyRequest;
use router_env::instrument;

use super::AppState;
use crate::{
    core,
    services::{api, auth::InternalApiKeyAuth},
};

#[instrument(skip_all)]
pub async fn notify(
    state: web::Data<AppState>,
    http_req: HttpRequest,
    payload: web::Json<NotifyRequest>,
) -> impl Responder {
    api::server_wrap(
        state,
        &http_req,
        |state, _auth| async move { core::notifier::notify(state, payload.into_inner()).await },
        InternalApiKeyAuth,
    )
    .await
}
