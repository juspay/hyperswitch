//! Authenticated handlers for recorded alert fires.

use actix_web::{web, HttpRequest, HttpResponse};
use api_models::observability::alert_occurrence::AlertOccurrenceListConstraints;

use crate::{auth, core, services, state::AppState};

pub async fn alert_occurrence_list(
    state: web::Data<AppState>,
    request: HttpRequest,
    query: web::Query<AlertOccurrenceListConstraints>,
) -> HttpResponse {
    services::server_wrap(
        state.get_ref().clone(),
        &request,
        query.into_inner(),
        core::alert_occurrence::list_alert_occurrences,
        &auth::InternalApiKeyAuth,
    )
    .await
}

pub async fn alert_occurrence_retrieve(
    state: web::Data<AppState>,
    request: HttpRequest,
    id: web::Path<String>,
) -> HttpResponse {
    services::server_wrap(
        state.get_ref().clone(),
        &request,
        id.into_inner(),
        core::alert_occurrence::retrieve_alert_occurrence,
        &auth::InternalApiKeyAuth,
    )
    .await
}
