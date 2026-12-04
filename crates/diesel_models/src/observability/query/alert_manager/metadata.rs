use diesel::prelude::*;
use error_stack::report;

use crate::{
    errors::DatabaseError,
    observability::{
        alert_manager::metadata::{AlertMetadataChangeset, AlertMetadataEntry, AlertMetadataNew},
        schema::alert_metadata::{self, dsl},
    },
    query::generics::db_metrics::DatabaseOperation,
    DatabaseConnectionWithContext, StorageResult,
};

impl AlertMetadataEntry {
    pub async fn list(conn: &DatabaseConnectionWithContext<'_>) -> StorageResult<Vec<Self>> {
        let query = dsl::alert_metadata.order(dsl::id).select(Self::as_select());
        conn.track_load::<alert_metadata::table, _, _>(DatabaseOperation::Filter, query)
            .await
            .map_err(|error| report!(error).change_context(DatabaseError::Others))
    }
}

impl AlertMetadataNew {
    pub async fn patch(
        self,
        changeset: AlertMetadataChangeset,
        conn: &DatabaseConnectionWithContext<'_>,
    ) -> StorageResult<AlertMetadataEntry> {
        let query = diesel::insert_into(alert_metadata::table)
            .values(self)
            .on_conflict(dsl::id)
            .do_update()
            .set((
                changeset,
                dsl::last_updated_at.eq(diesel::upsert::excluded(dsl::last_updated_at)),
            ))
            .returning(AlertMetadataEntry::as_returning());
        conn.track_get_result::<alert_metadata::table, _, _>(DatabaseOperation::Insert, query)
            .await
            .map_err(|error| report!(error).change_context(DatabaseError::Others))
    }
}
