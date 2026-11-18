use api_models::observability::alert_manager::dictionary::{
    DictionaryListResponse, DictionaryUpsertRequest, DictionaryUpsertResponse,
};
use error_stack::ResultExt;

use crate::{
    db::dictionary::DictionaryInterface,
    domain_models::{behaviour::Conversion, dictionary::DictionaryEntry},
    errors::alert_manager::{AlertManagerError, AlertManagerResponse},
    routes::AppState,
    types::ApplicationResponse,
};

pub async fn list(state: AppState) -> AlertManagerResponse<DictionaryListResponse> {
    let entries = state
        .store
        .list_dictionary_entries()
        .await
        .change_context(AlertManagerError::InternalServerError)
        .attach_printable("Failed to list dictionary entries")?;
    Ok(ApplicationResponse::json(DictionaryListResponse {
        entries: entries
            .into_iter()
            .map(|entry| DictionaryEntry::convert_back(entry).into())
            .collect(),
    }))
}

pub async fn upsert(
    state: AppState,
    request: DictionaryUpsertRequest,
) -> AlertManagerResponse<DictionaryUpsertResponse> {
    let entry = DictionaryEntry::try_from(request)?;
    let stored = state
        .store
        .upsert_dictionary_entry(entry.construct_new())
        .await
        .change_context(AlertManagerError::InternalServerError)
        .attach_printable("Failed to upsert dictionary entry")?;
    Ok(ApplicationResponse::json(DictionaryUpsertResponse {
        ok: true,
        name: stored.name,
        key: stored.key,
    }))
}
