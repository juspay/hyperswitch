use std::collections::BTreeMap;

use api_models::observability::notifier::{
    AlertNotification, AlertSeverity, ChatPlacement, MessageId,
};
use common_enums::observability::{
    alert_action::{AlertActionDataStatus, AlertActionStatus},
    alert_rules::Severity,
};
use common_types::observability::{
    alert_action::{
        AlertActionConfig, AlertActionMetadata, AlertActionMetadataV1, GroupingConfig,
        GroupingConfigV1, GroupingMetadata, NotificationConfig, NotificationConfigV1,
        NotificationMetadata, SilenceConfig, SilenceConfigV1, SilenceMetadata,
    },
    alert_occurrence::AlertOccurrenceData,
    alert_rules::AlertQuery,
};
use diesel_models::StorageResult;
use futures::future::{join, join_all};
use hyperswitch_masking::Secret;
use router_env::logger;
use time::PrimitiveDateTime;

use crate::{
    core::notifier,
    db::{alert_action::AlertActionInterface, alert_occurrence::AlertOccurrenceInterface},
    domain::notifier::Outcome,
    domain_models::{
        alert_action::{AlertAction, AlertActionData},
        alert_occurrence::AlertOccurrence,
        alert_rules::StoredAlertRule,
        behaviour::Conversion,
    },
    routes::AppState,
};

struct ActionFlow<'a> {
    occurrence: &'a AlertOccurrence,
    labels: &'a BTreeMap<String, String>,
    context: ActionContext,
}

#[derive(Clone, Default)]
struct ActionContext {
    silence: SilenceContext,
    grouping: GroupingContext,
}

#[derive(Clone, Default)]
struct SilenceContext {
    is_silenced: bool,
}

#[derive(Clone, Default)]
struct GroupingContext {
    previous_occurrence_id: Option<String>,
}

pub async fn list_active_actions(
    state: &AppState,
    rule_id: &str,
) -> StorageResult<Vec<AlertAction>> {
    let mut actions: Vec<AlertAction> = state
        .store
        .list_latest_alert_action_versions(Some(rule_id.to_owned()))
        .await?
        .into_iter()
        .map(AlertAction::convert_back)
        .filter(|action| match action.status {
            AlertActionStatus::Active => true,
            AlertActionStatus::Inactive | AlertActionStatus::Archived => false,
        })
        .collect();
    actions.sort_by_key(|action| action.priority);
    Ok(actions)
}

pub async fn apply_alert_actions(
    state: &AppState,
    rule: &StoredAlertRule,
    actions: &[AlertAction],
    occurrence: &AlertOccurrence,
    labels: &BTreeMap<String, String>,
    now: PrimitiveDateTime,
) {
    let mut flow = ActionFlow {
        occurrence,
        labels,
        context: ActionContext::default(),
    };
    let mut notifications = Vec::new();
    let mut records = Vec::new();
    for action in actions {
        match &action.config {
            AlertActionConfig::Silence(SilenceConfig::V1(config)) => {
                apply_silence(&mut flow, config, now);
                records.push((
                    action,
                    AlertActionMetadataV1::Silence(SilenceMetadata {
                        was_silenced: flow.context.silence.is_silenced,
                    }),
                ));
            }
            AlertActionConfig::Grouping(GroupingConfig::V1(config)) => {
                apply_grouping(state, &mut flow, config).await;
                records.push((
                    action,
                    AlertActionMetadataV1::Grouping(GroupingMetadata {
                        previous_occurrence_id: flow
                            .context
                            .grouping
                            .previous_occurrence_id
                            .clone(),
                    }),
                ));
            }
            AlertActionConfig::Notification(NotificationConfig::V1(config)) => {
                notifications.push((action, config, flow.context.clone()))
            }
        }
    }
    join(
        join_all(notifications.into_iter().map(|(action, config, context)| {
            apply_notification(state, &flow, rule, action, config, context)
        })),
        join_all(records.into_iter().map(|(action, metadata)| {
            record_action_data(state, flow.occurrence, action, metadata)
        })),
    )
    .await;
}

fn apply_silence(flow: &mut ActionFlow<'_>, config: &SilenceConfigV1, now: PrimitiveDateTime) {
    if config
        .match_rules
        .iter()
        .all(|match_rule| match_rule.matches(flow.labels))
        && config.starts_at <= now
        && now < config.ends_at
    {
        flow.context.silence.is_silenced = true;
    }
}

