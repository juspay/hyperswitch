use api_models::observability::alert_action as api;
use common_enums::observability::alert_action::AlertActionStatus;
use common_types::observability::alert_action::{
    AlertActionConfig, AlertActionConfiguration, AlertActionMetadata,
};
use common_utils::{date_time, generate_time_ordered_id};
use diesel_models::observability::{alert_action as storage, alert_action_data as data_storage};
use time::PrimitiveDateTime;

use super::behaviour::Conversion;
use crate::errors::alert_action::AlertActionResult;

const ALERT_ACTION_ID_PREFIX: &str = "act";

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

impl AlertAction {
    pub fn try_new(
        rule_id: String,
        config: AlertActionConfig,
        priority: i32,
        created_by: String,
    ) -> AlertActionResult<Self> {
        let id = generate_time_ordered_id(ALERT_ACTION_ID_PREFIX);
        let action = Self {
            id: id.clone(),
            alert_action_id: id,
            version: 1,
            rule_id,
            config,
            status: AlertActionStatus::Active,
            priority,
            created_by,
            created_at: date_time::now(),
        };
        action.validate()?;
        Ok(action)
    }

    pub fn try_new_versioned(
        &self,
        config: AlertActionConfig,
        updated_by: String,
    ) -> AlertActionResult<Self> {
        let next_version = Self {
            id: generate_time_ordered_id(ALERT_ACTION_ID_PREFIX),
            alert_action_id: self.alert_action_id.clone(),
            version: self.version.saturating_add(1),
            rule_id: self.rule_id.clone(),
            config,
            status: self.status,
            priority: self.priority,
            created_by: updated_by,
            created_at: date_time::now(),
        };
        next_version.validate()?;
        Ok(next_version)
    }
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

#[derive(Clone, Debug, PartialEq)]
pub struct AlertActionData {
    pub id: String,
    pub occurrence_id: String,
    pub action_id: String,
    pub action_version: i32,
    pub metadata: AlertActionMetadata,
    pub created_at: PrimitiveDateTime,
    pub last_modified_at: PrimitiveDateTime,
}

const ALERT_ACTION_DATA_ID_PREFIX: &str = "aad";

impl AlertActionData {
    pub fn new(
        occurrence_id: String,
        action_id: String,
        action_version: i32,
        metadata: AlertActionMetadata,
    ) -> Self {
        let now = date_time::now();
        Self {
            id: generate_time_ordered_id(ALERT_ACTION_DATA_ID_PREFIX),
            occurrence_id,
            action_id,
            action_version,
            metadata,
            created_at: now,
            last_modified_at: now,
        }
    }
}

impl Conversion for AlertActionData {
    type DstType = data_storage::AlertActionData;
    type NewDstType = data_storage::AlertActionDataNew;

    fn convert(self) -> Self::DstType {
        data_storage::AlertActionData {
            id: self.id,
            occurrence_id: self.occurrence_id,
            action_id: self.action_id,
            action_version: self.action_version,
            metadata: self.metadata,
            created_at: self.created_at,
            last_modified_at: self.last_modified_at,
        }
    }

    fn construct_new(self) -> Self::NewDstType {
        data_storage::AlertActionDataNew {
            id: self.id,
            occurrence_id: self.occurrence_id,
            action_id: self.action_id,
            action_version: self.action_version,
            metadata: self.metadata,
            created_at: self.created_at,
            last_modified_at: self.last_modified_at,
        }
    }

    fn convert_back(item: Self::DstType) -> Self {
        Self {
            id: item.id,
            occurrence_id: item.occurrence_id,
            action_id: item.action_id,
            action_version: item.action_version,
            metadata: item.metadata,
            created_at: item.created_at,
            last_modified_at: item.last_modified_at,
        }
    }
}
