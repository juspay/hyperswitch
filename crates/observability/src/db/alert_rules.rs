use diesel_models::{
    observability::alert_rules::{AlertRule, AlertRuleNew, AlertRuleUpdate},
    StorageResult,
};
use time::PrimitiveDateTime;

use super::Store;

#[async_trait::async_trait]
pub trait AlertRulesInterface {
    async fn list_alert_rules(&self) -> StorageResult<Vec<AlertRule>>;
    async fn list_due_alert_rules(&self, now: PrimitiveDateTime) -> StorageResult<Vec<AlertRule>>;
    async fn find_alert_rule_by_id(&self, id: String) -> StorageResult<AlertRule>;
    async fn insert_alert_rule(&self, new: AlertRuleNew) -> StorageResult<AlertRule>;
    async fn update_alert_rule_by_id(
        &self,
        id: String,
        update: AlertRuleUpdate,
    ) -> StorageResult<AlertRule>;
}

#[async_trait::async_trait]
impl AlertRulesInterface for Store {
    async fn list_alert_rules(&self) -> StorageResult<Vec<AlertRule>> {
        let conn = self.get_connection().await?;
        AlertRule::list_all(&conn).await
    }

    async fn list_due_alert_rules(&self, now: PrimitiveDateTime) -> StorageResult<Vec<AlertRule>> {
        let conn = self.get_connection().await?;
        AlertRule::list_due(&conn, now).await
    }

    async fn find_alert_rule_by_id(&self, id: String) -> StorageResult<AlertRule> {
        let conn = self.get_connection().await?;
        AlertRule::find_by_id(&conn, id).await
    }

    async fn insert_alert_rule(&self, new: AlertRuleNew) -> StorageResult<AlertRule> {
        let conn = self.get_connection().await?;
        new.insert(&conn).await
    }

    async fn update_alert_rule_by_id(
        &self,
        id: String,
        update: AlertRuleUpdate,
    ) -> StorageResult<AlertRule> {
        let conn = self.get_connection().await?;
        AlertRule::update_by_id(&conn, id, update.into()).await
    }
}
