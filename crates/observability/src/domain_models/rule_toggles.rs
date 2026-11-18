use api_models::observability::alert_manager::rule_toggles as api;
use diesel_models::observability::alert_manager::rule_toggles as storage;
use error_stack::{report, ResultExt};
use time::PrimitiveDateTime;

use super::behaviour::Conversion;
use crate::errors::alert_manager::{AlertManagerError, AlertManagerResult};

#[derive(Clone, Debug)]
pub struct RuleToggle {
    pub rule_id: String,
    pub is_enabled: bool,
    pub updated_by: String,
    pub last_updated_at: PrimitiveDateTime,
}

impl Conversion for RuleToggle {
    type DstType = storage::RuleToggle;
    type NewDstType = storage::RuleToggleNew;

    fn convert(self) -> Self::DstType {
        storage::RuleToggle {
            rule_id: self.rule_id,
            is_enabled: self.is_enabled,
            updated_by: self.updated_by,
            last_updated_at: self.last_updated_at,
        }
    }

    fn construct_new(self) -> Self::NewDstType {
        storage::RuleToggleNew {
            rule_id: self.rule_id,
            is_enabled: self.is_enabled,
            updated_by: self.updated_by,
        }
    }

    fn convert_back(item: Self::DstType) -> Self {
        Self {
            rule_id: item.rule_id,
            is_enabled: item.is_enabled,
            updated_by: item.updated_by,
            last_updated_at: item.last_updated_at,
        }
    }
}

impl RuleToggle {
    pub fn try_from_request(
        rule_id: String,
        request: api::RuleToggleSetRequest,
    ) -> AlertManagerResult<Self> {
        let rule_id = rule_id.trim().to_owned();
        if rule_id.is_empty() {
            return Err(report!(AlertManagerError::InvalidRequest))
                .attach_printable("rule_id must not be empty");
        }
        let updated_by = request.updated_by.trim().to_owned();
        if updated_by.is_empty() {
            return Err(report!(AlertManagerError::InvalidRequest))
                .attach_printable("updated_by must not be blank");
        }
        Ok(Self {
            rule_id,
            is_enabled: request.is_enabled,
            updated_by,
            last_updated_at: common_utils::date_time::now(),
        })
    }
}

impl From<RuleToggle> for api::RuleToggleResponse {
    fn from(toggle: RuleToggle) -> Self {
        Self {
            rule_id: toggle.rule_id,
            is_enabled: toggle.is_enabled,
            updated_by: toggle.updated_by,
            last_updated_at: toggle.last_updated_at,
        }
    }
}
