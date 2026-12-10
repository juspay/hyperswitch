use serde::{Deserialize, Serialize};

use super::{alert_match_rules::Matcher, notify::chat::ChatDestination};

/// An alert action's configuration as stored, tagged with the version of its shape.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "diesel", derive(diesel::AsExpression, diesel::FromSqlRow))]
#[cfg_attr(feature = "diesel", diesel(sql_type = diesel::sql_types::Jsonb))]
#[serde(tag = "version", rename_all = "snake_case")]
pub enum AlertActionConfiguration {
    /// The first shape.
    V1(AlertActionConfig),
}

/// What an alert action does to the occurrences of its rule.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AlertActionConfig {
    /// Sends matching occurrences to a chat destination.
    Notification(NotificationConfig),
    /// Mutes matching occurrences within a time window.
    Silence(SilenceConfig),
    /// Threads matching occurrences that share the grouped label values.
    Grouping(GroupingConfig),
}

/// Configuration of a notification action.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotificationConfig {
    /// Chat channel the occurrences are sent to.
    pub destination: ChatDestination,
    /// Labels an occurrence must match to be sent.
    #[serde(default)]
    pub match_rules: Vec<Matcher>,
}

/// Configuration of a silence action.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SilenceConfig {
    /// Labels an occurrence must match to be muted.
    pub match_rules: Vec<Matcher>,
    /// Start of the window, inclusive.
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub starts_at: time::PrimitiveDateTime,
    /// End of the window, exclusive.
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub ends_at: time::PrimitiveDateTime,
    /// Why the occurrences are muted.
    pub description: String,
}

/// Configuration of a grouping action.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupingConfig {
    /// Labels an occurrence must match to be grouped.
    pub match_rules: Vec<Matcher>,
    /// Label keys whose values form the group.
    pub group_by: Vec<String>,
}

#[cfg(feature = "diesel")]
common_utils::impl_to_sql_from_sql_json!(AlertActionConfiguration);
