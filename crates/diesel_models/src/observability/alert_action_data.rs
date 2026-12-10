use common_types::observability::alert_action::AlertActionMetadata;
use diesel::{Identifiable, Insertable, Queryable, Selectable};
use time::PrimitiveDateTime;

use crate::observability::schema::alert_action_data;

#[derive(Clone, Debug, Insertable)]
#[diesel(table_name = alert_action_data)]
pub struct AlertActionDataNew {
    pub id: String,
    pub occurrence_id: String,
    pub action_id: String,
    pub action_version: i32,
    pub metadata: AlertActionMetadata,
    pub created_at: PrimitiveDateTime,
    pub last_modified_at: PrimitiveDateTime,
}

#[derive(
    Clone, Debug, Identifiable, Queryable, Selectable, serde::Serialize, serde::Deserialize,
)]
#[diesel(
    table_name = alert_action_data,
    primary_key(id),
    check_for_backend(diesel::pg::Pg)
)]
pub struct AlertActionData {
    pub id: String,
    pub occurrence_id: String,
    pub action_id: String,
    pub action_version: i32,
    pub metadata: AlertActionMetadata,
    pub created_at: PrimitiveDateTime,
    pub last_modified_at: PrimitiveDateTime,
}
