use common_enums::observability::alert_actions::AlertActionStatus;
use common_types::observability::alert_actions::AlertActionConfiguration;
use diesel::{AsChangeset, Identifiable, Insertable, Queryable, Selectable};
use time::PrimitiveDateTime;

use crate::observability::schema::alert_action;

#[derive(Clone, Debug, Insertable)]
#[diesel(table_name = alert_action)]
pub struct AlertActionNew {
    pub id: String,
    pub alert_action_id: String,
    pub version: i32,
    pub rule_id: String,
    pub config: AlertActionConfiguration,
    pub status: AlertActionStatus,
    pub priority: i32,
    pub created_by: String,
    pub created_at: PrimitiveDateTime,
}

#[derive(
    Clone, Debug, Identifiable, Queryable, Selectable, serde::Serialize, serde::Deserialize,
)]
#[diesel(
    table_name = alert_action,
    primary_key(id),
    check_for_backend(diesel::pg::Pg)
)]
pub struct AlertAction {
    pub id: String,
    pub alert_action_id: String,
    pub version: i32,
    pub rule_id: String,
    pub config: AlertActionConfiguration,
    pub status: AlertActionStatus,
    pub priority: i32,
    pub created_by: String,
    pub created_at: PrimitiveDateTime,
}

#[derive(Clone, Debug, AsChangeset)]
#[diesel(table_name = alert_action)]
pub struct AlertActionUpdateInternal {
    pub priority: Option<i32>,
}

#[derive(Clone, Debug)]
pub enum AlertActionUpdate {
    PriorityUpdate { priority: i32 },
}

impl From<AlertActionUpdate> for AlertActionUpdateInternal {
    fn from(update: AlertActionUpdate) -> Self {
        match update {
            AlertActionUpdate::PriorityUpdate { priority } => Self {
                priority: Some(priority),
            },
        }
    }
}
