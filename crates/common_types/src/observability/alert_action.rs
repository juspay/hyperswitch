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
    /// Clears the grouping of matching occurrences for the actions after it.
    Ungroup(UngroupConfig),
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
    /// What the message says.
    #[serde(default)]
    pub notification_data: NotificationData,
}

/// What a notification says, by type.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "notification_data_type", rename_all = "snake_case")]
pub enum NotificationData {
    /// The occurrence, with its measurements and all its labels.
    #[default]
    AlertOccurrence,
    /// A heading chosen in the action.
    Custom(CustomNotification),
}

/// A custom notification, tagged with the version of its shape.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "custom_notification_version", rename_all = "snake_case")]
pub enum CustomNotification {
    /// The first shape.
    V1(CustomNotificationV1),
}

/// The first shape of a custom notification.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CustomNotificationV1 {
    /// Parts of the heading, in order.
    pub headings: Vec<NotificationHeading>,
}

/// One part of a custom notification's heading.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "heading_type", rename_all = "snake_case")]
pub enum NotificationHeading {
    /// Fixed text.
    String {
        /// The text shown.
        value: String,
    },
    /// Text taken from the occurrence, left out when the occurrence does not have it.
    Label(NotificationLabel),
}

/// What a label part of a heading shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "label_type", rename_all = "snake_case")]
pub enum NotificationLabel {
    /// The value of one of the occurrence's labels.
    String {
        /// Label key.
        key: String,
    },
    /// A link to the reply an earlier notification action made in a thread.
    PreviousLink,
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

/// Configuration of an ungroup action, tagged with the version of its shape.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "ungroup_config_version", rename_all = "snake_case")]
pub enum UngroupConfig {
    /// The first shape.
    V1(UngroupConfigV1),
}

/// The first shape of an ungroup action's configuration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UngroupConfigV1 {
    /// Labels an occurrence must match to be ungrouped.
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
    /// What an ungroup action recorded.
    Ungroup(GroupingMetadata),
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

#[cfg(feature = "diesel")]
common_utils::impl_to_sql_from_sql_json!(AlertActionConfiguration);

#[cfg(feature = "diesel")]
common_utils::impl_to_sql_from_sql_json!(AlertActionMetadata);
