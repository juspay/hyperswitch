use api_models::observability::alert_manager::lifecycle_events::{
    LifecycleEventListConstraints, LifecycleEventsBatchRequest, LifecycleEventsBatchResponse,
    LifecycleEventsListResponse, LifecycleEventsPageResponse, LifecycleEventsQuery,
};
use diesel_models::observability::alert_manager::lifecycle_events::LifecycleEventListParams;
use error_stack::ResultExt;

use crate::{
    db::lifecycle_events::LifecycleEventsInterface,
    domain_models::{
        behaviour::Conversion,
        lifecycle_events::{LifecycleEvent, LifecycleEventsBatch},
    },
    errors::alert_manager::{AlertManagerError, AlertManagerResponse},
    routes::AppState,
    types::ApplicationResponse,
    utils::ForeignFrom,
};

pub async fn list(
    state: AppState,
    query: LifecycleEventsQuery,
) -> AlertManagerResponse<LifecycleEventsListResponse> {
    let events = state
        .store
        .list_lifecycle_events(query.from, query.to)
        .await
        .change_context(AlertManagerError::InternalServerError)
        .attach_printable("Failed to list alert lifecycle events")?;
    Ok(ApplicationResponse::json(LifecycleEventsListResponse {
        events: events
            .into_iter()
            .map(|event| LifecycleEvent::convert_back(event).into())
            .collect(),
        server_time: common_utils::date_time::now(),
    }))
}

pub async fn list_by_constraints(
    state: AppState,
    constraints: LifecycleEventListConstraints,
) -> AlertManagerResponse<LifecycleEventsPageResponse> {
    let params = LifecycleEventListParams::foreign_from(constraints);
    let total_count = state
        .store
        .count_lifecycle_events_by_params(&params)
        .await
        .change_context(AlertManagerError::InternalServerError)
        .attach_printable("Failed to count alert lifecycle events by constraints")?;
    let events = state
        .store
        .list_lifecycle_events_by_params(&params)
        .await
        .change_context(AlertManagerError::InternalServerError)
        .attach_printable("Failed to list alert lifecycle events by constraints")?;
    Ok(ApplicationResponse::json(LifecycleEventsPageResponse {
        total_count,
        events: events
            .into_iter()
            .map(|event| LifecycleEvent::convert_back(event).into())
            .collect(),
        server_time: common_utils::date_time::now(),
    }))
}

pub async fn replace_batch(
    state: AppState,
    request: LifecycleEventsBatchRequest,
) -> AlertManagerResponse<LifecycleEventsBatchResponse> {
    let batch = LifecycleEventsBatch::try_from_request(request, common_utils::date_time::now())?;
    let rows = batch
        .events
        .into_iter()
        .map(Conversion::construct_new)
        .collect();
    let persisted = state
        .store
        .replace_lifecycle_events(rows, batch.retention_cutoff)
        .await
        .change_context(AlertManagerError::InternalServerError)
        .attach_printable("Failed to persist alert lifecycle events")?;
    Ok(ApplicationResponse::json(LifecycleEventsBatchResponse {
        ok: true,
        persisted,
    }))
}
