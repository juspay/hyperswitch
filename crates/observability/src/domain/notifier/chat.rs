use api_models::observability::notifier::{AlertNotification, AlertSeverity};
use common_types::observability::notify::chat::ChatDestination;
use external_services::chat_service::{
    ChatAttachment, ChatBlock, ChatClient, ChatContent, ChatError, ChatErrorReason, ChatTarget,
    ChatText,
};
use hyperswitch_masking::{PeekInterface, Secret};

use super::{AlertNotifier, Notifier, Outcome, Refusal};
use crate::{
    domain_models::alert_occurrence::{AlertMessage, AlertSource},
    errors::notifier::{NotifierError, NotifierResult},
    routes::AppState,
    settings::{ChatStyle, SeverityStyle},
    utils::{
        notifier::{chat_client_for, chat_provider},
        ForeignFrom,
    },
};

const PROVIDER_INTERNAL_ERROR: &str = "internal_error";
const HEADING_SEPARATOR: &str = " · ";
const SLACK_SECTION_MAX_CHARS: usize = 3000;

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

pub fn chat_notification_of(alert: &AlertMessage) -> AlertNotification {
    let severity = alert.severity.to_string().to_uppercase();
    let value = alert
        .value
        .map_or_else(|| "no data".to_owned(), |value| value.to_string());
    let body = match &alert.source {
        AlertSource::Cloudwatch {
            metric_name,
            namespace,
            statistic,
            points,
        } => {
            let points = if points.is_empty() {
                "none".to_owned()
            } else {
                points
                    .iter()
                    .map(|point| format!("{} | {}", point.timestamp, point.value))
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            format!(
                include_str!("assets/cloudwatch_alert.txt"),
                severity = severity,
                evaluated_at = alert.evaluated_at,
                description = alert.description,
                metric_name = metric_name,
                namespace = namespace,
                statistic = statistic,
                region = alert.region,
                labels = alert
                    .labels
                    .iter()
                    .map(|label| format!("{}: {}", label.key, label.value))
                    .collect::<Vec<_>>()
                    .join("\n"),
                condition = alert.condition,
                reason = alert.reason,
                period = alert.period,
                value = value,
                points = points,
                rule_id = alert.rule_id,
            )
        }
        AlertSource::Loki { error } => {
            let (error_label, error) = error.as_ref().map_or(
                ("none", "The rule's query returns no error label"),
                |label| (label.key.as_str(), label.value.as_str()),
            );
            format!(
                include_str!("assets/loki_alert.txt"),
                severity = severity,
                evaluated_at = alert.evaluated_at,
                description = alert.description,
                error_label = error_label,
                error = error,
                region = alert.region,
                labels = alert
                    .labels
                    .iter()
                    .filter(|label| label.key != error_label)
                    .map(|label| format!("{}: `{}`", label.key, label.value))
                    .collect::<Vec<_>>()
                    .join("\n"),
                condition = alert.condition,
                reason = alert.reason,
                period = alert.period,
                value = value,
                rule_id = alert.rule_id,
            )
        }
    };
    AlertNotification {
        severity: AlertSeverity::foreign_from(alert.severity),
        headings: vec![
            format!("[{}] {severity}", alert.region),
            match &alert.explore_url {
                Some(url) => format!("<{url}|{}>", alert.rule_name),
                None => alert.rule_name.clone(),
            },
        ],
        body: Secret::new(body),
    }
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
