use api_models::observability::alert_manager::dictionary as api;
use diesel_models::observability::alert_manager::dictionary as storage;
use error_stack::{report, ResultExt};
use time::PrimitiveDateTime;

use super::behaviour::Conversion;
use crate::errors::alert_manager::AlertManagerError;

#[derive(Clone, Debug)]
pub struct DictionaryEntry {
    pub name: String,
    pub key: String,
    pub product: String,
    pub values: String,
    pub metadata: String,
    pub updated_by: String,
    pub last_updated_at: PrimitiveDateTime,
}

impl Conversion for DictionaryEntry {
    type DstType = storage::DictionaryEntry;
    type NewDstType = storage::DictionaryEntryNew;

    fn convert(self) -> Self::DstType {
        storage::DictionaryEntry {
            name: self.name,
            key: self.key,
            product: self.product,
            values: self.values,
            metadata: self.metadata,
            updated_by: self.updated_by,
            last_updated_at: self.last_updated_at,
        }
    }

    fn construct_new(self) -> Self::NewDstType {
        storage::DictionaryEntryNew {
            name: self.name,
            key: self.key,
            product: self.product,
            values: self.values,
            metadata: self.metadata,
            updated_by: self.updated_by,
        }
    }

    fn convert_back(item: Self::DstType) -> Self {
        Self {
            name: item.name,
            key: item.key,
            product: item.product,
            values: item.values,
            metadata: item.metadata,
            updated_by: item.updated_by,
            last_updated_at: item.last_updated_at,
        }
    }
}

impl TryFrom<api::DictionaryUpsertRequest> for DictionaryEntry {
    type Error = error_stack::Report<AlertManagerError>;

    fn try_from(request: api::DictionaryUpsertRequest) -> Result<Self, Self::Error> {
        let name = request.name.trim().to_owned();
        let key = request.key.trim().to_owned();
        if name.is_empty() || key.is_empty() {
            return Err(report!(AlertManagerError::InvalidRequest))
                .attach_printable("name and key must not be empty");
        }
        Ok(Self {
            name,
            key,
            product: request.product,
            values: request.values,
            metadata: request.metadata,
            updated_by: request.updated_by,
            last_updated_at: common_utils::date_time::now(),
        })
    }
}

impl From<DictionaryEntry> for api::DictionaryEntryResponse {
    fn from(entry: DictionaryEntry) -> Self {
        Self {
            name: entry.name,
            key: entry.key,
            product: entry.product,
            values: entry.values,
            metadata: entry.metadata,
            updated_by: entry.updated_by,
            last_updated_at: entry.last_updated_at,
        }
    }
}