async fn apply_grouping(state: &AppState, flow: &mut ActionFlow<'_>, config: &GroupingConfigV1) {
    if !config
        .match_rules
        .iter()
        .all(|match_rule| match_rule.matches(flow.labels))
    {
        return;
    }
    let Some(group) = config
        .group_by
        .iter()
        .map(|key| {
            flow.labels
                .get(key)
                .map(|value| (key.clone(), value.clone()))
        })
        .collect::<Option<Vec<_>>>()
    else {
        return;
    };
    match state
        .store
        .find_previous_alert_occurrence_id_by_rule_id_labels(
            flow.occurrence.rule_id.clone(),
            flow.occurrence.id.clone(),
            group,
        )
        .await
    {
        Ok(previous) => flow.context.grouping.previous_occurrence_id = previous,
        Err(error) => {
            logger::error!(tag = "alert_action_failed", occurrence_id = %flow.occurrence.id, ?error, "Failed to find the previous occurrence in the group")
        }
    }
}

async fn apply_notification(
    state: &AppState,
    flow: &ActionFlow<'_>,
    rule: &StoredAlertRule,
    action: &AlertAction,
    config: &NotificationConfigV1,
    context: ActionContext,
) {
    if context.silence.is_silenced
        || !config
            .match_rules
            .iter()
            .all(|match_rule| match_rule.matches(flow.labels))
    {
        return;
    }
    let thread_id = match context.grouping.previous_occurrence_id {
        Some(previous) => state
            .store
            .find_alert_action_data_by_occurrence_id_action_id(
                previous,
                action.alert_action_id.clone(),
            )
            .await
            .unwrap_or_else(|error| {
                logger::error!(tag = "alert_action_failed", occurrence_id = %flow.occurrence.id, action_id = %action.id, ?error, "Failed to find the previous occurrence's thread");
                None
            })
            .map(AlertActionData::convert_back)
            .filter(|data| data.action_version == action.version)
            .and_then(|data| match data.metadata {
                AlertActionMetadata::V1(AlertActionMetadataV1::Notification(metadata)) => {
                    metadata.thread_id
                }
                AlertActionMetadata::V1(
                    AlertActionMetadataV1::Silence(_) | AlertActionMetadataV1::Grouping(_),
                ) => None,
            }),
        None => None,
    };
    let placement =
        thread_id
            .clone()
            .map_or(ChatPlacement::New, |thread| ChatPlacement::InThread {
                message_id: MessageId::new(thread),
            });
    let (status, message_id, error) = match notifier::deliver_to_chat(
        state,
        &config.destination,
        placement,
        &alert_notification(rule, flow),
    )
    .await
    {
        Ok(Outcome::Delivered { reference }) => (
            AlertActionDataStatus::Success,
            reference.map(String::from),
            None,
        ),
        Ok(Outcome::Refused(refusal)) => (
            AlertActionDataStatus::Failed,
            None,
            Some(format!(
                "chat destination refused notification: {}",
                refusal.code
            )),
        ),
        Err(error) => (
            AlertActionDataStatus::Failed,
            None,
            Some(error.current_context().to_string()),
        ),
    };
    record_action_data(
        state,
        flow.occurrence,
        action,
        AlertActionMetadataV1::Notification(NotificationMetadata {
            status,
            thread_id: thread_id.or_else(|| message_id.clone()),
            message_id,
            error,
        }),
    )
    .await;
}

async fn record_action_data(
    state: &AppState,
    occurrence: &AlertOccurrence,
    action: &AlertAction,
    metadata: AlertActionMetadataV1,
) {
    let data = AlertActionData::new(
        occurrence.id.clone(),
        action.alert_action_id.clone(),
        action.version,
        AlertActionMetadata::V1(metadata),
    );
    if let Err(error) = state
        .store
        .insert_alert_action_data(data.construct_new())
        .await
    {
        logger::error!(tag = "alert_action_failed", occurrence_id = %occurrence.id, action_id = %action.id, ?error, "Failed to record the alert action result");
    }
}

fn alert_notification(rule: &StoredAlertRule, flow: &ActionFlow<'_>) -> AlertNotification {
    let region = match &rule.config.query {
        AlertQuery::GrafanaCloudwatch(query) => query.region.clone(),
        AlertQuery::GrafanaLoki(query) => query.region.clone(),
    };
    let AlertOccurrenceData::V1(data) = &flow.occurrence.occurrence_data;
    let mut lines = vec![data.description.clone()];
    if let (Some(current), Some(threshold)) = (data.current, data.threshold) {
        lines.push(format!("Current: `{current}` · Threshold: `{threshold}`"));
    }
    lines.extend(
        flow.labels
            .iter()
            .map(|(key, value)| format!("{key}: `{value}`")),
    );
    AlertNotification {
        severity: match flow.occurrence.severity {
            Severity::Sev1 => AlertSeverity::Sev1,
            Severity::Sev2 => AlertSeverity::Sev2,
            Severity::Sev3 => AlertSeverity::Sev3,
        },
        headings: vec![rule.name.clone(), region],
        body: Secret::new(lines.join("\n")),
    }
}
