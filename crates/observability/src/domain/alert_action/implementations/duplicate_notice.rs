use std::collections::BTreeMap;

use common_types::observability::alert_action::{
    AlertActionMetadata, AlertActionMetadataV1, DuplicateNoticeConfig, DuplicateNoticeMetadata,
    NotificationMetadata,
};
use external_services::chat_service::{ChatTarget, Placement};
use router_env::logger;

use super::{
    config::AlertActionConfigExt, match_rule::MatchRuleExt, notification::NotificationMetadataExt,
};
use crate::{
    domain::{
        alert_action::ActionContext,
        notifier::{AlertNotifier, Notifier},
    },
    domain_models::{alert_action::AlertAction, alert_label::AlertLabel},
};

impl AlertActionConfigExt for DuplicateNoticeConfig {
    fn applies_to(&self, labels: &[AlertLabel]) -> bool {
        let labels: BTreeMap<&str, &str> = labels
            .iter()
            .map(|label| (label.key(), label.value()))
            .collect();
        match self {
            Self::V1(notice) => notice.match_rules.iter().all(|rule| rule.matches(&labels)),
        }
    }

    async fn apply_to_occurrence(
        &self,
        action: &AlertAction,
        context: &ActionContext<'_>,
    ) -> AlertActionMetadata {
        match self {
            Self::V1(notice) => {
                let outcome = match context.trail.replied_notification() {
                    Some((reply_id, thread_id)) => {
                        let to = ChatTarget {
                            channel: notice.destination.channel.clone(),
                            placement: Placement::New,
                        };
                        let delivery = match AlertNotifier::for_chat_destination(
                            context.state,
                            &notice.destination,
                        ) {
                            Ok(notifier) => {
                                let reply_link =
                                    notifier.reply_link(&to.channel, reply_id, thread_id);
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
                        DuplicateNoticeMetadata::Posted {
                            notice: NotificationMetadata::from_delivery(&delivery, None),
                        }
                    }
                    None => DuplicateNoticeMetadata::Skipped,
                };
                AlertActionMetadata::V1(AlertActionMetadataV1::DuplicateNotice(outcome))
            }
        }
    }
}
