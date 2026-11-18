use diesel_models::{
    observability::alert_manager::rule_toggles::{RuleToggle, RuleToggleNew},
    StorageResult,
};

use super::Store;

#[async_trait::async_trait]
pub trait RuleTogglesInterface {
    async fn list_rule_toggles(&self) -> StorageResult<Vec<RuleToggle>>;
    async fn set_rule_toggle(&self, new: RuleToggleNew) -> StorageResult<RuleToggle>;
}

#[async_trait::async_trait]
impl RuleTogglesInterface for Store {
    async fn list_rule_toggles(&self) -> StorageResult<Vec<RuleToggle>> {
        let conn = self.get_connection().await?;
        RuleToggle::list(&conn).await
    }

    async fn set_rule_toggle(&self, new: RuleToggleNew) -> StorageResult<RuleToggle> {
        let conn = self.get_connection().await?;
        new.upsert(&conn).await
    }
}
