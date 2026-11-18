use diesel_models::{
    observability::alert_manager::dictionary::{DictionaryEntry, DictionaryEntryNew},
    StorageResult,
};

use super::Store;

#[async_trait::async_trait]
pub trait DictionaryInterface {
    async fn list_dictionary_entries(&self) -> StorageResult<Vec<DictionaryEntry>>;
    async fn upsert_dictionary_entry(
        &self,
        new: DictionaryEntryNew,
    ) -> StorageResult<DictionaryEntry>;
}

#[async_trait::async_trait]
impl DictionaryInterface for Store {
    async fn list_dictionary_entries(&self) -> StorageResult<Vec<DictionaryEntry>> {
        let conn = self.get_connection().await?;
        DictionaryEntry::list(&conn).await
    }

    async fn upsert_dictionary_entry(
        &self,
        new: DictionaryEntryNew,
    ) -> StorageResult<DictionaryEntry> {
        let conn = self.get_connection().await?;
        new.upsert(&conn).await
    }
}
