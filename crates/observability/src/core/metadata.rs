use api_models::observability::alert_manager::metadata::{
    AlertMetadataListRequest, AlertMetadataListResponse, AlertMetadataPatchRequest,
    AlertMetadataPatchResponse,
};
use error_stack::ResultExt;

use crate::{
    db::metadata::AlertMetadataInterface,
    domain_models::{
        behaviour::Conversion,
        metadata::{AlertMetadataEntry, AlertMetadataPatch},
    },
    errors::alert_manager::{AlertManagerError, AlertManagerResponse},
    routes::AppState,
    types::ApplicationResponse,
};

pub async fn list(state: AppState) -> AlertManagerResponse<AlertMetadataListResponse> {
    let entries = state
        .store
        .list_alert_metadata()
        .await
        .change_context(AlertManagerError::InternalServerError)
        .attach_printable("Failed to list alert metadata")?;
    Ok(ApplicationResponse::json(AlertMetadataListResponse {
        entries: entries
            .into_iter()
            .map(|entry| AlertMetadataEntry::convert_back(entry).into())
            .collect(),
    }))
}

pub async fn list_by_constraints(
    state: AppState,
    request: AlertMetadataListRequest,
) -> AlertManagerResponse<AlertMetadataListResponse> {
    let entries = state
        .store
        .list_alert_metadata_by_constraints(request.ids, request.updated_by)
        .await
        .change_context(AlertManagerError::InternalServerError)
        .attach_printable("Failed to list alert metadata by constraints")?;
    Ok(ApplicationResponse::json(AlertMetadataListResponse {
        entries: entries
            .into_iter()
            .map(|entry| AlertMetadataEntry::convert_back(entry).into())
            .collect(),
    }))
}

pub async fn patch(
    state: AppState,
    id: String,
    request: AlertMetadataPatchRequest,
) -> AlertManagerResponse<AlertMetadataPatchResponse> {
    let (new, changeset) = AlertMetadataPatch::try_from_request(id, request)?.into_storage();
    let stored = state
        .store
        .patch_alert_metadata(new, changeset)
        .await
        .change_context(AlertManagerError::InternalServerError)
        .attach_printable("Failed to patch alert metadata")?;
    Ok(ApplicationResponse::json(AlertMetadataPatchResponse {
        ok: true,
        id: stored.id,
    }))
}
