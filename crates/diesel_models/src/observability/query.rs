pub mod alert_label;
pub mod alert_manager;
pub mod alert_occurrence;
pub mod alert_rules;

use error_stack::ResultExt;

use crate::{
    errors::DatabaseError, query::generics::db_metrics::DatabaseOperation,
    DatabaseConnectionWithContext, StorageResult,
};

pub async fn health_check(conn: &DatabaseConnectionWithContext<'_>) -> StorageResult<()> {
    let query = diesel::select(diesel::dsl::sql::<diesel::sql_types::Integer>("1"));
    conn.track_get_result::<(), _, i32>(DatabaseOperation::FindOne, query)
        .await
        .map(|_| ())
        .change_context(DatabaseError::Others)
}
