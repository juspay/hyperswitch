use common_types::observability::{
    alert_occurrence::AlertOccurrenceSortField, pagination::PaginationQuery,
};
use diesel_models::{
    errors::DatabaseError,
    observability::{
        alert_label::{AlertLabel, AlertLabelNew},
        alert_occurrence::{AlertOccurrence, AlertOccurrenceNew},
        CursorPage,
    },
    StorageResult,
};
use error_stack::ResultExt;

use super::Store;

#[async_trait::async_trait]
pub trait AlertOccurrenceInterface {
    async fn insert_alert_occurrence_with_labels(
        &self,
        new: AlertOccurrenceNew,
        labels: Vec<AlertLabelNew>,
    ) -> StorageResult<AlertOccurrence>;
    async fn find_alert_occurrence_by_id(&self, id: String) -> StorageResult<AlertOccurrence>;
    async fn list_alert_occurrences(
        &self,
        rule_id: Option<String>,
        pagination: PaginationQuery<AlertOccurrenceSortField>,
    ) -> StorageResult<CursorPage<AlertOccurrence>>;
    async fn list_alert_labels_by_occurrence_id(
        &self,
        occurrence_id: String,
    ) -> StorageResult<Vec<AlertLabel>>;
    async fn find_previous_alert_occurrence_id_by_rule_id_labels(
        &self,
        rule_id: String,
        occurrence_id: String,
        labels: Vec<(String, String)>,
    ) -> StorageResult<Option<String>>;
}

#[async_trait::async_trait]
impl AlertOccurrenceInterface for Store {
    async fn insert_alert_occurrence_with_labels(
        &self,
        new: AlertOccurrenceNew,
        labels: Vec<AlertLabelNew>,
    ) -> StorageResult<AlertOccurrence> {
        let conn = self.get_connection().await?;
        conn.transaction_async(|conn| async move {
            let occurrence = new
                .insert(conn)
                .await
                .map_err(|error| *error.current_context())?;
            AlertLabelNew::batch_insert(labels, conn)
                .await
                .map_err(|error| *error.current_context())?;
            Ok::<_, DatabaseError>(occurrence)
        })
        .await
        .change_context(DatabaseError::Others)
        .attach_printable("Failed to insert the alert occurrence with its labels atomically")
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

    async fn list_alert_labels_by_occurrence_id(
        &self,
        occurrence_id: String,
    ) -> StorageResult<Vec<AlertLabel>> {
        let conn = self.get_connection().await?;
        AlertLabel::list_by_occurrence_id(&conn, occurrence_id).await
    }

    async fn find_previous_alert_occurrence_id_by_rule_id_labels(
        &self,
        rule_id: String,
        occurrence_id: String,
        labels: Vec<(String, String)>,
    ) -> StorageResult<Option<String>> {
        let conn = self.get_connection().await?;
        AlertLabel::find_optional_previous_occurrence_id_by_rule_id_labels(
            &conn,
            rule_id,
            occurrence_id,
            labels,
        )
        .await
    }
}
