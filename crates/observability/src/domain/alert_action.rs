pub mod implementations;

use common_types::observability::{
    alert_action::{
        AlertActionMetadata, AlertActionMetadataV1, GroupingMetadata, NotificationMetadata,
    },
    notify::chat::MessageId,
};
use error_stack::ResultExt;
use futures::{stream, StreamExt};
use router_env::logger;
use time::PrimitiveDateTime;

use crate::{
    db::alert_action::AlertActionInterface,
    domain_models::{
        alert_action::{AlertAction, AlertActionData},
        alert_label::AlertLabel,
        alert_occurrence::AlertOccurrence,
        alert_rules::StoredAlertRule,
        behaviour::Conversion,
    },
    errors::alert_action::{AlertActionError, AlertActionResult},
    routes::AppState,
};

// The occurrence goes through the rule's actions in priority order, and each action sees the
// outcomes of the ones before it.
pub async fn apply_alert_actions_to_occurrence(
    state: &AppState,
    rule: &StoredAlertRule,
    occurrence: &AlertOccurrence,
    labels: Vec<AlertLabel>,
    now: PrimitiveDateTime,
) -> AlertActionResult<()> {
    let labels: &[AlertLabel] = &labels;
    let active_actions = state
        .store
        .list_active_alert_actions_by_rule_id(rule.id.clone())
        .await
        .change_context(AlertActionError::InternalServerError)
        .attach_printable("Failed to list the rule's active alert actions")?;
    let mut applicable_actions: Vec<AlertAction> = active_actions
        .into_iter()
        .map(AlertAction::convert_back)
        .filter(|action| action.applies_to(labels))
        .collect();
    applicable_actions.sort_by_key(|action| action.priority);
    stream::iter(&applicable_actions)
        .fold(ActionTrail::default(), |trail, action| async move {
            let context = ActionContext {
                state,
                rule,
                occurrence,
                labels,
                trail: &trail,
                now,
            };
            let outcome = action.apply_to_occurrence(&context).await;
            let action_data = AlertActionData::new(
                occurrence.id.clone(),
                action.alert_action_id.clone(),
                action.version,
                outcome.clone(),
            );
            let outcome_recorded = state
                .store
                .insert_alert_action_data(action_data.construct_new())
                .await;
            if let Err(failure) = outcome_recorded {
                logger::error!(tag = "alert_action_outcome_not_recorded", alert_action_id = %action.alert_action_id, occurrence_id = %occurrence.id, ?failure);
            }
            trail.record(outcome)
        })
        .await;
    Ok(())
}

pub struct ActionContext<'a> {
    pub state: &'a AppState,
    pub rule: &'a StoredAlertRule,
    pub occurrence: &'a AlertOccurrence,
    pub labels: &'a [AlertLabel],
    pub trail: &'a ActionTrail,
    pub now: PrimitiveDateTime,
}

#[derive(Debug, Default)]
pub struct ActionTrail {
    outcomes: Vec<AlertActionMetadata>,
}

impl ActionTrail {
    pub fn record(mut self, outcome: AlertActionMetadata) -> Self {
        self.outcomes.push(outcome);
        self
    }

    pub fn is_silenced(&self) -> bool {
        self.outcomes.iter().any(|outcome| match outcome {
            AlertActionMetadata::V1(AlertActionMetadataV1::Silence(silence)) => {
                silence.was_silenced
            }
            AlertActionMetadata::V1(
                AlertActionMetadataV1::Grouping(_)
                | AlertActionMetadataV1::Notification(_)
                | AlertActionMetadataV1::DuplicateNotice(_),
            ) => false,
        })
    }

    pub fn grouped_with(&self) -> Option<&str> {
        let nearest_grouping = self
            .outcomes
            .iter()
            .rev()
            .find_map(|outcome| match outcome {
                AlertActionMetadata::V1(AlertActionMetadataV1::Grouping(grouping)) => {
                    Some(grouping)
                }
                AlertActionMetadata::V1(
                    AlertActionMetadataV1::Silence(_)
                    | AlertActionMetadataV1::Notification(_)
                    | AlertActionMetadataV1::DuplicateNotice(_),
                ) => None,
            })?;
        match nearest_grouping {
            GroupingMetadata::Success {
                previous_occurrence_id,
            } => previous_occurrence_id.as_deref(),
            GroupingMetadata::Failed { .. } => None,
        }
    }

    // The nearest notification that was posted as a reply, with the thread it was posted in.
    pub fn replied_notification(&self) -> Option<(&MessageId, &MessageId)> {
        let nearest_notification =
            self.outcomes
                .iter()
                .rev()
                .find_map(|outcome| match outcome {
                    AlertActionMetadata::V1(AlertActionMetadataV1::Notification(notification)) => {
                        Some(notification)
                    }
                    AlertActionMetadata::V1(
                        AlertActionMetadataV1::Silence(_)
                        | AlertActionMetadataV1::Grouping(_)
                        | AlertActionMetadataV1::DuplicateNotice(_),
                    ) => None,
                })?;
        match nearest_notification {
            NotificationMetadata::Success {
                message_id: Some(message_id),
                thread_id: Some(thread_id),
            } => Some((message_id, thread_id)),
            NotificationMetadata::Success { .. }
            | NotificationMetadata::Failed { .. }
            | NotificationMetadata::Silenced { .. } => None,
        }
    }
}
