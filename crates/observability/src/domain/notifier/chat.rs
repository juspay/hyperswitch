use api_models::observability::notifier::{AlertNotification, AlertSeverity};
use common_types::observability::{
    alert_occurrence::AlertOccurrenceData, notify::chat::ChatDestination,
};
use external_services::chat_service::{
    ChatAttachment, ChatBlock, ChatClient, ChatContent, ChatError, ChatErrorReason, ChatTarget,
    ChatText,
};
use hyperswitch_masking::{PeekInterface, Secret};

use super::{body_labels, condition_of, heading_of, AlertNotifier, Notifier, Outcome, Refusal};
use crate::{
    domain_models::{
        alert_label::AlertLabel, alert_occurrence::AlertOccurrence, alert_rules::StoredAlertRule,
    },
    errors::notifier::{NotifierError, NotifierResult},
    routes::AppState,
    services::metrics::MetricsSources,
    settings::{ChatStyle, SeverityStyle},
    utils::{
        notifier::{chat_client_for, chat_provider},
        ForeignFrom,
    },
};

const PROVIDER_INTERNAL_ERROR: &str = "internal_error";
const HEADING_SEPARATOR: &str = " · ";
// The most text Slack accepts in one section block.
const SLACK_SECTION_MAX_CHARS: usize = 3000;
// A longer label value goes in a code block instead of inline code.
const INLINE_VALUE_MAX_CHARS: usize = 100;
// Longer values are cut: the Grafana link opens the whole log line.
const BLOCK_VALUE_MAX_CHARS: usize = 1500;
const TRUNCATION_MARKER: &str = "\n…(truncated)";

impl<'a> AlertNotifier<'a, Box<dyn ChatClient>, ChatStyle> {
    pub fn for_chat_destination(
        state: &'a AppState,
        destination: &ChatDestination,
    ) -> NotifierResult<Self> {
        let provider = chat_provider(state, destination)?;
        Ok(Self {
            client: chat_client_for(provider, state)?,
            style: provider.style(),
        })
    }
}

impl Notifier for AlertNotifier<'_, Box<dyn ChatClient>, ChatStyle> {
    type Destination = ChatTarget;
    type Content = AlertNotification;

    async fn notify(&self, to: &ChatTarget, alert: &AlertNotification) -> NotifierResult<Outcome> {
        let content = chat_content_of(alert, self.style);
        let delivery = self.client.post_message(to, content).await;

        match delivery {
            Ok(message_id) => Ok(Outcome::Delivered {
                reference: Option::foreign_from(message_id),
            }),
            Err(report) => outcome_of_failure(report.current_context())
                .map_err(|error| report.change_context(error)),
        }
    }
}

/// Formats an alert as Slack-compatible text: the heading from `titles` and the body from the
/// alert's facts and then the `body` labels, both lists being label keys.
pub fn chat_notification_of(
    state: &AppState,
    occurrence: &AlertOccurrence,
    rule: &StoredAlertRule,
    labels: &[AlertLabel],
    titles: &[String],
    body: &[String],
) -> AlertNotification {
    let rule_name = match MetricsSources::from_settings(state)
        .explore_url(&rule.config.query, occurrence.created_at)
    {
        Some(url) => format!("<{url}|{}>", rule.name),
        None => rule.name.clone(),
    };
    let AlertOccurrenceData::V1(data) = &occurrence.occurrence_data;
    let facts = format!(
        "Evaluated: `{evaluated_at} UTC`\n\nDescription:\n{description}\n\nCondition: `{condition}`\nLatest value: `{value}`\nDefinition: `{rule_id}`",
        evaluated_at = occurrence.created_at,
        description = data.description,
        condition = condition_of(occurrence, rule),
        value = data
            .current
            .map_or_else(|| "no data".to_owned(), |value| value.to_string()),
        rule_id = rule.id,
    );
    AlertNotification {
        severity: AlertSeverity::foreign_from(occurrence.severity),
        headings: heading_of(labels, titles, rule_name),
        body: Secret::new(construct_body(&facts, &body_labels(labels, titles, body))),
    }
}

