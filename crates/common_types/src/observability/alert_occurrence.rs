use common_enums::observability::alert_rules::OccurrenceReason;
use serde::{Deserialize, Serialize};
use time::PrimitiveDateTime;

/// What an alert occurrence recorded, tagged with the version of its shape.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "diesel", derive(diesel::AsExpression, diesel::FromSqlRow))]
#[cfg_attr(feature = "diesel", diesel(sql_type = diesel::sql_types::Jsonb))]
#[serde(tag = "version", rename_all = "snake_case")]
pub enum AlertOccurrenceData {
    /// The first shape.
    V1(AlertOccurrenceDataV1),
}

/// The first shape of what an alert occurrence recorded.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlertOccurrenceDataV1 {
    /// Why the occurrence was raised.
    pub reason: OccurrenceReason,
    /// Value that was judged, absent when there was no data.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<f64>,
    /// Limit the value crossed, absent when there was no data.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold: Option<f64>,
    /// What the occurrence means.
    pub description: String,
}

/// Position of an alert occurrence in a list, newest first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlertOccurrenceCursor {
    /// When the occurrence was recorded, to the microsecond so that it matches the stored row.
    #[serde(with = "super::iso8601_micros")]
    pub created_at: PrimitiveDateTime,
    /// Id of the occurrence.
    pub id: String,
}

/// Field a list of alert occurrences is sorted by.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "sort_field", rename_all = "snake_case")]
pub enum AlertOccurrenceSortField {
    /// When the occurrence was recorded.
    CreatedAt {
        /// Position to read from, absent for the first page.
        cursor_value: Option<AlertOccurrenceCursor>,
    },
}

#[cfg(feature = "diesel")]
common_utils::impl_to_sql_from_sql_json!(AlertOccurrenceData);
