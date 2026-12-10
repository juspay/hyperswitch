use api_models::observability::alert_action as api;
use common_enums::observability::alert_action::AlertActionStatus;
use common_types::observability::alert_action::{AlertActionConfig, AlertActionConfiguration};
use diesel_models::observability::alert_action as storage;
use time::PrimitiveDateTime;

use super::behaviour::Conversion;

#[derive(Clone, Debug, PartialEq)]
pub struct AlertAction {
    pub id: String,
    pub alert_action_id: String,
    pub version: i32,
    pub rule_id: String,
    pub config: AlertActionConfig,
    pub status: AlertActionStatus,
    pub priority: i32,
    pub created_by: String,
    pub created_at: PrimitiveDateTime,
}

impl Conversion for AlertAction {
    type DstType = storage::AlertAction;
    type NewDstType = storage::AlertActionNew;

    fn convert(self) -> Self::DstType {
        storage::AlertAction {
            id: self.id,
            alert_action_id: self.alert_action_id,
            version: self.version,
            rule_id: self.rule_id,
            config: AlertActionConfiguration::V1(self.config),
            status: self.status,
            priority: self.priority,
            created_by: self.created_by,
            created_at: self.created_at,
        }
    }

    fn construct_new(self) -> Self::NewDstType {
        storage::AlertActionNew {
            id: self.id,
            alert_action_id: self.alert_action_id,
            version: self.version,
            rule_id: self.rule_id,
            config: AlertActionConfiguration::V1(self.config),
            status: self.status,
            priority: self.priority,
            created_by: self.created_by,
            created_at: self.created_at,
        }
    }

    fn convert_back(item: Self::DstType) -> Self {
        let AlertActionConfiguration::V1(config) = item.config;
        Self {
            id: item.id,
            alert_action_id: item.alert_action_id,
            version: item.version,
            rule_id: item.rule_id,
            config,
            status: item.status,
            priority: item.priority,
            created_by: item.created_by,
            created_at: item.created_at,
        }
    }
}

impl From<AlertAction> for api::AlertActionResponse {
    fn from(action: AlertAction) -> Self {
        Self {
            id: action.alert_action_id,
            version: action.version,
            rule_id: action.rule_id,
            config: action.config,
            status: action.status,
            priority: action.priority,
            created_by: action.created_by,
            created_at: action.created_at,
        }
    }
}
