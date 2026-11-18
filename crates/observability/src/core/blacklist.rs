use api_models::observability::alert_manager::blacklist::{
    BlacklistDeleteRequest, BlacklistDeleteResponse, BlacklistListResponse, BlacklistUpsertRequest,
    BlacklistUpsertResponse,
};
use error_stack::{report, ResultExt};

use crate::{
    db::blacklist::BlacklistInterface,
    domain_models::{
        behaviour::Conversion,
        blacklist::{BlacklistEntry, BlacklistUpsertOutcome},
    },
    errors::alert_manager::{AlertManagerError, AlertManagerResponse},
    routes::AppState,
    types::ApplicationResponse,
};

const MAX_ACTIVE_BLACKLIST_RULES: i64 = 5000;

pub async fn list(state: AppState) -> AlertManagerResponse<BlacklistListResponse> {
    let entries = state
        .store
        .list_blacklist_entries()
        .await
        .change_context(AlertManagerError::InternalServerError)
        .attach_printable("Failed to list blacklist entries")?;
    Ok(ApplicationResponse::json(BlacklistListResponse {
        entries: entries
            .into_iter()
            .map(|entry| BlacklistEntry::convert_back(entry).into())
            .collect(),
    }))
}

pub async fn upsert(
    state: AppState,
    request: BlacklistUpsertRequest,
) -> AlertManagerResponse<BlacklistUpsertResponse> {
    let entry = BlacklistEntry::try_from(request)?;
    let outcome = state
        .store
        .upsert_blacklist_entry(entry.construct_new(), MAX_ACTIVE_BLACKLIST_RULES)
        .await
        .change_context(AlertManagerError::InternalServerError)
        .attach_printable("Failed to upsert blacklist entry")?;
    match outcome.into() {
        BlacklistUpsertOutcome::Stored(entry) => {
            Ok(ApplicationResponse::json(BlacklistUpsertResponse {
                status: "SUCCESS",
                rule_id: entry.rule_id,
                merchant_id: entry.merchant_id,
            }))
        }
        BlacklistUpsertOutcome::ActiveRuleLimitReached => {
            Err(report!(AlertManagerError::BlacklistActiveRuleLimitReached))
        }
    }
}

pub async fn delete(
    state: AppState,
    request: BlacklistDeleteRequest,
) -> AlertManagerResponse<BlacklistDeleteResponse> {
    let tombstone = BlacklistEntry::try_from(request)?;
    state
        .store
        .delete_blacklist_entry(tombstone.construct_new())
        .await
        .change_context(AlertManagerError::InternalServerError)
        .attach_printable("Failed to tombstone blacklist entry")?;
    Ok(ApplicationResponse::json(BlacklistDeleteResponse {
        status: "SUCCESS",
    }))
}
