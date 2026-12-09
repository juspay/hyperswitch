use api_models::observability::alert_occurrence as api;
use diesel_models::errors::DatabaseError;
use error_stack::ResultExt;

use crate::{
    domain_models::alert_occurrence::{
        AlertOccurrenceCursor, AlertOccurrencePage, CursorDirection,
    },
    errors::{ObservabilityApiResult, ObservabilityError},
    state::AppState,
};

pub async fn retrieve_alert_occurrence(
    state: AppState,
    id: String,
) -> ObservabilityApiResult<api::AlertOccurrenceResponse> {
    let occurrence = state
        .store
        .find_alert_occurrence(id)
        .await
        .map_err(|error| {
            let not_found = matches!(error.current_context(), DatabaseError::NotFound);
            error.change_context(if not_found {
                ObservabilityError::AlertOccurrenceNotFound
            } else {
                ObservabilityError::InternalServerError
            })
        })?;
    api::AlertOccurrenceResponse::try_from(occurrence)
}

pub async fn list_alert_occurrences(
    state: AppState,
    query: api::AlertOccurrenceListConstraints,
) -> ObservabilityApiResult<api::AlertOccurrenceListResponse> {
    let cursor = match (query.cursor_created_at, query.cursor_id) {
        (Some(created_at), Some(id)) => Some(AlertOccurrenceCursor { created_at, id }),
        (None, None) => None,
        _ => {
            return Err(error_stack::report!(ObservabilityError::InvalidRequest))
                .attach_printable("cursor_created_at and cursor_id must be sent together")
        }
    };
    let direction = match query.direction {
        api::CursorDirection::Next => CursorDirection::Next,
        api::CursorDirection::Previous => CursorDirection::Previous,
    };
    let cursor_supplied = cursor.is_some();
    let limit = u16::try_from(query.limit.as_u32()).unwrap_or(u16::MAX);

    let AlertOccurrencePage {
        occurrences,
        has_more,
    } = state
        .store
        .list_alert_occurrences(query.rule_id, cursor, direction, limit)
        .await
        .change_context(ObservabilityError::InternalServerError)
        .attach_printable("Failed to list alert occurrences")?;

    let first = occurrences.first().map(api::AlertOccurrenceCursor::from);
    let last = occurrences.last().map(api::AlertOccurrenceCursor::from);
    let (next_cursor, prev_cursor) = match direction {
        CursorDirection::Next => (
            has_more.then_some(last).flatten(),
            cursor_supplied.then_some(first).flatten(),
        ),
        CursorDirection::Previous => (
            cursor_supplied.then_some(last).flatten(),
            has_more.then_some(first).flatten(),
        ),
    };

    Ok(api::AlertOccurrenceListResponse {
        items: occurrences
            .into_iter()
            .map(api::AlertOccurrenceResponse::try_from)
            .collect::<ObservabilityApiResult<_>>()?,
        next_cursor,
        prev_cursor,
    })
}
