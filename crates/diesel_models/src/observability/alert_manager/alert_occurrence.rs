//! PostgreSQL rows for recorded alert fires.

use diesel::Insertable;
use time::PrimitiveDateTime;

use crate::observability::schema::alert_occurrence;

#[derive(Clone, Debug, Insertable)]
#[diesel(table_name = alert_occurrence)]
pub struct AlertOccurrenceNew {
    pub id: String,
    pub rule_id: String,
    pub severity: String,
    pub annotations: OccurrenceAnnotations,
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
pub enum OccurrenceAnnotations {
    V1(OccurrenceAnnotationsV1),
}

#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct OccurrenceAnnotationsV1 {
    pub current: f64,
    pub threshold: f64,
    pub expected: Option<f64>,
    pub volume: Option<f64>,
}

common_utils::impl_to_sql_from_sql_json!(OccurrenceAnnotations);
