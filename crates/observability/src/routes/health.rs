use actix_web::{web, HttpRequest, Responder};
use router_env::instrument;

use super::AppState;
use crate::{
    core,
    services::{api, auth::NoAuth},
};

#[instrument(skip_all)]
pub async fn get_health(state: web::Data<AppState>, http_req: HttpRequest) -> impl Responder {
    api::server_wrap(NoAuth, &http_req, state, |_state, _auth| async move {
        core::health::health_check().await
    })
    .await
}

/// For monitoring, not Kubernetes probes: a Grafana blip would restart a healthy service.
#[instrument(skip_all)]
pub async fn get_deep_health(state: web::Data<AppState>, http_req: HttpRequest) -> impl Responder {
    // Boxed, as in the router: the checks run together, so the future is large.
    Box::pin(api::server_wrap(
        NoAuth,
        &http_req,
        state,
        |state, _auth| async move { core::health::deep_health_check(state).await },
    ))
    .await
}
