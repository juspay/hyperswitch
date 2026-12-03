use async_bb8_diesel::{AsyncConnection, AsyncRunQueryDsl};
use error_stack::report;

use crate::{
    errors::DatabaseError,
    observability::{
        alert_manager::alert_occurrence::AlertOccurrenceNew, schema::alert_occurrence,
    },
    DatabaseConnectionWithContext, StorageResult,
};

const ROWS_PER_INSERT: usize = 10_000;

impl AlertOccurrenceNew {
    pub async fn insert_batch(
        occurrences: Vec<Self>,
        conn: &DatabaseConnectionWithContext<'_>,
    ) -> StorageResult<usize> {
        if occurrences.is_empty() {
            return Ok(0);
        }
        let inserted = occurrences.len();
        conn.raw_connection()
            .transaction_async(move |connection| async move {
                for chunk in occurrences.chunks(ROWS_PER_INSERT) {
                    diesel::insert_into(alert_occurrence::table)
                        .values(chunk.to_vec())
                        .execute_async(&connection)
                        .await?;
                }
                Ok::<usize, diesel::result::Error>(inserted)
            })
            .await
            .map_err(|error| report!(error).change_context(DatabaseError::Others))
    }
}
