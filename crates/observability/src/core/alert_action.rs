use api_models::observability::alert_action as api;
use common_enums::observability::alert_action::AlertActionStatus;
use common_utils::{date_time, generate_time_ordered_id};
use diesel_models::observability::alert_action::AlertActionUpdate;
use error_stack::{report, ResultExt};

use crate::{
    db::alert_action::AlertActionInterface,
    domain_models::{alert_action::AlertAction, behaviour::Conversion},
    errors::{
        alert_action::{AlertActionError, AlertActionResponse, AlertActionResult},
        utils::StorageErrorExt,
    },
    routes::AppState,
    types::ApplicationResponse,
};

pub async fn create_alert_action(
    state: AppState,
    user_id: String,
    request: api::AlertActionCreateRequest,
) -> AlertActionResponse<api::AlertActionResponse> {
    let priority = match request.priority {
        Some(priority) => priority,
        None => list_rule_actions(&state, &request.rule_id)
            .await?
            .last()
            .map_or(1, |action| action.priority.saturating_add(1)),
    };
    let id = generate_time_ordered_id("act");
    let action = AlertAction {
        id: id.clone(),
        alert_action_id: id,
        version: 1,
        rule_id: request.rule_id,
        config: request.config,
        status: AlertActionStatus::Active,
        priority,
        created_by: user_id,
        created_at: date_time::now(),
    };
    let stored = state
        .store
        .insert_alert_action(action.construct_new())
        .await
        .change_context(AlertActionError::InternalServerError)
        .attach_printable("Failed to insert alert action")?;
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
    let action = find_latest_alert_action(&state, alert_action_id).await?;
    Ok(ApplicationResponse::json(action.into()))
}

pub async fn update_alert_action(
    state: AppState,
    user_id: String,
    alert_action_id: String,
    request: api::AlertActionUpdateRequest,
) -> AlertActionResponse<api::AlertActionResponse> {
    let latest = find_latest_alert_action(&state, alert_action_id).await?;
    if latest.version != request.version {
        return Err(report!(AlertActionError::VersionConflict));
    }
    let next = AlertAction {
        id: generate_time_ordered_id("act"),
        version: latest.version.saturating_add(1),
        config: request.config,
        created_by: user_id,
        created_at: date_time::now(),
        ..latest
    };
    let stored = state
        .store
        .insert_alert_action(next.construct_new())
        .await
        .change_context(AlertActionError::InternalServerError)
        .attach_printable("Failed to insert alert action version")?;
    Ok(ApplicationResponse::json(
        AlertAction::convert_back(stored).into(),
    ))
}

pub async fn deactivate_alert_action(
    state: AppState,
    alert_action_id: String,
) -> AlertActionResponse<api::AlertActionResponse> {
    update_latest_alert_action(
        &state,
        alert_action_id,
        AlertActionUpdate::StatusUpdate {
            status: AlertActionStatus::Inactive,
        },
    )
    .await
}

pub async fn update_alert_action_priority(
    state: AppState,
    alert_action_id: String,
    request: api::AlertActionPriorityUpdateRequest,
) -> AlertActionResponse<api::AlertActionResponse> {
    update_latest_alert_action(
        &state,
        alert_action_id,
        AlertActionUpdate::PriorityUpdate {
            priority: request.priority,
        },
    )
    .await
}

pub async fn list_rule_actions(
    state: &AppState,
    rule_id: &str,
) -> AlertActionResult<Vec<AlertAction>> {
    let mut actions: Vec<AlertAction> = state
        .store
        .list_latest_alert_action_versions(Some(rule_id.to_owned()))
        .await
        .change_context(AlertActionError::InternalServerError)
        .attach_printable("Failed to list alert actions")?
        .into_iter()
        .map(AlertAction::convert_back)
        .filter(|action| match action.status {
            AlertActionStatus::Active => true,
            AlertActionStatus::Inactive => false,
        })
        .collect();
    actions.sort_by_key(|action| action.priority);
    Ok(actions)
}

async fn find_latest_alert_action(
    state: &AppState,
    alert_action_id: String,
) -> AlertActionResult<AlertAction> {
    state
        .store
        .find_latest_alert_action_version_by_id(alert_action_id)
        .await
        .to_not_found_response(AlertActionError::ActionNotFound)
        .map(AlertAction::convert_back)
}

async fn update_latest_alert_action(
    state: &AppState,
    alert_action_id: String,
    update: AlertActionUpdate,
) -> AlertActionResponse<api::AlertActionResponse> {
    let latest = find_latest_alert_action(state, alert_action_id).await?;
    let updated = state
        .store
        .update_alert_action_by_id(latest.id, update)
        .await
        .to_not_found_response(AlertActionError::ActionNotFound)?;
    Ok(ApplicationResponse::json(
        AlertAction::convert_back(updated).into(),
    ))
}
