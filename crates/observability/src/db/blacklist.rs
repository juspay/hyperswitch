use diesel_models::{
    observability::alert_manager::blacklist::{
        BlacklistEntry, BlacklistEntryNew, BlacklistUpsertOutcome,
    },
    StorageResult,
};

use super::Store;

#[async_trait::async_trait]
pub trait BlacklistInterface {
    async fn list_blacklist_entries(&self) -> StorageResult<Vec<BlacklistEntry>>;
    async fn upsert_blacklist_entry(
        &self,
        new: BlacklistEntryNew,
        max_active_rules: i64,
    ) -> StorageResult<BlacklistUpsertOutcome>;
    async fn delete_blacklist_entry(
        &self,
        tombstone: BlacklistEntryNew,
    ) -> StorageResult<BlacklistEntry>;
}

#[async_trait::async_trait]
impl BlacklistInterface for Store {
    async fn list_blacklist_entries(&self) -> StorageResult<Vec<BlacklistEntry>> {
        let conn = self.get_connection().await?;
        BlacklistEntry::list_active(&conn).await
    }

    async fn upsert_blacklist_entry(
        &self,
        new: BlacklistEntryNew,
        max_active_rules: i64,
    ) -> StorageResult<BlacklistUpsertOutcome> {
        let conn = self.get_connection().await?;
        new.upsert_with_limit(&conn, max_active_rules).await
    }

    async fn delete_blacklist_entry(
        &self,
        tombstone: BlacklistEntryNew,
    ) -> StorageResult<BlacklistEntry> {
        let conn = self.get_connection().await?;
        tombstone.tombstone(&conn).await
    }
}
