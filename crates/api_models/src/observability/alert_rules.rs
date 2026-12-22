use std::collections::BTreeMap;

use common_enums::observability::alert_rules::{AlertRuleStatus, MetricGranularity};
use common_types::observability::alert_rules::AlertRuleConfig;
use serde::{Deserialize, Serialize};
use time::PrimitiveDateTime;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlertRuleCreateRequest {
    pub id: String,
    pub name: String,
    pub status: AlertRuleStatus,
    pub alerts_configuration: AlertRuleConfig,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlertRuleUpdateRequest {
    pub name: String,
    pub status: AlertRuleStatus,
    pub alerts_configuration: AlertRuleConfig,
}

#[derive(Clone, Debug, Serialize)]
pub struct AlertRuleResponse {
    pub id: String,
    pub name: String,
    pub status: AlertRuleStatus,
    pub alerts_configuration: AlertRuleConfig,
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub next_run_at: PrimitiveDateTime,
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub created_at: PrimitiveDateTime,
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub last_modified_at: PrimitiveDateTime,
}

#[derive(Clone, Debug, Serialize)]
pub struct AlertRuleListResponse {
    pub rules: Vec<AlertRuleResponse>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlertRuleDatapointsConstraints {
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub start_time: PrimitiveDateTime,
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub end_time: PrimitiveDateTime,
    pub granularity: MetricGranularity,
}

#[derive(Clone, Debug, Serialize)]
pub struct AlertRuleDatapointsResponse {
    pub period_seconds: u32,
    pub series: Vec<AlertRuleSeries>,
}

#[derive(Clone, Debug, Serialize)]
pub struct AlertRuleSeries {
    pub labels: BTreeMap<String, String>,
    pub points: Vec<AlertRulePoint>,
}

#[derive(Clone, Debug, Serialize)]
pub struct AlertRulePoint {
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub timestamp: PrimitiveDateTime,
    pub value: f64,
}
