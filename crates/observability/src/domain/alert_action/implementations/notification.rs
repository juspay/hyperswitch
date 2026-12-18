use std::collections::BTreeMap;

use api_models::observability::notifier::MessageId;
use common_types::observability::alert_action::{
    AlertActionMetadata, AlertActionMetadataV1, NotificationConfig, NotificationConfigV2,
    NotificationDestination, NotificationMetadata,
};
use error_stack::report;
use external_services::{
    chat_service::{self, ChatTarget, Placement},
    email::EmailRecipients,
};
use router_env::logger;

use super::config::AlertActionConfigExt;
use crate::{
    db::alert_action::AlertActionInterface,
    domain::{
        alert_action::ActionContext,
        notifier::{
            chat::chat_notification_of, email::email_notification_of, AlertNotifier, Notifier,
            Outcome,
        },
    },
    domain_models::{alert_action::AlertAction, alert_label::AlertLabel},
    errors::{
        alert_action::{AlertActionError, AlertActionResult},
        notifier::NotifierResult,
    },
    routes::AppState,
    utils::ForeignFrom,
};

const UNRECOGNISED_REFUSAL: &str = "unrecognised_refusal";
const REFUSAL_CODE_MAX_CHARS: usize = 64;
// The most addresses SES accepts on one email.
pub const MAX_EMAIL_RECIPIENTS: usize = 50;

impl AlertActionConfigExt for NotificationConfig {
    fn validate(&self, state: &AppState) -> AlertActionResult<()> {
        // Only email destinations have anything to check.
        let Self::V2(NotificationConfigV2 {
            destination: NotificationDestination::Email(email),
            ..
        }) = self
        else {
            return Ok(());
        };
        if email.to.is_empty() {
            return Err(report!(AlertActionError::NoEmailRecipients));
        }
        if email.to.len().saturating_add(email.cc.len()) > MAX_EMAIL_RECIPIENTS {
            return Err(report!(AlertActionError::TooManyEmailRecipients));
        }
        if state.email_client.is_none() {
            return Err(report!(AlertActionError::EmailNotConfigured));
        }
        Ok(())
    }

    fn applies_to(&self, labels: &[AlertLabel]) -> bool {
        let labels: BTreeMap<&str, &str> = labels
            .iter()
            .map(|label| (label.key(), label.value()))
            .collect();
        let match_rules = match self {
            Self::V1(notification) => &notification.match_rules,
            Self::V2(notification) => &notification.match_rules,
        };
        match_rules.iter().all(|rule| rule.matches(&labels))
    }

