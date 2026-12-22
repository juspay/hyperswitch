use diesel::prelude::*;
use error_stack::ResultExt;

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
        let query = dsl::alert_metadata.order(dsl::id);
        conn.track_load::<alert_metadata::table, _, _>(DatabaseOperation::Filter, query)
            .await
            .change_context(DatabaseError::Others)
    }

    pub async fn list_by_constraints(
        conn: &DatabaseConnectionWithContext<'_>,
        ids: Option<Vec<String>>,
        updated_by: Option<Vec<String>>,
    ) -> StorageResult<Vec<Self>> {
        let mut query = crate::list::into_boxed_list(dsl::alert_metadata);
        if let Some(ids) = ids {
            query = query.filter(dsl::id.eq_any(ids));
        }
        if let Some(updated_by) = updated_by {
            query = query.filter(dsl::updated_by.eq_any(updated_by));
        }
        let query = query.order(dsl::id);
        conn.track_load::<alert_metadata::table, _, _>(DatabaseOperation::Filter, query)
            .await
            .change_context(DatabaseError::Others)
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
            ));
        conn.track_get_result::<alert_metadata::table, _, _>(DatabaseOperation::Insert, query)
            .await
            .change_context(DatabaseError::Others)
    }
}
