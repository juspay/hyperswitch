use api_models::observability::alert_manager::thresholds::{
    ThresholdDeleteRequest, ThresholdDeleteResponse, ThresholdListResponse, ThresholdUpsertRequest,
    ThresholdUpsertResponse,
};
use error_stack::{report, ResultExt};

use crate::{
    db::thresholds::ThresholdsInterface,
    domain_models::{
        behaviour::Conversion,
        thresholds::{ThresholdOverride, ThresholdUpsertOutcome},
    },
    errors::alert_manager::{AlertManagerError, AlertManagerResponse},
    routes::AppState,
    types::ApplicationResponse,
};

const MAX_ACTIVE_THRESHOLD_RULES: i64 = 5000;

pub async fn list(state: AppState) -> AlertManagerResponse<ThresholdListResponse> {
    let overrides = state
        .store
        .list_threshold_overrides()
        .await
        .change_context(AlertManagerError::InternalServerError)
        .attach_printable("Failed to list threshold overrides")?;
    Ok(ApplicationResponse::json(ThresholdListResponse {
        overrides: overrides
            .into_iter()
            .map(|threshold| ThresholdOverride::convert_back(threshold).into())
            .collect(),
    }))
}

pub async fn upsert(
    state: AppState,
    request: ThresholdUpsertRequest,
) -> AlertManagerResponse<ThresholdUpsertResponse> {
    let threshold = ThresholdOverride::try_from(request)?;
    let outcome = state
        .store
        .upsert_threshold_override(threshold.construct_new(), MAX_ACTIVE_THRESHOLD_RULES)
        .await
        .change_context(AlertManagerError::InternalServerError)
        .attach_printable("Failed to upsert threshold override")?;
    match outcome.into() {
        ThresholdUpsertOutcome::Stored(threshold) => {
            Ok(ApplicationResponse::json(ThresholdUpsertResponse {
                threshold: threshold.into(),
            }))
        }
        ThresholdUpsertOutcome::ActiveRuleLimitReached => {
            Err(report!(AlertManagerError::ThresholdActiveRuleLimitReached))
        }
    }
}

pub async fn delete(
    state: AppState,
    request: ThresholdDeleteRequest,
) -> AlertManagerResponse<ThresholdDeleteResponse> {
    let tombstone = ThresholdOverride::try_from(request)?;
    state
        .store
        .delete_threshold_override(tombstone.construct_new())
        .await
        .change_context(AlertManagerError::InternalServerError)
        .attach_printable("Failed to tombstone threshold override")?;
    Ok(ApplicationResponse::json(ThresholdDeleteResponse {
        status: "deleted",
    }))
}
