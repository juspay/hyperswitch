use common_types::observability::{
    alert_occurrence::AlertOccurrenceSortField, pagination::PaginationQuery,
};
use diesel_models::{
    observability::{
        alert_label::{AlertLabel, AlertLabelNew},
        alert_occurrence::{AlertOccurrence, AlertOccurrenceNew},
        CursorPage,
    },
    StorageResult,
};

use super::Store;

#[async_trait::async_trait]
pub trait AlertOccurrenceInterface {
    async fn insert_alert_occurrence(
        &self,
        new: AlertOccurrenceNew,
    ) -> StorageResult<AlertOccurrence>;
    async fn find_alert_occurrence_by_id(&self, id: String) -> StorageResult<AlertOccurrence>;
    async fn list_alert_occurrences(
        &self,
        rule_id: Option<String>,
        pagination: PaginationQuery<AlertOccurrenceSortField>,
    ) -> StorageResult<CursorPage<AlertOccurrence>>;
    async fn batch_insert_alert_labels(&self, labels: Vec<AlertLabelNew>) -> StorageResult<()>;
    async fn list_alert_labels_by_occurrence_id(
        &self,
        occurrence_id: String,
    ) -> StorageResult<Vec<AlertLabel>>;
}

#[async_trait::async_trait]
impl AlertOccurrenceInterface for Store {
    async fn insert_alert_occurrence(
        &self,
        new: AlertOccurrenceNew,
    ) -> StorageResult<AlertOccurrence> {
        let conn = self.get_connection().await?;
        new.insert(&conn).await
    }

    async fn find_alert_occurrence_by_id(&self, id: String) -> StorageResult<AlertOccurrence> {
        let conn = self.get_connection().await?;
        AlertOccurrence::find_by_id(&conn, id).await
    }

    async fn list_alert_occurrences(
        &self,
        rule_id: Option<String>,
        pagination: PaginationQuery<AlertOccurrenceSortField>,
    ) -> StorageResult<CursorPage<AlertOccurrence>> {
        let conn = self.get_connection().await?;
        AlertOccurrence::list_page(&conn, rule_id, pagination).await
    }

    async fn batch_insert_alert_labels(&self, labels: Vec<AlertLabelNew>) -> StorageResult<()> {
        let conn = self.get_connection().await?;
        AlertLabelNew::batch_insert(labels, &conn).await
    }

    async fn list_alert_labels_by_occurrence_id(
        &self,
        occurrence_id: String,
    ) -> StorageResult<Vec<AlertLabel>> {
        let conn = self.get_connection().await?;
        AlertLabel::list_by_occurrence_id(&conn, occurrence_id).await
    }
}
