use diesel_models::{
    observability::alert_action::{AlertAction, AlertActionNew},
    StorageResult,
};

use super::Store;

#[async_trait::async_trait]
pub trait AlertActionInterface {
    async fn insert_alert_action(&self, new: AlertActionNew) -> StorageResult<AlertAction>;
    async fn find_latest_alert_action_by_id(&self, id: String) -> StorageResult<AlertAction>;
    async fn list_latest_alert_actions(
        &self,
        rule_id: Option<String>,
    ) -> StorageResult<Vec<AlertAction>>;
    async fn update_alert_action_priorities(
        &self,
        priorities: Vec<(String, i32)>,
    ) -> StorageResult<()>;
}

#[async_trait::async_trait]
impl AlertActionInterface for Store {
    async fn insert_alert_action(&self, new: AlertActionNew) -> StorageResult<AlertAction> {
        let conn = self.get_connection().await?;
        new.insert(&conn).await
    }

    async fn find_latest_alert_action_by_id(&self, id: String) -> StorageResult<AlertAction> {
        let conn = self.get_connection().await?;
        AlertAction::find_latest_by_id(&conn, id).await
    }

    async fn list_latest_alert_actions(
        &self,
        rule_id: Option<String>,
    ) -> StorageResult<Vec<AlertAction>> {
        let conn = self.get_connection().await?;
        AlertAction::list_latest(&conn, rule_id).await
    }

    async fn update_alert_action_priorities(
        &self,
        priorities: Vec<(String, i32)>,
    ) -> StorageResult<()> {
        let conn = self.get_connection().await?;
        AlertAction::update_priorities(&conn, priorities).await
    }
}