// Shows as many labels as fit, so the body is never cut through a code block. Only a body that
// does not fit with no labels at all is cut as plain text.
fn construct_body(facts: &str, labels: &[(&str, &str)]) -> String {
    let label_lines: Vec<String> = labels
        .iter()
        .map(|(key, value)| construct_label_line(key, value))
        .collect();
    let body_with = |shown: usize| {
        let hidden = label_lines.len().saturating_sub(shown);
        let mut lines: Vec<String> = label_lines.iter().take(shown).cloned().collect();
        if hidden > 0 {
            lines.push(format!("… and {hidden} more labels"));
        }
        if lines.is_empty() {
            facts.to_owned()
        } else {
            format!("{facts}\n\nLabels:\n{}", lines.join("\n"))
        }
    };
    (0..=label_lines.len())
        .rev()
        .map(body_with)
        .find(|body| body.chars().count() <= SLACK_SECTION_MAX_CHARS)
        .unwrap_or_else(|| truncate(&body_with(0), SLACK_SECTION_MAX_CHARS))
}

fn construct_label_line(key: &str, value: &str) -> String {
    if value.contains('\n') || value.chars().count() > INLINE_VALUE_MAX_CHARS {
        format!(
            "{key}:\n```\n{}\n```",
            truncate(value, BLOCK_VALUE_MAX_CHARS)
        )
    } else {
        format!("{key}: `{value}`")
    }
}

fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let keep = max_chars.saturating_sub(TRUNCATION_MARKER.chars().count());
    let mut truncated: String = text.chars().take(keep).collect();
    truncated.push_str(TRUNCATION_MARKER);
    truncated
}

fn chat_content_of(alert: &AlertNotification, style: &ChatStyle) -> ChatContent {
    let severity = style.severity(alert.severity);
    let body: String = alert
        .body
        .peek()
        .chars()
        .take(SLACK_SECTION_MAX_CHARS)
        .collect();
    let heading = construct_heading(alert, severity);
    ChatContent {
        text: Secret::new(heading),
        attachments: Some(vec![ChatAttachment {
            color: severity.line.colour.clone(),
            blocks: vec![ChatBlock::Section {
                text: ChatText::Mrkdwn { text: body },
            }],
        }]),
    }
}

fn construct_heading(alert: &AlertNotification, severity: &SeverityStyle) -> String {
    let headings: Vec<&str> = alert
        .headings
        .iter()
        .map(|heading| heading.trim())
        .collect();
    format!("*{} {}*", severity.marker, headings.join(HEADING_SEPARATOR))
}

fn outcome_of_failure(error: &ChatError) -> Result<Outcome, NotifierError> {
    match error {
        ChatError::Rejected {
            reason: ChatErrorReason::Other(code),
        } if code == PROVIDER_INTERNAL_ERROR => Err(NotifierError::ProviderUnavailable),
        ChatError::Rejected { reason } => Ok(Outcome::Refused(Refusal {
            code: reason.code(),
            retry_after_seconds: reason.retry_after_seconds(),
        })),
        // The message id came off the request and this provider cannot thread or replace by it.
        ChatError::IncompatibleReplyTarget => Ok(Outcome::Refused(Refusal {
            code: "incompatible_reply_target".to_owned(),
            retry_after_seconds: None,
        })),
        ChatError::MissingMessageId | ChatError::MissingFileId => {
            Ok(Outcome::Delivered { reference: None })
        }
        ChatError::RequestFailed | ChatError::HttpStatus { .. } | ChatError::UnreadableResponse => {
            Err(NotifierError::ProviderUnavailable)
        }
        ChatError::InvalidConfiguration(_) => Err(NotifierError::InternalServerError),
    }
}
