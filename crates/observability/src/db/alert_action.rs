use diesel_models::{
    observability::alert_action::{AlertAction, AlertActionNew, AlertActionUpdate},
    StorageResult,
};

use super::Store;

#[async_trait::async_trait]
pub trait AlertActionInterface {
    async fn insert_alert_action(&self, new: AlertActionNew) -> StorageResult<AlertAction>;
    async fn find_latest_alert_action_version_by_id(
        &self,
        id: String,
    ) -> StorageResult<AlertAction>;
    async fn list_latest_alert_action_versions(
        &self,
        rule_id: Option<String>,
    ) -> StorageResult<Vec<AlertAction>>;
    async fn update_alert_action_by_id(
        &self,
        id: String,
        update: AlertActionUpdate,
    ) -> StorageResult<AlertAction>;
}

#[async_trait::async_trait]
impl AlertActionInterface for Store {
    async fn insert_alert_action(&self, new: AlertActionNew) -> StorageResult<AlertAction> {
        let conn = self.get_connection().await?;
        new.insert(&conn).await
    }

    async fn find_latest_alert_action_version_by_id(
        &self,
        id: String,
    ) -> StorageResult<AlertAction> {
        let conn = self.get_connection().await?;
        AlertAction::find_latest_version_by_id(&conn, id).await
    }

    async fn list_latest_alert_action_versions(
        &self,
        rule_id: Option<String>,
    ) -> StorageResult<Vec<AlertAction>> {
        let conn = self.get_connection().await?;
        AlertAction::list_latest_versions(&conn, rule_id).await
    }

    async fn update_alert_action_by_id(
        &self,
        id: String,
        update: AlertActionUpdate,
    ) -> StorageResult<AlertAction> {
        let conn = self.get_connection().await?;
        AlertAction::update_by_id(&conn, id, update.into()).await
    }
}