    async fn apply_to_occurrence(
        &self,
        action: &AlertAction,
        context: &ActionContext<'_>,
    ) -> AlertActionMetadata {
        // The first shape could only name a chat channel, and shows the default labels.
        let (destination, titles, body) = match self {
            Self::V1(notification) => (
                NotificationDestination::Chat(notification.destination.clone()),
                &[][..],
                &[][..],
            ),
            Self::V2(notification) => (
                notification.destination.clone(),
                notification.titles.as_slice(),
                notification.body.as_slice(),
            ),
        };
        let earlier_notification = match context.trail.grouped_with() {
            Some(previous_occurrence_id) => context
                .state
                .store
                .find_alert_action_data_by_occurrence_id_action_id(
                    previous_occurrence_id.to_owned(),
                    action.alert_action_id.clone(),
                )
                .await
                .unwrap_or_else(|failure| {
                    logger::error!(tag = "alert_notification_thread_not_found", alert_action_id = %action.alert_action_id, occurrence_id = %context.occurrence.id, ?failure);
                    None
                }),
            None => None,
        };
        let thread_root = earlier_notification
            .as_ref()
            .and_then(|earlier| earlier.metadata.notification_thread_root())
            .cloned();
        if context.trail.is_silenced() {
            return AlertActionMetadata::V1(AlertActionMetadataV1::Notification(
                NotificationMetadata::Silenced {
                    thread_id: thread_root,
                },
            ));
        }
        let (delivery, thread_root) = match &destination {
            NotificationDestination::Chat(chat) => {
                let to = ChatTarget {
                    channel: chat.channel.clone(),
                    placement: match &thread_root {
                        Some(thread_root) => Placement::InThread(
                            chat_service::MessageId::foreign_from(thread_root.clone()),
                        ),
                        None => Placement::New,
                    },
                };
                let alert = chat_notification_of(
                    context.state,
                    context.occurrence,
                    context.rule,
                    context.labels,
                    titles,
                    body,
                );
                let delivery = match AlertNotifier::for_chat_destination(context.state, chat) {
                    Ok(notifier) => notifier.notify(&to, &alert).await,
                    Err(not_usable) => Err(not_usable),
                };
                (delivery, thread_root)
            }
            // Emails are not threaded: a grouped repeat is a new email with the same subject.
            NotificationDestination::Email(email) => {
                let to = EmailRecipients {
                    to: email.to.clone(),
                    cc: email.cc.clone(),
                    bcc: Vec::new(),
                };
                let content = email_notification_of(
                    context.state,
                    context.occurrence,
                    context.rule,
                    context.labels,
                    titles,
                    body,
                );
                let delivery = match AlertNotifier::for_email(context.state) {
                    Ok(notifier) => notifier.notify(&to, &content).await,
                    Err(not_usable) => Err(not_usable),
                };
                (delivery, None)
            }
        };
        if let Err(failure) = &delivery {
            logger::error!(tag = "alert_notification_not_sent", alert_action_id = %action.alert_action_id, occurrence_id = %context.occurrence.id, ?failure);
        }
        AlertActionMetadata::V1(AlertActionMetadataV1::Notification(
            NotificationMetadata::from_delivery(&delivery, thread_root),
        ))
    }
}

pub trait NotificationMetadataExt {
    fn from_delivery(delivery: &NotifierResult<Outcome>, thread_root: Option<MessageId>) -> Self;
}

impl NotificationMetadataExt for NotificationMetadata {
    fn from_delivery(delivery: &NotifierResult<Outcome>, thread_root: Option<MessageId>) -> Self {
        match delivery {
            Ok(Outcome::Delivered { reference }) => Self::Success {
                message_id: reference.clone(),
                thread_id: thread_root,
            },
            Ok(Outcome::Refused(refusal)) => {
                // A provider can answer with a code this service has never seen, and only something
                // shaped like a code is stored.
                let is_shaped_like_a_code = refusal.code.chars().count() <= REFUSAL_CODE_MAX_CHARS
                    && refusal
                        .code
                        .chars()
                        .all(|character| character.is_ascii_alphanumeric() || character == '_');
                let code = if is_shaped_like_a_code {
                    refusal.code.clone()
                } else {
                    UNRECOGNISED_REFUSAL.to_owned()
                };
                Self::Failed {
                    error: code,
                    thread_id: thread_root,
                }
            }
            Err(failure) => Self::Failed {
                error: failure.current_context().code().to_owned(),
                thread_id: thread_root,
            },
        }
    }
}

pub trait AlertActionMetadataExt {
    fn notification_thread_root(&self) -> Option<&MessageId>;
}

impl AlertActionMetadataExt for AlertActionMetadata {
    // Every outcome stores the first message of its thread, sent or not, so the root is one lookup
    // away however long the thread is and whatever happened in between.
    fn notification_thread_root(&self) -> Option<&MessageId> {
        match self {
            Self::V1(metadata) => match metadata {
                AlertActionMetadataV1::Notification(NotificationMetadata::Success {
                    message_id,
                    thread_id,
                }) => thread_id.as_ref().or(message_id.as_ref()),
                AlertActionMetadataV1::Notification(
                    NotificationMetadata::Failed { thread_id, .. }
                    | NotificationMetadata::Silenced { thread_id },
                ) => thread_id.as_ref(),
                AlertActionMetadataV1::Silence(_) | AlertActionMetadataV1::Grouping(_) => None,
            },
        }
    }
}
