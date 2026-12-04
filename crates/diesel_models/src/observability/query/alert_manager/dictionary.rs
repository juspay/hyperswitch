use diesel::prelude::*;
use error_stack::report;

use crate::{
    errors::DatabaseError,
    observability::{
        alert_manager::dictionary::{DictionaryEntry, DictionaryEntryNew},
        schema::alert_dictionary::{self, dsl},
    },
    query::generics::db_metrics::DatabaseOperation,
    DatabaseConnectionWithContext, StorageResult,
};

impl DictionaryEntry {
    pub async fn list(conn: &DatabaseConnectionWithContext<'_>) -> StorageResult<Vec<Self>> {
        let query = dsl::alert_dictionary
            .order((dsl::name, dsl::key))
            .select(Self::as_select());
        conn.track_load::<alert_dictionary::table, _, _>(DatabaseOperation::Filter, query)
            .await
            .map_err(|error| report!(error).change_context(DatabaseError::Others))
    }
}

impl DictionaryEntryNew {
    pub async fn upsert(
        self,
        conn: &DatabaseConnectionWithContext<'_>,
    ) -> StorageResult<DictionaryEntry> {
        let query = diesel::insert_into(alert_dictionary::table)
            .values(self)
            .on_conflict((dsl::name, dsl::key))
            .do_update()
            .set((
                dsl::product.eq(diesel::upsert::excluded(dsl::product)),
                dsl::values.eq(diesel::upsert::excluded(dsl::values)),
                dsl::metadata.eq(diesel::upsert::excluded(dsl::metadata)),
                dsl::updated_by.eq(diesel::upsert::excluded(dsl::updated_by)),
                dsl::last_updated_at.eq(diesel::upsert::excluded(dsl::last_updated_at)),
            ))
            .returning(DictionaryEntry::as_returning());
        conn.track_get_result::<alert_dictionary::table, _, _>(DatabaseOperation::Insert, query)
            .await
            .map_err(|error| report!(error).change_context(DatabaseError::Others))
    }
}
