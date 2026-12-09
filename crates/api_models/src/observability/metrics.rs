use std::collections::BTreeMap;

use common_enums::observability::alert_rules::{OccurrenceReason, Severity};
use serde::Serialize;
use time::PrimitiveDateTime;

#[derive(Debug, Serialize)]
pub struct EvaluationResponse {
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub evaluated_at: PrimitiveDateTime,
    pub rules: Vec<RuleEvaluation>,
}

#[derive(Debug, Serialize)]
pub struct RuleEvaluation {
    pub rule_id: String,
    pub outcomes: Vec<EvaluationOutcome>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EvaluationOutcome {
    Occurrence(AlertOccurrence),
    NoData { labels: BTreeMap<String, String> },
    Failure { error: String },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AlertOccurrence {
    pub rule_id: String,
    pub severity: Severity,
    pub reason: OccurrenceReason,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub threshold: Option<f64>,
    pub description: String,
    pub labels: BTreeMap<String, String>,
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub occurred_at: PrimitiveDateTime,
}
