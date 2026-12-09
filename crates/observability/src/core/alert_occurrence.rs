use api_models::observability::alert_occurrence as api;
use common_types::observability::pagination::CursorPage;
use error_stack::ResultExt;

use crate::{
    db::alert_occurrence::AlertOccurrenceInterface,
    domain_models::{
        alert_occurrence::{
            AlertOccurrence, ALERT_OCCURRENCE_LIST_DEFAULT_LIMIT, ALERT_OCCURRENCE_LIST_MAX_LIMIT,
        },
        behaviour::Conversion,
    },
    errors::{
        alert_occurrence::{AlertOccurrenceError, AlertOccurrenceResponse},
        utils::StorageErrorExt,
    },
    routes::AppState,
    types::ApplicationResponse,
};

pub async fn get_alert_occurrence_by_id(
    state: AppState,
    id: String,
) -> AlertOccurrenceResponse<api::AlertOccurrenceResponse> {
    let occurrence = state
        .store
        .find_alert_occurrence_by_id(id)
        .await
        .to_not_found_response(AlertOccurrenceError::OccurrenceNotFound)?;
    Ok(ApplicationResponse::json(
        AlertOccurrence::convert_back(occurrence).into(),
    ))
}

pub async fn list_alert_occurrences(
    state: AppState,
    request: api::AlertOccurrenceListRequest,
) -> AlertOccurrenceResponse<api::AlertOccurrenceListPage> {
    let api::AlertOccurrenceListRequest {
        filters,
        cursor_payload,
    } = request;
    let pagination = cursor_payload.clone().into_query(
        ALERT_OCCURRENCE_LIST_DEFAULT_LIMIT,
        ALERT_OCCURRENCE_LIST_MAX_LIMIT,
    );
    let page = state
        .store
        .list_alert_occurrences(filters.rule_id, pagination)
        .await
        .change_context(AlertOccurrenceError::InternalServerError)
        .attach_printable("Failed to list alert occurrences")?;
    let occurrences: Vec<AlertOccurrence> = page
        .rows
        .into_iter()
        .map(AlertOccurrence::convert_back)
        .collect();
    let (next_cursor, prev_cursor) = cursor_payload.build_cursors(&occurrences, page.has_more);
    Ok(ApplicationResponse::json(CursorPage {
        items: occurrences.into_iter().map(Into::into).collect(),
        next_cursor,
        prev_cursor,
    }))
}

pub async fn list_alert_labels_by_occurrence_id(
    state: AppState,
    constraints: api::AlertLabelListConstraints,
) -> AlertOccurrenceResponse<api::AlertLabelListResponse> {
    let labels = state
        .store
        .list_alert_labels_by_occurrence_id(constraints.occurrence_id.clone())
        .await
        .change_context(AlertOccurrenceError::InternalServerError)
        .attach_printable("Failed to list alert labels")?;
    Ok(ApplicationResponse::json(api::AlertLabelListResponse {
        occurrence_id: constraints.occurrence_id,
        labels: labels
            .into_iter()
            .map(|label| api::AlertLabelResponse {
                key: label.key,
                value: label.value,
            })
            .collect(),
    }))
}
