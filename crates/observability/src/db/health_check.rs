use diesel_models::{
    errors::DatabaseError, query::generics::db_metrics::DatabaseOperation, StorageResult,
};
use error_stack::ResultExt;

use super::Store;

#[async_trait::async_trait]
pub trait HealthCheckDbInterface {
    async fn select_one(&self) -> StorageResult<()>;
}

#[async_trait::async_trait]
impl HealthCheckDbInterface for Store {
    async fn select_one(&self) -> StorageResult<()> {
        let conn = self.get_connection().await?;
        let query = diesel::select(diesel::dsl::sql::<diesel::sql_types::Integer>("1"));
        conn.track_get_result::<(), _, i32>(DatabaseOperation::FindOne, query)
            .await
            .map(|_| ())
            .change_context(DatabaseError::Others)
    }
}
