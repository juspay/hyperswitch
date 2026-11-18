use diesel_models::{
    observability::alert_manager::lifecycle_events::{LifecycleEvent, LifecycleEventNew},
    StorageResult,
};
use time::PrimitiveDateTime;

use super::Store;

#[async_trait::async_trait]
pub trait LifecycleEventsInterface {
    async fn list_lifecycle_events(
        &self,
        from: Option<PrimitiveDateTime>,
        to: Option<PrimitiveDateTime>,
    ) -> StorageResult<Vec<LifecycleEvent>>;
    async fn replace_lifecycle_events(
        &self,
        rows: Vec<LifecycleEventNew>,
        retention_cutoff: PrimitiveDateTime,
    ) -> StorageResult<usize>;
}

#[async_trait::async_trait]
impl LifecycleEventsInterface for Store {
    async fn list_lifecycle_events(
        &self,
        from: Option<PrimitiveDateTime>,
        to: Option<PrimitiveDateTime>,
    ) -> StorageResult<Vec<LifecycleEvent>> {
        let conn = self.get_connection().await?;
        LifecycleEvent::list_overlapping(&conn, from, to).await
    }

    async fn replace_lifecycle_events(
        &self,
        rows: Vec<LifecycleEventNew>,
        retention_cutoff: PrimitiveDateTime,
    ) -> StorageResult<usize> {
        let conn = self.get_connection().await?;
        LifecycleEvent::replace_batch_and_cleanup(rows, retention_cutoff, &conn).await
    }
}
