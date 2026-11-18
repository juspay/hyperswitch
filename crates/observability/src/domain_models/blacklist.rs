use api_models::observability::alert_manager::blacklist as api;
use diesel_models::observability::alert_manager::blacklist as storage;
use error_stack::{report, ResultExt};
use time::PrimitiveDateTime;

use super::behaviour::Conversion;
use crate::errors::alert_manager::{AlertManagerError, AlertManagerResult};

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

fn validate_request(rule_id: &str, merchant_id: &str, created_by: &str) -> AlertManagerResult<()> {
    if rule_id.is_empty() {
        return Err(report!(AlertManagerError::InvalidRequest))
            .attach_printable("rule_id must not be blank");
    }
    if merchant_id.is_empty() {
        return Err(report!(AlertManagerError::InvalidRequest))
            .attach_printable("merchant_id must not be empty");
    }
    if created_by.is_empty() {
        return Err(report!(AlertManagerError::InvalidRequest))
            .attach_printable("created_by must not be blank");
    }
    Ok(())
}

impl TryFrom<api::BlacklistUpsertRequest> for BlacklistEntry {
    type Error = error_stack::Report<AlertManagerError>;

    fn try_from(request: api::BlacklistUpsertRequest) -> Result<Self, Self::Error> {
        let rule_id = request.rule_id.trim().to_owned();
        let merchant_id = request.merchant_id.trim().to_owned();
        let created_by = request.created_by.trim().to_owned();
        validate_request(&rule_id, &merchant_id, &created_by)?;
        Ok(Self {
            rule_id,
            merchant_id,
            profile_id: request.profile_id.trim().to_owned(),
            reason: request.reason,
            created_by,
            last_updated_at: common_utils::date_time::now(),
            is_deleted: false,
        })
    }
}

impl TryFrom<api::BlacklistDeleteRequest> for BlacklistEntry {
    type Error = error_stack::Report<AlertManagerError>;

    fn try_from(request: api::BlacklistDeleteRequest) -> Result<Self, Self::Error> {
        let rule_id = request.rule_id.trim().to_owned();
        let merchant_id = request.merchant_id.trim().to_owned();
        let created_by = request.created_by.trim().to_owned();
        validate_request(&rule_id, &merchant_id, &created_by)?;
        Ok(Self {
            rule_id,
            merchant_id,
            profile_id: request.profile_id.trim().to_owned(),
            reason: String::new(),
            created_by,
            last_updated_at: common_utils::date_time::now(),
            is_deleted: true,
        })
    }
}

impl From<BlacklistEntry> for api::BlacklistEntry {
    fn from(entry: BlacklistEntry) -> Self {
        Self {
            rule_id: entry.rule_id,
            merchant_id: entry.merchant_id,
            profile_id: entry.profile_id,
            reason: entry.reason,
            created_by: entry.created_by,
            last_updated_at: entry.last_updated_at,
        }
    }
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
