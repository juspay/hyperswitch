use std::collections::BTreeMap;

use api_models::observability::notifier::MessageId;
use common_types::observability::alert_action::{
    AlertActionMetadata, AlertActionMetadataV1, NotificationConfig, NotificationConfigV1,
    NotificationDelivery, NotificationMetadata,
};
use external_services::chat_service::{self, ChatTarget, Placement};
use router_env::logger;

use super::{config::AlertActionConfigExt, match_rule::MatchRuleExt};
use crate::{
    db::alert_action::AlertActionInterface,
    domain::{
        alert_action::ActionContext,
        notifier::{AlertNotifier, Notifier, Outcome},
    },
    domain_models::{alert_action::AlertAction, alert_label::AlertLabel},
    errors::notifier::NotifierResult,
    utils::ForeignFrom,
};

const UNRECOGNISED_REFUSAL: &str = "unrecognised_refusal";
const REFUSAL_CODE_MAX_CHARS: usize = 64;

impl AlertActionConfigExt for NotificationConfig {
    fn applies_to(&self, labels: &[AlertLabel]) -> bool {
        let labels: BTreeMap<&str, &str> = labels
            .iter()
            .map(|label| (label.key(), label.value()))
            .collect();
        match self {
            Self::V1(notification) => notification
                .match_rules
                .iter()
                .all(|rule| rule.matches(&labels)),
        }
    }

    async fn apply_to_occurrence(
        &self,
        action: &AlertAction,
        context: &ActionContext<'_>,
    ) -> AlertActionMetadata {
        match self {
            Self::V1(notification) => match notification.delivery {
                NotificationDelivery::DuplicateNotice => {
                    AlertActionMetadata::V1(AlertActionMetadataV1::Notification(
                        send_duplicate_notice(notification, action, context).await,
                    ))
                }
                NotificationDelivery::Alert => {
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
                    let to = ChatTarget {
                        channel: notification.destination.channel.clone(),
                        placement: match &thread_root {
                            Some(thread_root) => Placement::InThread(
                                chat_service::MessageId::foreign_from(thread_root.clone()),
                            ),
                            None => Placement::New,
                        },
                    };
                    let alert = context
                        .occurrence
                        .construct_notification(&context.rule.name, context.labels);
                    let delivery = match AlertNotifier::for_chat_destination(
                        context.state,
                        &notification.destination,
                    ) {
                        Ok(notifier) => notifier.notify(&to, &alert).await,
                        Err(not_usable) => Err(not_usable),
                    };
                    if let Err(failure) = &delivery {
                        logger::error!(tag = "alert_notification_not_sent", alert_action_id = %action.alert_action_id, occurrence_id = %context.occurrence.id, ?failure);
                    }
                    AlertActionMetadata::V1(AlertActionMetadataV1::Notification(
                        NotificationMetadata::from_delivery(&delivery, thread_root),
                    ))
                }
            },
        }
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
                AlertActionMetadataV1::Notification(
                    NotificationMetadata::DuplicateNoticeSent { .. }
                    | NotificationMetadata::NotDuplicate,
                )
                | AlertActionMetadataV1::Silence(_)
                | AlertActionMetadataV1::Grouping(_) => None,
            },
        }
    }
}

async fn send_duplicate_notice(
    notification: &NotificationConfigV1,
    action: &AlertAction,
    context: &ActionContext<'_>,
) -> NotificationMetadata {
    if context.trail.is_silenced() {
        return NotificationMetadata::Silenced { thread_id: None };
    }
    match context.trail.thread_reply() {
        Some(thread_reply) => {
            let to = ChatTarget {
                channel: notification.destination.channel.clone(),
                placement: Placement::New,
            };
            let delivery =
                match AlertNotifier::for_chat_destination(context.state, &notification.destination)
                {
                    Ok(notifier) => {
                        let reply_link = notifier.client.reply_link(
                            &to.channel,
                            &chat_service::MessageId::foreign_from(thread_reply.reply_id.clone()),
                            &chat_service::MessageId::foreign_from(thread_reply.thread_id.clone()),
                        );
                        let alert = context
                            .occurrence
                            .construct_duplicate_notice(context.labels, reply_link);
                        notifier.notify(&to, &alert).await
                    }
                    Err(not_usable) => Err(not_usable),
                };
            if let Err(failure) = &delivery {
                logger::error!(tag = "alert_duplicate_notice_not_sent", alert_action_id = %action.alert_action_id, occurrence_id = %context.occurrence.id, ?failure);
            }
            match &delivery {
                Ok(Outcome::Delivered { reference }) => NotificationMetadata::DuplicateNoticeSent {
                    message_id: reference.clone(),
                },
                Ok(Outcome::Refused(_)) | Err(_) => {
                    NotificationMetadata::from_delivery(&delivery, None)
                }
            }
        }
        None => NotificationMetadata::NotDuplicate,
    }
}
