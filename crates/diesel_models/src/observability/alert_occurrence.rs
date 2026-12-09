use std::collections::BTreeMap;

pub use common_enums::AlertOccurrenceSeverity;
use diesel::{Identifiable, Insertable, Queryable, Selectable};
use time::PrimitiveDateTime;

use crate::observability::schema::alert_occurrence;

#[derive(Clone, Debug, Insertable, serde::Serialize, serde::Deserialize)]
#[diesel(table_name = alert_occurrence)]
pub struct AlertOccurrenceNew {
    pub id: String,
    pub rule_id: String,
    pub severity: AlertOccurrenceSeverity,
    pub occurrence_data: AlertOccurrenceData,
    pub created_at: PrimitiveDateTime,
    pub last_modified_at: PrimitiveDateTime,
}

#[derive(
    Clone, Debug, Identifiable, Queryable, Selectable, serde::Serialize, serde::Deserialize,
)]
#[diesel(table_name = alert_occurrence, primary_key(id), check_for_backend(diesel::pg::Pg))]
pub struct AlertOccurrence {
    pub id: String,
    pub rule_id: String,
    pub severity: AlertOccurrenceSeverity,
    pub occurrence_data: AlertOccurrenceData,
    pub created_at: PrimitiveDateTime,
    pub last_modified_at: PrimitiveDateTime,
}

#[derive(
    Clone,
    Debug,
    PartialEq,
    serde::Deserialize,
    serde::Serialize,
    diesel::AsExpression,
    diesel::FromSqlRow,
)]
#[diesel(sql_type = diesel::sql_types::Jsonb)]
#[serde(tag = "version", rename_all = "snake_case")]
pub enum AlertOccurrenceData {
    V1(AlertOccurrenceDataV1),
}

#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct AlertOccurrenceDataV1 {
    pub current: f64,
    pub threshold: f64,
    pub expected: Option<f64>,
    pub volume: Option<f64>,
    pub annotations: BTreeMap<String, String>,
}

common_utils::impl_to_sql_from_sql_json!(AlertOccurrenceData);

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct AlertOccurrenceCursor {
    pub created_at: PrimitiveDateTime,
    pub id: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CursorDirection {
    #[default]
    Next,
    Previous,
}

#[derive(Clone, Debug)]
pub struct AlertOccurrencePage {
    pub occurrences: Vec<AlertOccurrence>,
    pub has_more: bool,
}
