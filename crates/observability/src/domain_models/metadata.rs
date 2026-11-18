use diesel_models::observability::alert_manager::metadata as storage;
use time::PrimitiveDateTime;

use super::behaviour::Conversion;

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
