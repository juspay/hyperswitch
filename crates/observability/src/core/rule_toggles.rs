use api_models::observability::alert_manager::rule_toggles::{
    RuleToggleListResponse, RuleToggleSetRequest, RuleToggleSetResponse,
};
use error_stack::ResultExt;

use crate::{
    db::rule_toggles::RuleTogglesInterface,
    domain_models::{behaviour::Conversion, rule_toggles::RuleToggle},
    errors::alert_manager::{AlertManagerError, AlertManagerResponse},
    routes::AppState,
    types::ApplicationResponse,
};

pub async fn list(state: AppState) -> AlertManagerResponse<RuleToggleListResponse> {
    let toggles = state
        .store
        .list_rule_toggles()
        .await
        .change_context(AlertManagerError::InternalServerError)
        .attach_printable("Failed to list rule toggles")?;
    Ok(ApplicationResponse::json(RuleToggleListResponse {
        toggles: toggles
            .into_iter()
            .map(|toggle| RuleToggle::convert_back(toggle).into())
            .collect(),
    }))
}

pub async fn set(
    state: AppState,
    rule_id: String,
    request: RuleToggleSetRequest,
) -> AlertManagerResponse<RuleToggleSetResponse> {
    let toggle = RuleToggle::try_from_request(rule_id, request)?;
    let stored = state
        .store
        .set_rule_toggle(toggle.construct_new())
        .await
        .change_context(AlertManagerError::InternalServerError)
        .attach_printable("Failed to set rule toggle")?;
    Ok(ApplicationResponse::json(RuleToggleSetResponse {
        ok: true,
        id: stored.rule_id,
        is_enabled: stored.is_enabled,
    }))
}
