use std::collections::BTreeMap;

use api_models::observability::{
    alert_occurrence as api,
    notifier::{AlertNotification, AlertSeverity},
};
use common_enums::observability::alert_rules::Severity;
use common_types::observability::{
    alert_occurrence::{AlertOccurrenceData, AlertOccurrenceDataV1},
    alert_rules::AlertQuery,
};
use diesel_models::observability::alert_occurrence as storage;
use hyperswitch_masking::Secret;
use time::PrimitiveDateTime;
use url::Url;

use super::{alert_label::AlertLabel, alert_rules::StoredAlertRule, behaviour::Conversion};
use crate::{
    domain::metrics::{Breach, MetricPoint},
    utils::ForeignFrom,
};

pub const ALERT_OCCURRENCE_LIST_DEFAULT_LIMIT: u16 = 10;
pub const ALERT_OCCURRENCE_LIST_MAX_LIMIT: u16 = 100;

const OCCURRENCE_ID_PREFIX: &str = "occ";
const SEVERITY_LABEL: &str = "severity";
const REASON_LABEL: &str = "reason";
const ERROR_MAX_CHARS: usize = 1500;
const ERROR_LABELS: [&str; 7] = [
    "extra_error",
    "extra_retries_error",
    "extra_serialization_error",
    "error",
    "error_message",
    "error_str",
    "message",
];

#[derive(Clone, Debug, PartialEq)]
pub struct AlertOccurrence {
    pub id: String,
    pub rule_id: String,
    pub severity: Severity,
    pub occurrence_data: AlertOccurrenceData,
    pub created_at: PrimitiveDateTime,
    pub last_modified_at: PrimitiveDateTime,
}

impl Conversion for AlertOccurrence {
    type DstType = storage::AlertOccurrence;
    type NewDstType = storage::AlertOccurrenceNew;

    fn convert(self) -> Self::DstType {
        storage::AlertOccurrence {
            id: self.id,
            rule_id: self.rule_id,
            severity: self.severity,
            occurrence_data: self.occurrence_data,
            created_at: self.created_at,
            last_modified_at: self.last_modified_at,
        }
    }

    fn construct_new(self) -> Self::NewDstType {
        storage::AlertOccurrenceNew {
            id: self.id,
            rule_id: self.rule_id,
            severity: self.severity,
            occurrence_data: self.occurrence_data,
            created_at: self.created_at,
            last_modified_at: self.last_modified_at,
        }
    }

    fn convert_back(item: Self::DstType) -> Self {
        Self {
            id: item.id,
            rule_id: item.rule_id,
            severity: item.severity,
            occurrence_data: item.occurrence_data,
            created_at: item.created_at,
            last_modified_at: item.last_modified_at,
        }
    }
}

impl AlertOccurrence {
    pub fn from_breach(rule: &StoredAlertRule, breach: &Breach, now: PrimitiveDateTime) -> Self {
        Self {
            id: common_utils::generate_time_ordered_id(OCCURRENCE_ID_PREFIX),
            rule_id: rule.id.clone(),
            severity: breach.severity,
            occurrence_data: AlertOccurrenceData::V1(AlertOccurrenceDataV1 {
                reason: breach.reason,
                current: breach.current,
                threshold: breach.threshold,
                description: breach.description.clone(),
            }),
            created_at: now,
            last_modified_at: now,
        }
    }

    pub fn construct_labels_with_defaults(
        &self,
        mut series_labels: BTreeMap<String, String>,
    ) -> Vec<AlertLabel> {
        let AlertOccurrenceData::V1(data) = &self.occurrence_data;
        series_labels.insert(SEVERITY_LABEL.to_owned(), self.severity.to_string());
        series_labels.insert(REASON_LABEL.to_owned(), data.reason.to_string());
        series_labels
            .into_iter()
            .map(|(key, value)| AlertLabel {
                occurrence_id: self.id.clone(),
                rule_id: self.rule_id.clone(),
                key,
                value,
                created_at: self.created_at,
            })
            .collect()
    }

