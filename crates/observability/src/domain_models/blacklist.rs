use diesel_models::observability::alert_manager::blacklist as storage;
use time::PrimitiveDateTime;

use super::behaviour::Conversion;

#[derive(Clone, Debug)]
pub struct BlacklistEntry {
    pub rule_id: String,
    pub merchant_id: String,
    pub profile_id: String,
    pub reason: String,
    pub created_by: String,
    pub last_updated_at: PrimitiveDateTime,
    pub is_deleted: bool,
}

impl Conversion for BlacklistEntry {
    type DstType = storage::BlacklistEntry;
    type NewDstType = storage::BlacklistEntryNew;

    fn convert(self) -> Self::DstType {
        storage::BlacklistEntry {
            rule_id: self.rule_id,
            merchant_id: self.merchant_id,
            profile_id: self.profile_id,
            reason: self.reason,
            created_by: self.created_by,
            last_updated_at: self.last_updated_at,
            is_deleted: self.is_deleted,
        }
    }

    fn construct_new(self) -> Self::NewDstType {
        storage::BlacklistEntryNew {
            rule_id: self.rule_id,
            merchant_id: self.merchant_id,
            profile_id: self.profile_id,
            reason: self.reason,
            created_by: self.created_by,
            is_deleted: self.is_deleted,
        }
    }

    fn convert_back(item: Self::DstType) -> Self {
        Self {
            rule_id: item.rule_id,
            merchant_id: item.merchant_id,
            profile_id: item.profile_id,
            reason: item.reason,
            created_by: item.created_by,
            last_updated_at: item.last_updated_at,
            is_deleted: item.is_deleted,
        }
    }
}

#[derive(Debug)]
pub enum BlacklistUpsertOutcome {
    Stored(BlacklistEntry),
    ActiveRuleLimitReached,
}

impl From<storage::BlacklistUpsertOutcome> for BlacklistUpsertOutcome {
    fn from(outcome: storage::BlacklistUpsertOutcome) -> Self {
        match outcome {
            storage::BlacklistUpsertOutcome::Stored(row) => {
                Self::Stored(BlacklistEntry::convert_back(row))
            }
            storage::BlacklistUpsertOutcome::ActiveRuleLimitReached => Self::ActiveRuleLimitReached,
        }
    }
}
