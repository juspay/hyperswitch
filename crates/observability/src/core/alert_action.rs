use api_models::observability::alert_action as api;
use common_enums::observability::alert_action::AlertActionStatus;
use diesel_models::observability::alert_action::AlertActionUpdate;
use error_stack::ResultExt;

use crate::{
    db::alert_action::AlertActionInterface,
    domain_models::{alert_action::AlertAction, behaviour::Conversion},
    errors::{
        alert_action::{AlertActionError, AlertActionResponse},
        utils::StorageErrorExt,
    },
    routes::AppState,
    types::ApplicationResponse,
};

pub async fn create_alert_action(
    state: AppState,
    request: api::AlertActionCreateRequest,
) -> AlertActionResponse<api::AlertActionResponse> {
    let action = AlertAction::new(
        request.rule_id,
        request.config,
        request.priority,
        request.user_id,
    );
    action.validate(&state)?;
    let stored = state
        .store
        .insert_alert_action(action.construct_new())
        .await
        .to_duplicate_response(AlertActionError::PriorityAlreadyInUse)?;
    Ok(ApplicationResponse::json(
        AlertAction::convert_back(stored).into(),
    ))
}

pub async fn list_alert_actions(
    state: AppState,
    constraints: api::AlertActionListConstraints,
) -> AlertActionResponse<api::AlertActionListResponse> {
    let actions = state
        .store
        .list_latest_alert_action_versions(constraints.rule_id)
        .await
        .change_context(AlertActionError::InternalServerError)
        .attach_printable("Failed to list alert actions")?;
    Ok(ApplicationResponse::json(api::AlertActionListResponse {
        items: actions
            .into_iter()
            .map(|action| AlertAction::convert_back(action).into())
            .collect(),
    }))
}

pub async fn get_alert_action_by_id(
    state: AppState,
    alert_action_id: String,
) -> AlertActionResponse<api::AlertActionResponse> {
    let action = state
        .store
        .find_latest_alert_action_version_by_id(alert_action_id)
        .await
        .to_not_found_response(AlertActionError::ActionNotFound)
        .map(AlertAction::convert_back)?;
    Ok(ApplicationResponse::json(action.into()))
}

pub async fn update_alert_action(
    state: AppState,
    alert_action_id: String,
    request: api::AlertActionUpdateRequest,
) -> AlertActionResponse<api::AlertActionResponse> {
    let action = state
        .store
        .find_latest_alert_action_version_by_id(alert_action_id)
        .await
        .to_not_found_response(AlertActionError::ActionNotFound)
        .map(AlertAction::convert_back)?;

    let action = if let Some(config) = request.config {
        let replaced_id = action.id.clone();
        let next_version = action.update_config(config, request.user_id);
        // Checked before anything changes, so a rejected config leaves the current version live.
        next_version.validate(&state)?;
        // Only one unarchived action of a rule may hold a priority, so the version being replaced
        // gives its priority up before the next one takes it.
        state
            .store
            .update_alert_action_by_id(
                replaced_id,
                AlertActionUpdate::StatusUpdate {
                    status: AlertActionStatus::Archived,
                },
            )
            .await
            .to_not_found_response(AlertActionError::ActionNotFound)?;
        state
            .store
            .insert_alert_action(next_version.construct_new())
            .await
            .to_duplicate_response(AlertActionError::PriorityAlreadyInUse)
            .map(AlertAction::convert_back)?
    } else {
        action
    };

    let action = if let Some(status) = request.status {
        state
            .store
            .update_alert_action_by_id(action.id, AlertActionUpdate::StatusUpdate { status })
            .await
            .to_duplicate_response(AlertActionError::PriorityAlreadyInUse)
            .map(AlertAction::convert_back)?
    } else {
        action
    };

    let action = if let Some(priority) = request.priority {
        state
            .store
            .update_alert_action_by_id(action.id, AlertActionUpdate::PriorityUpdate { priority })
            .await
            .to_duplicate_response(AlertActionError::PriorityAlreadyInUse)
            .map(AlertAction::convert_back)?
    } else {
        action
    };

    Ok(ApplicationResponse::json(action.into()))
}
