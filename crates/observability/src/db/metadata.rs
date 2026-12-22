use diesel_models::{
    observability::alert_manager::metadata::{
        AlertMetadataChangeset, AlertMetadataEntry, AlertMetadataNew,
    },
    StorageResult,
};

use super::Store;

#[async_trait::async_trait]
pub trait AlertMetadataInterface {
    async fn list_alert_metadata(&self) -> StorageResult<Vec<AlertMetadataEntry>>;
    async fn list_alert_metadata_by_constraints(
        &self,
        ids: Option<Vec<String>>,
        updated_by: Option<Vec<String>>,
    ) -> StorageResult<Vec<AlertMetadataEntry>>;
    async fn patch_alert_metadata(
        &self,
        new: AlertMetadataNew,
        changeset: AlertMetadataChangeset,
    ) -> StorageResult<AlertMetadataEntry>;
}

#[async_trait::async_trait]
impl AlertMetadataInterface for Store {
    async fn list_alert_metadata(&self) -> StorageResult<Vec<AlertMetadataEntry>> {
        let conn = self.get_connection().await?;
        AlertMetadataEntry::list(&conn).await
    }

    async fn list_alert_metadata_by_constraints(
        &self,
        ids: Option<Vec<String>>,
        updated_by: Option<Vec<String>>,
    ) -> StorageResult<Vec<AlertMetadataEntry>> {
        let conn = self.get_connection().await?;
        AlertMetadataEntry::list_by_constraints(&conn, ids, updated_by).await
    }

    async fn patch_alert_metadata(
        &self,
        new: AlertMetadataNew,
        changeset: AlertMetadataChangeset,
    ) -> StorageResult<AlertMetadataEntry> {
        let conn = self.get_connection().await?;
        new.patch(changeset, &conn).await
    }
}
