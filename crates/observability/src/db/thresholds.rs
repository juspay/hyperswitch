use diesel_models::{
    observability::alert_manager::thresholds::{
        ThresholdOverride, ThresholdOverrideNew, ThresholdUpsertOutcome,
    },
    StorageResult,
};

use super::Store;

#[async_trait::async_trait]
pub trait ThresholdsInterface {
    async fn list_threshold_overrides(&self) -> StorageResult<Vec<ThresholdOverride>>;
    async fn upsert_threshold_override(
        &self,
        new: ThresholdOverrideNew,
        max_active_rules: i64,
    ) -> StorageResult<ThresholdUpsertOutcome>;
    async fn delete_threshold_override(
        &self,
        tombstone: ThresholdOverrideNew,
    ) -> StorageResult<ThresholdOverride>;
}

#[async_trait::async_trait]
impl ThresholdsInterface for Store {
    async fn list_threshold_overrides(&self) -> StorageResult<Vec<ThresholdOverride>> {
        let conn = self.get_connection().await?;
        ThresholdOverride::list_active(&conn).await
    }

    async fn upsert_threshold_override(
        &self,
        new: ThresholdOverrideNew,
        max_active_rules: i64,
    ) -> StorageResult<ThresholdUpsertOutcome> {
        let conn = self.get_connection().await?;
        new.upsert_with_limit(&conn, max_active_rules).await
    }

    async fn delete_threshold_override(
        &self,
        tombstone: ThresholdOverrideNew,
    ) -> StorageResult<ThresholdOverride> {
        let conn = self.get_connection().await?;
        tombstone.tombstone(&conn).await
    }
}
