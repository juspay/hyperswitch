use api_models::observability::notifier::AlertNotification;
use common_types::observability::notify::chat::{ChatDestination, MessageId};
use external_services::chat_service::{
    self, ChatAttachment, ChatBlock, ChatClient, ChatContent, ChatError, ChatErrorReason,
    ChatTarget, ChatText,
};
use hyperswitch_masking::{PeekInterface, Secret};

use super::{AlertNotifier, Notifier, Outcome, Refusal};
use crate::{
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

    pub fn reply_link(
        &self,
        channel: &str,
        reply_id: &MessageId,
        thread_id: &MessageId,
    ) -> Option<String> {
        self.client.reply_link(
            channel,
            &chat_service::MessageId::foreign_from(reply_id.clone()),
            &chat_service::MessageId::foreign_from(thread_id.clone()),
        )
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

fn chat_content_of(alert: &AlertNotification, style: &ChatStyle) -> ChatContent {
    let severity = style.severity(alert.severity);
    let body: String = alert
        .body
        .peek()
        .chars()
        .take(SLACK_SECTION_MAX_CHARS)
        .collect();
    let heading = construct_heading(alert, severity);
    // The one-line duplicate notice must not expand its thread link into a copy of the alert.
    let link_previews = !body.is_empty();
    ChatContent {
        text: Secret::new(heading),
        attachments: (!body.is_empty()).then(|| {
            vec![ChatAttachment {
                color: severity.line.colour.clone(),
                blocks: vec![ChatBlock::Section {
                    text: ChatText::Mrkdwn { text: body },
                }],
            }]
        }),
        link_previews,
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