    pub fn construct_notification(
        &self,
        rule: &StoredAlertRule,
        labels: &[AlertLabel],
        points: &[MetricPoint],
        explore_url: Option<Url>,
    ) -> AlertNotification {
        let AlertOccurrenceData::V1(data) = &self.occurrence_data;
        let limit = rule.config.thresholds.severities.get(&self.severity);
        let severity = self.severity.to_string().to_uppercase();
        let condition = limit.map_or_else(
            || "none".to_owned(),
            |limit| format!("value {} {}", limit.comparison_operator, limit.threshold),
        );
        let value = data
            .current
            .map_or_else(|| "no data".to_owned(), |value| value.to_string());
        let shown_points = if points.is_empty() {
            "none".to_owned()
        } else {
            points
                .iter()
                .map(|point| format!("{} | {}", point.timestamp, point.value))
                .collect::<Vec<_>>()
                .join("\n")
        };
        let (region, body) = match &rule.config.query {
            AlertQuery::GrafanaCloudwatch(query) => (
                &query.region,
                format!(
                    include_str!("assets/cloudwatch_alert.txt"),
                    severity = severity,
                    evaluated_at = self.created_at,
                    description = data.description,
                    metric_name = query.metric_name,
                    namespace = query.namespace,
                    statistic = query.statistic,
                    region = query.region,
                    labels = labels
                        .iter()
                        .map(|label| format!("{}: {}", label.key, escape_mrkdwn(&label.value)))
                        .collect::<Vec<_>>()
                        .join("\n"),
                    condition = condition,
                    reason = data.reason,
                    period = query.period,
                    value = value,
                    points = shown_points,
                    rule_id = rule.id,
                ),
            ),
            AlertQuery::GrafanaLoki(query) => {
                let (error_label, error) = ERROR_LABELS
                    .iter()
                    .find_map(|key| {
                        labels
                            .iter()
                            .find(|label| label.key == *key && !label.value.is_empty())
                    })
                    .map_or(
                        ("none", "The rule's query returns no error label"),
                        |label| (label.key.as_str(), label.value.as_str()),
                    );
                let error = escape_mrkdwn(&error.replace("```", "'''"));
                let error = match error.char_indices().nth(ERROR_MAX_CHARS) {
                    Some((end, _)) => format!(
                        "{}\n[Error cut at {ERROR_MAX_CHARS} characters]",
                        &error[..end]
                    ),
                    None => error,
                };
                (
                    &query.region,
                    format!(
                        include_str!("assets/loki_alert.txt"),
                        severity = severity,
                        evaluated_at = self.created_at,
                        description = data.description,
                        error_label = error_label,
                        error = error,
                        region = query.region,
                        labels = labels
                            .iter()
                            .filter(|label| label.key != error_label)
                            .map(|label| {
                                let value = label.value.replace('`', "'").replace('\n', " ");
                                format!("{}: `{}`", label.key, escape_mrkdwn(&value))
                            })
                            .collect::<Vec<_>>()
                            .join("\n"),
                        condition = condition,
                        reason = data.reason,
                        period = query.period,
                        value = value,
                        rule_id = rule.id,
                    ),
                )
            }
        };
        AlertNotification {
            severity: AlertSeverity::foreign_from(self.severity),
            headings: vec![
                format!("[{region}] {severity}"),
                match explore_url {
                    Some(url) => format!("<{url}|{}>", escape_mrkdwn(&rule.name)),
                    None => escape_mrkdwn(&rule.name),
                },
            ],
            body: Secret::new(body),
        }
    }
}

fn escape_mrkdwn(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

impl From<AlertOccurrence> for api::AlertOccurrenceResponse {
    fn from(occurrence: AlertOccurrence) -> Self {
        Self {
            id: occurrence.id,
            rule_id: occurrence.rule_id,
            severity: occurrence.severity,
            occurrence_data: occurrence.occurrence_data,
            created_at: occurrence.created_at,
            last_modified_at: occurrence.last_modified_at,
        }
    }
}
