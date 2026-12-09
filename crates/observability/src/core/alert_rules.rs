use api_models::observability::alert_rules::{
    AlertRuleCreateRequest, AlertRuleListResponse, AlertRuleResponse, AlertRuleUpdateRequest,
};
use common_utils::date_time;
use error_stack::ResultExt;

use crate::{
    db::alert_rules::AlertRulesInterface,
    domain_models::{alert_rules::StoredAlertRule, behaviour::Conversion},
    errors::{
        alert_rules::{AlertRulesError, AlertRulesResponse},
        utils::StorageErrorExt,
    },
    routes::AppState,
    types::ApplicationResponse,
};

pub async fn list_alert_rules(state: AppState) -> AlertRulesResponse<AlertRuleListResponse> {
    let rules = state
        .store
        .list_alert_rules()
        .await
        .change_context(AlertRulesError::InternalServerError)
        .attach_printable("Failed to list alert rules")?;
    Ok(ApplicationResponse::json(AlertRuleListResponse {
        rules: rules
            .into_iter()
            .map(|rule| StoredAlertRule::convert_back(rule).into())
            .collect(),
    }))
}

pub async fn get_alert_rule_by_id(
    state: AppState,
    id: String,
) -> AlertRulesResponse<AlertRuleResponse> {
    let rule = state
        .store
        .find_alert_rule_by_id(id)
        .await
        .to_not_found_response(AlertRulesError::RuleNotFound)?;
    Ok(ApplicationResponse::json(
        StoredAlertRule::convert_back(rule).into(),
    ))
}

pub async fn create_alert_rule(
    state: AppState,
    request: AlertRuleCreateRequest,
) -> AlertRulesResponse<AlertRuleResponse> {
    let settings = state.conf.metrics.get_inner();
    let rule = StoredAlertRule::try_from_create_request(request, settings, date_time::now())?;
    let stored = state
        .store
        .insert_alert_rule(rule.construct_new())
        .await
        .to_duplicate_response(AlertRulesError::RuleAlreadyExists)?;
    Ok(ApplicationResponse::json(
        StoredAlertRule::convert_back(stored).into(),
    ))
}

pub async fn update_alert_rule(
    state: AppState,
    id: String,
    request: AlertRuleUpdateRequest,
) -> AlertRulesResponse<AlertRuleResponse> {
    let settings = state.conf.metrics.get_inner();
    let update = StoredAlertRule::try_update_from_request(request, settings)?;
    let stored = state
        .store
        .update_alert_rule_by_id(id, update)
        .await
        .to_not_found_response(AlertRulesError::RuleNotFound)?;
    Ok(ApplicationResponse::json(
        StoredAlertRule::convert_back(stored).into(),
    ))
}
