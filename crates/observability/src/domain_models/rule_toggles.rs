use diesel_models::observability::alert_manager::rule_toggles as storage;
use time::PrimitiveDateTime;

use super::behaviour::Conversion;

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
