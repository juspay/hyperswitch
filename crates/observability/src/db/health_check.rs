use diesel_models::{observability::query, StorageResult};

use super::Store;

#[async_trait::async_trait]
pub trait HealthCheckDbInterface {
    async fn health_check_db(&self) -> StorageResult<()>;
}

#[async_trait::async_trait]
impl HealthCheckDbInterface for Store {
    async fn health_check_db(&self) -> StorageResult<()> {
        let conn = self.get_connection().await?;
        query::health_check(&conn).await
    }
}
