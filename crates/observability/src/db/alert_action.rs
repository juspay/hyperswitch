use diesel_models::{
    observability::{
        alert_action::{AlertAction, AlertActionNew, AlertActionUpdate},
        alert_action_data::{AlertActionData, AlertActionDataNew},
    },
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
    async fn list_active_alert_actions_by_rule_id(
        &self,
        rule_id: String,
    ) -> StorageResult<Vec<AlertAction>>;
    async fn update_alert_action_by_id(
        &self,
        id: String,
        update: AlertActionUpdate,
    ) -> StorageResult<AlertAction>;
    async fn insert_alert_action_data(
        &self,
        new: AlertActionDataNew,
    ) -> StorageResult<AlertActionData>;
    async fn find_alert_action_data_by_occurrence_id_action_id(
        &self,
        occurrence_id: String,
        action_id: String,
    ) -> StorageResult<Option<AlertActionData>>;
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

    async fn list_active_alert_actions_by_rule_id(
        &self,
        rule_id: String,
    ) -> StorageResult<Vec<AlertAction>> {
        let conn = self.get_connection().await?;
        AlertAction::list_active_by_rule_id(&conn, rule_id).await
    }

    async fn update_alert_action_by_id(
        &self,
        id: String,
        update: AlertActionUpdate,
    ) -> StorageResult<AlertAction> {
        let conn = self.get_connection().await?;
        AlertAction::update_by_id(&conn, id, update.into()).await
    }

    async fn insert_alert_action_data(
        &self,
        new: AlertActionDataNew,
    ) -> StorageResult<AlertActionData> {
        let conn = self.get_connection().await?;
        new.insert(&conn).await
    }

    async fn find_alert_action_data_by_occurrence_id_action_id(
        &self,
        occurrence_id: String,
        action_id: String,
    ) -> StorageResult<Option<AlertActionData>> {
        let conn = self.get_connection().await?;
        AlertActionData::find_optional_by_occurrence_id_action_id(&conn, occurrence_id, action_id)
            .await
    }
}
