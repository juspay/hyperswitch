use api_models::observability::notifier::AlertNotification;
use external_services::chat_service::{ChatClient, ChatError, ChatErrorReason, ChatTarget};
use hyperswitch_masking::Secret;

use super::{Notifier, Outcome, Refusal};
use crate::errors::notifier::{NotifierError, NotifierResult};

const PROVIDER_INTERNAL_ERROR: &str = "internal_error";

impl Notifier for Box<dyn ChatClient> {
    type Destination = ChatTarget;

    async fn notify(&self, to: &ChatTarget, alert: &AlertNotification) -> NotifierResult<Outcome> {
        match self.post_message(to, Secret::new(render(alert))).await {
            Ok(message_id) => Ok(Outcome::Delivered {
                reference: message_id.as_ts().map(str::to_owned),
            }),
            Err(report) => match classify(report.current_context()) {
                Verdict::Refused(refusal) => Ok(Outcome::Refused(refusal)),
                // `Delivered` from an `Err` is not a contradiction: the provider accepted the
                // message and named no id for it.
                Verdict::DeliveredWithoutId => Ok(Outcome::Delivered { reference: None }),
                // `change_context` rather than a fresh error, so everything the client attached
                // on the way up — the URL, the response snippet — reaches the log while the
                // caller sees only what `ErrorSwitch` renders.
                Verdict::Failed(error) => Err(report.change_context(error)),
            },
        }
    }
}

fn render(alert: &AlertNotification) -> String {
    let mut text = format!("*{}*", alert.title.trim());
    for (key, value) in &alert.fields {
        text.push_str(&format!("\n{key}: {value}"));
    }
    text
}

enum Verdict {
    Refused(Refusal),
    DeliveredWithoutId,
    Failed(NotifierError),
}

fn classify(error: &ChatError) -> Verdict {
    match error {
        ChatError::Rejected { reason } => match reason {
            // The provider blaming itself is not an answer about the message, so nothing is known.
            ChatErrorReason::Other(code) if code == PROVIDER_INTERNAL_ERROR => {
                Verdict::Failed(NotifierError::ProviderUnavailable)
            }
            ChatErrorReason::RateLimited {
                retry_after_seconds,
            } => Verdict::Refused(Refusal {
                code: reason.code(),
                retry_after_seconds: *retry_after_seconds,
            }),
            _ => Verdict::Refused(Refusal {
                code: reason.code(),
                retry_after_seconds: None,
            }),
        },
        ChatError::MissingMessageId | ChatError::MissingFileId => Verdict::DeliveredWithoutId,
        // The thread came off the request and named an id this provider cannot thread against.
        ChatError::IncompatibleReplyTarget => Verdict::Refused(Refusal {
            code: "incompatible_reply_target".to_owned(),
            retry_after_seconds: None,
        }),
        // No answer, or one outside the documented envelope. Delivery is genuinely unknown.
        ChatError::RequestFailed | ChatError::HttpStatus { .. } | ChatError::UnreadableResponse => {
            Verdict::Failed(NotifierError::ProviderUnavailable)
        }
        ChatError::InvalidConfiguration(_) => Verdict::Failed(NotifierError::InternalServerError),
    }
}

#[cfg(test)]
mod tests;
