use diesel_models::observability::alert_label as storage;
use time::PrimitiveDateTime;

use super::behaviour::Conversion;

#[derive(Clone, Debug, PartialEq)]
pub struct AlertLabel {
    pub occurrence_id: String,
    pub rule_id: String,
    pub key: String,
    pub value: String,
    pub created_at: PrimitiveDateTime,
}

impl AlertLabel {
    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn value(&self) -> &str {
        &self.value
    }
}

impl Conversion for AlertLabel {
    type DstType = storage::AlertLabel;
    type NewDstType = storage::AlertLabelNew;

    fn convert(self) -> Self::DstType {
        storage::AlertLabel {
            occurrence_id: self.occurrence_id,
            rule_id: self.rule_id,
            key: self.key,
            value: self.value,
            created_at: self.created_at,
        }
    }

    fn construct_new(self) -> Self::NewDstType {
        storage::AlertLabelNew {
            occurrence_id: self.occurrence_id,
            rule_id: self.rule_id,
            key: self.key,
            value: self.value,
            created_at: self.created_at,
        }
    }

    fn convert_back(item: Self::DstType) -> Self {
        Self {
            occurrence_id: item.occurrence_id,
            rule_id: item.rule_id,
            key: item.key,
            value: item.value,
            created_at: item.created_at,
        }
    }
}
