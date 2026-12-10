use common_enums::observability::alert_action::AlertActionStatus;
use common_types::observability::alert_action::AlertActionConfiguration;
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
    pub status: Option<AlertActionStatus>,
}

#[derive(Clone, Debug)]
pub enum AlertActionUpdate {
    PriorityUpdate { priority: i32 },
    StatusUpdate { status: AlertActionStatus },
}

impl From<AlertActionUpdate> for AlertActionUpdateInternal {
    fn from(update: AlertActionUpdate) -> Self {
        match update {
            AlertActionUpdate::PriorityUpdate { priority } => Self {
                priority: Some(priority),
                status: None,
            },
            AlertActionUpdate::StatusUpdate { status } => Self {
                priority: None,
                status: Some(status),
            },
        }
    }
}
