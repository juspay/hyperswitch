use api_models::observability::alert_manager::metadata as api;
use diesel_models::observability::alert_manager::metadata as storage;
use error_stack::{report, ResultExt};
use time::PrimitiveDateTime;

use super::behaviour::Conversion;
use crate::errors::alert_manager::{AlertManagerError, AlertManagerResult};

#[derive(Clone, Debug)]
pub struct AlertMetadataPatch {
    pub id: String,
    pub metadata: Option<String>,
    pub snooze: Option<String>,
    pub updated_by: String,
}

#[derive(Clone, Debug)]
pub struct AlertMetadataEntry {
    pub id: String,
    pub metadata: String,
    pub snooze: String,
    pub updated_by: String,
    pub last_updated_at: PrimitiveDateTime,
}

impl AlertMetadataPatch {
    pub fn try_from_request(
        id: String,
        request: api::AlertMetadataPatchRequest,
    ) -> AlertManagerResult<Self> {
        let id = id.trim().to_owned();
        if id.is_empty() {
            return Err(report!(AlertManagerError::InvalidRequest))
                .attach_printable("id must not be empty");
        }
        let updated_by = request.updated_by.trim().to_owned();
        if updated_by.is_empty() {
            return Err(report!(AlertManagerError::InvalidRequest))
                .attach_printable("updated_by must not be blank");
        }
        Ok(Self {
            id,
            metadata: request.metadata,
            snooze: request.snooze,
            updated_by,
        })
    }

    pub fn into_storage(self) -> (storage::AlertMetadataNew, storage::AlertMetadataChangeset) {
        let new = storage::AlertMetadataNew {
            id: self.id,
            metadata: self.metadata.clone().unwrap_or_else(|| "{}".to_owned()),
            snooze: self.snooze.clone().unwrap_or_default(),
            updated_by: self.updated_by.clone(),
        };
        let changeset = storage::AlertMetadataChangeset {
            metadata: self.metadata,
            snooze: self.snooze,
            updated_by: self.updated_by,
        };
        (new, changeset)
    }
}

impl Conversion for AlertMetadataEntry {
    type DstType = storage::AlertMetadataEntry;
    type NewDstType = storage::AlertMetadataNew;

    fn convert(self) -> Self::DstType {
        storage::AlertMetadataEntry {
            id: self.id,
            metadata: self.metadata,
            snooze: self.snooze,
            updated_by: self.updated_by,
            last_updated_at: self.last_updated_at,
        }
    }

    fn construct_new(self) -> Self::NewDstType {
        storage::AlertMetadataNew {
            id: self.id,
            metadata: self.metadata,
            snooze: self.snooze,
            updated_by: self.updated_by,
        }
    }

    fn convert_back(item: Self::DstType) -> Self {
        Self {
            id: item.id,
            metadata: item.metadata,
            snooze: item.snooze,
            updated_by: item.updated_by,
            last_updated_at: item.last_updated_at,
        }
    }
}

impl From<AlertMetadataEntry> for api::AlertMetadataEntryResponse {
    fn from(entry: AlertMetadataEntry) -> Self {
        Self {
            id: entry.id,
            metadata: entry.metadata,
            snooze: entry.snooze,
            updated_by: entry.updated_by,
            last_updated_at: entry.last_updated_at,
        }
    }
}
