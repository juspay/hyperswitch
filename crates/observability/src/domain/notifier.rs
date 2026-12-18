pub mod chat;
pub mod email;

use api_models::observability::notifier::{MessageId, NotifyResponse, NotifyStatus};
use common_types::observability::alert_occurrence::AlertOccurrenceData;

use crate::{
    domain_models::{
        alert_label::AlertLabel,
        alert_occurrence::{AlertOccurrence, REASON_LABEL, SEVERITY_LABEL},
        alert_rules::StoredAlertRule,
    },
    errors::notifier::NotifierResult,
};

/// The heading of an alert: the severity, the rule name and the reason when the notification
/// names no labels, otherwise the rule name and then the named labels. `rule_name` comes as the
/// destination shows it.
pub fn heading_of(labels: &[AlertLabel], titles: &[String], rule_name: String) -> Vec<String> {
    let value_of = |key: &str| {
        label_value(labels, key).map(|value| {
            if key == SEVERITY_LABEL {
                value.to_uppercase()
            } else {
                value.to_owned()
            }
        })
    };
    if titles.is_empty() {
        [
            value_of(SEVERITY_LABEL),
            Some(rule_name),
            value_of(REASON_LABEL),
        ]
        .into_iter()
        .flatten()
        .collect()
    } else {
        std::iter::once(rule_name)
            .chain(titles.iter().filter_map(|key| value_of(key)))
            .collect()
    }
}

/// The labels shown in an alert's body, as key and value: the named ones in order, or, when the
/// notification names none, every label the heading does not already show.
pub fn body_labels<'a>(
    labels: &'a [AlertLabel],
    titles: &[String],
    body: &'a [String],
) -> Vec<(&'a str, &'a str)> {
    if body.is_empty() {
        let in_heading = |key: &str| {
            if titles.is_empty() {
                key == SEVERITY_LABEL || key == REASON_LABEL
            } else {
                titles.iter().any(|title| title == key)
            }
        };
        labels
            .iter()
            .filter(|label| !in_heading(label.key()))
            .map(|label| (label.key(), label.value()))
            .collect()
    } else {
        body.iter()
            .filter_map(|key| label_value(labels, key).map(|value| (key.as_str(), value)))
            .collect()
    }
}

/// The limit the occurrence crossed, such as `value > 5`.
pub fn condition_of(occurrence: &AlertOccurrence, rule: &StoredAlertRule) -> String {
    let AlertOccurrenceData::V1(data) = &occurrence.occurrence_data;
    let operator = rule
        .config
        .thresholds
        .severities
        .get(&occurrence.severity)
        .map(|limit| limit.comparison_operator);
    match (operator, data.threshold) {
        (Some(operator), Some(threshold)) => format!("value {operator} {threshold}"),
        _ => "none".to_owned(),
    }
}

// A key the occurrence has no label for is left out.
fn label_value<'a>(labels: &'a [AlertLabel], key: &str) -> Option<&'a str> {
    labels
        .iter()
        .find(|label| label.key() == key)
        .map(|label| label.value())
}

// Only used inside this crate, where the futures need not be `Send`.
#[allow(async_fn_in_trait)]
pub trait Notifier {
    type Destination;
    /// What this notifier sends, built for its destination.
    type Content;

    async fn notify(
        &self,
        to: &Self::Destination,
        content: &Self::Content,
    ) -> NotifierResult<Outcome>;
}

pub struct AlertNotifier<'a, C, S> {
    pub client: C,
    pub style: &'a S,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Delivered { reference: Option<MessageId> },
    Refused(Refusal),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub code: String,
    pub retry_after_seconds: Option<u64>,
}

impl From<Outcome> for NotifyResponse {
    fn from(outcome: Outcome) -> Self {
        match outcome {
            Outcome::Delivered { reference } => Self {
                status: NotifyStatus::Delivered,
                reference,
                error_code: None,
                retry_after_seconds: None,
            },
            Outcome::Refused(Refusal {
                code,
                retry_after_seconds,
            }) => Self {
                status: NotifyStatus::Refused,
                reference: None,
                error_code: Some(code),
                retry_after_seconds,
            },
        }
    }
}
