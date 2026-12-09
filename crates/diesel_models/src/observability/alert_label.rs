use diesel::{Identifiable, Insertable, Queryable, Selectable};
use time::PrimitiveDateTime;

use crate::observability::schema::alert_label;

#[derive(Clone, Debug, Insertable, serde::Serialize, serde::Deserialize)]
#[diesel(table_name = alert_label)]
pub struct AlertLabelNew {
    pub occurrence_id: String,
    pub rule_id: String,
    pub key: String,
    pub value: String,
    pub created_at: PrimitiveDateTime,
}

#[derive(
    Clone, Debug, Identifiable, Queryable, Selectable, serde::Serialize, serde::Deserialize,
)]
#[diesel(
    table_name = alert_label,
    primary_key(occurrence_id, key),
    check_for_backend(diesel::pg::Pg)
)]
pub struct AlertLabel {
    pub occurrence_id: String,
    pub rule_id: String,
    pub key: String,
    pub value: String,
    pub created_at: PrimitiveDateTime,
}
