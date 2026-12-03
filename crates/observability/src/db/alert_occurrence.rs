//! Storage operations for recorded alert fires.

use diesel_models::{observability::alert_manager::alert_occurrence as storage, StorageResult};

use crate::{db::Store, domain_models::alert_occurrence as domain};

#[async_trait::async_trait]
pub trait AlertOccurrenceInterface {
    async fn insert_alert_occurrences(
        &self,
        occurrences: Vec<domain::AlertOccurrence>,
    ) -> StorageResult<usize>;
}

#[async_trait::async_trait]
impl AlertOccurrenceInterface for Store {
    async fn insert_alert_occurrences(
        &self,
        occurrences: Vec<domain::AlertOccurrence>,
    ) -> StorageResult<usize> {
        storage::AlertOccurrenceNew::insert_batch(
            occurrences.into_iter().map(Into::into).collect(),
            &self.connection().await?,
        )
        .await
    }
}
