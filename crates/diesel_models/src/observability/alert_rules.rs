use common_enums::observability::alert_rules::AlertRuleStatus;
use common_types::observability::alert_rules::AlertConfiguration;
use diesel::{AsChangeset, Identifiable, Insertable, Queryable, Selectable};
use time::PrimitiveDateTime;

use crate::observability::schema::alert_rule;

#[derive(Clone, Debug, Insertable)]
#[diesel(table_name = alert_rule)]
pub struct AlertRuleNew {
    pub id: String,
    pub name: String,
    pub status: AlertRuleStatus,
    pub alerts_configuration: AlertConfiguration,
    pub next_run_at: PrimitiveDateTime,
    pub created_at: PrimitiveDateTime,
    pub last_modified_at: PrimitiveDateTime,
}

#[derive(Clone, Debug, AsChangeset)]
#[diesel(table_name = alert_rule)]
pub struct AlertRuleUpdateInternal {
    pub name: Option<String>,
    pub status: Option<AlertRuleStatus>,
    pub alerts_configuration: Option<AlertConfiguration>,
    pub next_run_at: Option<PrimitiveDateTime>,
    pub last_modified_at: PrimitiveDateTime,
}

#[derive(Clone, Debug)]
pub enum AlertRuleUpdate {
    DefinitionUpdate {
        name: String,
        status: AlertRuleStatus,
        alerts_configuration: AlertConfiguration,
    },
    ScheduleUpdate {
        next_run_at: PrimitiveDateTime,
    },
}

impl From<AlertRuleUpdate> for AlertRuleUpdateInternal {
    fn from(update: AlertRuleUpdate) -> Self {
        let last_modified_at = common_utils::date_time::now();
        match update {
            AlertRuleUpdate::DefinitionUpdate {
                name,
                status,
                alerts_configuration,
            } => Self {
                name: Some(name),
                status: Some(status),
                alerts_configuration: Some(alerts_configuration),
                next_run_at: None,
                last_modified_at,
            },
            AlertRuleUpdate::ScheduleUpdate { next_run_at } => Self {
                name: None,
                status: None,
                alerts_configuration: None,
                next_run_at: Some(next_run_at),
                last_modified_at,
            },
        }
    }
}

#[derive(
    Clone, Debug, Identifiable, Queryable, Selectable, serde::Serialize, serde::Deserialize,
)]
#[diesel(
    table_name = alert_rule,
    primary_key(id),
    check_for_backend(diesel::pg::Pg)
)]
pub struct AlertRule {
    pub id: String,
    pub name: String,
    pub status: AlertRuleStatus,
    pub alerts_configuration: AlertConfiguration,
    pub next_run_at: PrimitiveDateTime,
    pub created_at: PrimitiveDateTime,
    pub last_modified_at: PrimitiveDateTime,
}
