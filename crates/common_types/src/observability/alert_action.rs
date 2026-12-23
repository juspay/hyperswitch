use serde::{Deserialize, Serialize};

use super::{
    alert_match_rule::MatchRule,
    notify::chat::{ChatDestination, MessageId},
};

/// An alert action's configuration as stored, tagged with the version of its shape.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "diesel", derive(diesel::AsExpression, diesel::FromSqlRow))]
#[cfg_attr(feature = "diesel", diesel(sql_type = diesel::sql_types::Jsonb))]
#[serde(tag = "alert_action_version", rename_all = "snake_case")]
pub enum AlertActionConfiguration {
    /// The first shape.
    V1(AlertActionConfig),
}

/// What an alert action does to the occurrences of its rule.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "alert_action_type", rename_all = "snake_case")]
pub enum AlertActionConfig {
    /// Sends matching occurrences to a chat destination.
    Notification(NotificationConfig),
    /// Mutes matching occurrences within a time window.
    Silence(SilenceConfig),
    /// Threads matching occurrences that share the grouped label values.
    Grouping(GroupingConfig),
    /// Posts a notice in the channel when a matching occurrence was replied in an earlier thread.
    DuplicateNotice(DuplicateNoticeConfig),
}

/// Configuration of a notification action, tagged with the version of its shape.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "notification_config_version", rename_all = "snake_case")]
pub enum NotificationConfig {
    /// The first shape.
    V1(NotificationConfigV1),
}

/// The first shape of a notification action's configuration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NotificationConfigV1 {
    /// Chat channel the occurrences are sent to.
    pub destination: ChatDestination,
    /// Labels an occurrence must match to be sent.
    #[serde(default)]
    pub match_rules: Vec<MatchRule>,
}

/// Configuration of a silence action, tagged with the version of its shape.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "silence_config_version", rename_all = "snake_case")]
pub enum SilenceConfig {
    /// The first shape.
    V1(SilenceConfigV1),
}

/// The first shape of a silence action's configuration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SilenceConfigV1 {
    /// Labels an occurrence must match to be muted.
    pub match_rules: Vec<MatchRule>,
    /// Start of the window, inclusive.
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub starts_at: time::PrimitiveDateTime,
    /// End of the window, exclusive.
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub ends_at: time::PrimitiveDateTime,
    /// Why the occurrences are muted.
    pub description: String,
}

/// Configuration of a grouping action, tagged with the version of its shape.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "grouping_config_version", rename_all = "snake_case")]
pub enum GroupingConfig {
    /// The first shape.
    V1(GroupingConfigV1),
}

/// The first shape of a grouping action's configuration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GroupingConfigV1 {
    /// Labels an occurrence must match to be grouped.
    pub match_rules: Vec<MatchRule>,
    /// Label keys whose values form the group.
    pub group_by: Vec<String>,
}

/// Configuration of a duplicate notice action, tagged with the version of its shape.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "duplicate_notice_config_version", rename_all = "snake_case")]
pub enum DuplicateNoticeConfig {
    /// The first shape.
    V1(DuplicateNoticeConfigV1),
}

/// The first shape of a duplicate notice action's configuration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DuplicateNoticeConfigV1 {
    /// Chat channel the notice is posted in.
    pub destination: ChatDestination,
    /// Labels an occurrence must match to get a notice.
    #[serde(default)]
    pub match_rules: Vec<MatchRule>,
}

/// What an alert action recorded for one occurrence, tagged with the version of its shape.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "diesel", derive(diesel::AsExpression, diesel::FromSqlRow))]
#[cfg_attr(feature = "diesel", diesel(sql_type = diesel::sql_types::Jsonb))]
#[serde(tag = "alert_action_metadata_version", rename_all = "snake_case")]
pub enum AlertActionMetadata {
    /// The first shape.
    V1(AlertActionMetadataV1),
}

/// The first shape of what an alert action recorded for one occurrence, by action type.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "alert_action_type", rename_all = "snake_case")]
pub enum AlertActionMetadataV1 {
    /// What a notification action recorded.
    Notification(NotificationMetadata),
    /// What a silence action recorded.
    Silence(SilenceMetadata),
    /// What a grouping action recorded.
    Grouping(GroupingMetadata),
    /// What a duplicate notice action recorded.
    DuplicateNotice(DuplicateNoticeMetadata),
}

/// What a silence action recorded for one occurrence.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SilenceMetadata {
    /// Whether the silence muted the occurrence.
    pub was_silenced: bool,
}

/// What a grouping action recorded for one occurrence.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum GroupingMetadata {
    /// The occurrence's group was looked up.
    Success {
        /// Earlier occurrence of the same group, if any.
        previous_occurrence_id: Option<String>,
    },
    /// The occurrence's group could not be looked up.
    Failed {
        /// Why the lookup failed.
        error: String,
    },
}

/// What a notification action recorded for one occurrence.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum NotificationMetadata {
    /// The notification was sent.
    Success {
        /// Chat message posted for the occurrence.
        message_id: Option<MessageId>,
        /// First message of the chat thread the occurrence was posted in, when it was a reply.
        thread_id: Option<MessageId>,
    },
    /// The notification could not be sent.
    Failed {
        /// Short code saying why sending failed.
        error: String,
        /// First message of the chat thread the occurrence would have been posted in.
        thread_id: Option<MessageId>,
    },
    /// A silence held the notification back.
    Silenced {
        /// First message of the chat thread the occurrence would have been posted in.
        thread_id: Option<MessageId>,
    },
}

/// What a duplicate notice action recorded for one occurrence.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum DuplicateNoticeMetadata {
    /// The occurrence was replied in an earlier thread, and the notice was posted.
    Success {
        /// Chat message posted as the notice.
        message_id: Option<MessageId>,
    },
    /// The occurrence was replied in an earlier thread, and the notice could not be posted.
    Failed {
        /// Short code saying why posting failed.
        error: String,
    },
    /// The notification before it did not post as a reply in a thread (it started a thread,
    /// failed, was silenced or did not run), so the occurrence is not a duplicate.
    NotDuplicate,
}

#[cfg(feature = "diesel")]
common_utils::impl_to_sql_from_sql_json!(AlertActionConfiguration);

#[cfg(feature = "diesel")]
common_utils::impl_to_sql_from_sql_json!(AlertActionMetadata);
