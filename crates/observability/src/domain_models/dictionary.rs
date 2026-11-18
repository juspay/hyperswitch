use diesel_models::observability::alert_manager::dictionary as storage;
use time::PrimitiveDateTime;

use super::behaviour::Conversion;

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
