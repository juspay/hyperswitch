use api_models::observability::alert_rules::{
    AlertRuleCreateRequest, AlertRuleDatapointsConstraints, AlertRuleDatapointsResponse,
    AlertRuleListResponse, AlertRuleResponse, AlertRuleUpdateRequest,
};
use common_utils::date_time;
use error_stack::{report, ResultExt};

use crate::{
    db::alert_rules::AlertRulesInterface,
    domain::metrics::{implementations::query::AlertQueryExt, EvaluationWindow},
    domain_models::{
        alert_rules::{StoredAlertRule, MAX_DATAPOINTS_PER_SERIES},
        behaviour::Conversion,
    },
    errors::{
        alert_rules::{AlertRulesError, AlertRulesResponse},
        utils::StorageErrorExt,
    },
    routes::AppState,
    services::metrics::MetricsSources,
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

pub async fn get_alert_rule_datapoints(
    state: AppState,
    id: String,
    constraints: AlertRuleDatapointsConstraints,
) -> AlertRulesResponse<AlertRuleDatapointsResponse> {
    let rule = state
        .store
        .find_alert_rule_by_id(id)
        .await
        .to_not_found_response(AlertRulesError::RuleNotFound)
        .map(StoredAlertRule::convert_back)?;
    let period_seconds = rule.config.query.period();
    let range_seconds =
        u32::try_from((constraints.end_time - constraints.start_time).whole_seconds())
            .ok()
            .filter(|seconds| *seconds > 0)
            .ok_or_else(|| report!(AlertRulesError::InvalidTimeRange))?;
    if constraints.end_time > date_time::now() {
        return Err(report!(AlertRulesError::EndTimeInFuture));
    }
    if range_seconds
        .checked_div(period_seconds)
        .unwrap_or(u32::MAX)
        > MAX_DATAPOINTS_PER_SERIES
    {
        return Err(report!(AlertRulesError::TimeRangeTooLong));
    }
    let window = EvaluationWindow::new(constraints.end_time, period_seconds, 0, range_seconds)
        .change_context(AlertRulesError::InvalidTimeRange)?;
    let series = rule
        .config
        .query
        .read_series(&MetricsSources::from_settings(&state), &window)
        .await
        .change_context(AlertRulesError::InternalServerError)
        .attach_printable("Failed to read the rule's datapoints")?;
    Ok(ApplicationResponse::json(AlertRuleDatapointsResponse {
        period_seconds,
        series: series.into_iter().map(Into::into).collect(),
    }))
}
