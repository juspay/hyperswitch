use common_enums::observability::alert_rules::Severity;
use common_types::observability::alert_occurrence::AlertOccurrenceData;
use diesel::{Identifiable, Insertable, Queryable, Selectable};
use time::PrimitiveDateTime;

use crate::observability::schema::alert_occurrence;

#[derive(Clone, Debug, Insertable, serde::Serialize, serde::Deserialize)]
#[diesel(table_name = alert_occurrence)]
pub struct AlertOccurrenceNew {
    pub id: String,
    pub rule_id: String,
    pub severity: Severity,
    pub occurrence_data: AlertOccurrenceData,
    pub created_at: PrimitiveDateTime,
    pub last_modified_at: PrimitiveDateTime,
}

#[derive(
    Clone, Debug, Identifiable, Queryable, Selectable, serde::Serialize, serde::Deserialize,
)]
#[diesel(
    table_name = alert_occurrence,
    primary_key(id),
    check_for_backend(diesel::pg::Pg)
)]
pub struct AlertOccurrence {
    pub id: String,
    pub rule_id: String,
    pub severity: Severity,
    pub occurrence_data: AlertOccurrenceData,
    pub created_at: PrimitiveDateTime,
    pub last_modified_at: PrimitiveDateTime,
}
