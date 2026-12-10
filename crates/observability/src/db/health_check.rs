use diesel_models::{observability::query, StorageResult};

use super::Store;

#[async_trait::async_trait]
pub trait HealthCheckDbInterface {
    async fn select_one(&self) -> StorageResult<()>;
}

#[async_trait::async_trait]
impl HealthCheckDbInterface for Store {
    async fn select_one(&self) -> StorageResult<()> {
        let conn = self.get_connection().await?;
        query::select_one(&conn).await
    }
}
