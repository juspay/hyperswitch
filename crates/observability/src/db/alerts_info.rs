use diesel_models::{
    observability::alert_manager::alerts_info::{AlertsInfo, AlertsInfoNew},
    StorageResult,
};

use super::Store;

#[async_trait::async_trait]
pub trait AlertsInfoInterface {
    async fn insert_alert_info(&self, new: AlertsInfoNew) -> StorageResult<AlertsInfo>;
}

#[async_trait::async_trait]
impl AlertsInfoInterface for Store {
    async fn insert_alert_info(&self, new: AlertsInfoNew) -> StorageResult<AlertsInfo> {
        let conn = self.get_connection().await?;
        new.insert(&conn).await
    }
}
