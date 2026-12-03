use diesel::{dsl::count_star, prelude::*};
use error_stack::report;

use crate::{
    errors::DatabaseError,
    observability::{
        alert_manager::blacklist::{BlacklistEntry, BlacklistEntryNew, BlacklistUpsertOutcome},
        schema::{
            alert_blacklist::{self, dsl},
            alert_blacklist_write_lock,
        },
    },
    query::generics::db_metrics::DatabaseOperation,
    DatabaseConnectionWithContext, StorageResult,
};

impl BlacklistEntry {
    pub async fn list_active(conn: &DatabaseConnectionWithContext<'_>) -> StorageResult<Vec<Self>> {
        let query = dsl::alert_blacklist
            .filter(dsl::is_deleted.eq(false))
            .order((dsl::merchant_id, dsl::profile_id))
            .select(Self::as_select());
        conn.track_load::<alert_blacklist::table, _, _>(DatabaseOperation::Filter, query)
            .await
            .map_err(|error| report!(error).change_context(DatabaseError::Others))
    }
}

impl BlacklistEntryNew {
    pub async fn upsert_with_limit(
        self,
        conn: &DatabaseConnectionWithContext<'_>,
        max_active_rules: i64,
    ) -> StorageResult<BlacklistUpsertOutcome> {
        conn.transaction_async(move |conn| async move {
            // Serialize every cap check and write. Locking the singleton before reading
            // also makes a waiting transaction's subsequent reads observe the commit that
            // released the lock under PostgreSQL's default READ COMMITTED isolation.
            let query = alert_blacklist_write_lock::table
                .select(alert_blacklist_write_lock::lock_key)
                .for_update();
            conn.track_first::<alert_blacklist_write_lock::table, _, i16>(
                DatabaseOperation::FindOne,
                query,
            )
            .await?;

            let query = dsl::alert_blacklist
                .filter(dsl::rule_id.eq(self.rule_id.clone()))
                .filter(dsl::merchant_id.eq(self.merchant_id.clone()))
                .filter(dsl::profile_id.eq(self.profile_id.clone()))
                .select(dsl::is_deleted);
            let already_active = conn
                .track_first::<alert_blacklist::table, _, bool>(DatabaseOperation::FindOne, query)
                .await
                .optional()?
                .is_some_and(|deleted| !deleted);

            if max_active_rules > 0 && !already_active {
                let query = dsl::alert_blacklist
                    .filter(dsl::is_deleted.eq(false))
                    .select(count_star());
                let active_count = conn
                    .track_first::<alert_blacklist::table, _, i64>(DatabaseOperation::Count, query)
                    .await?;
                if active_count >= max_active_rules {
                    return Ok(BlacklistUpsertOutcome::ActiveRuleLimitReached);
                }
            }

            let query = diesel::insert_into(alert_blacklist::table)
                .values(self)
                .on_conflict((dsl::rule_id, dsl::merchant_id, dsl::profile_id))
                .do_update()
                .set((
                    dsl::reason.eq(diesel::upsert::excluded(dsl::reason)),
                    dsl::created_by.eq(diesel::upsert::excluded(dsl::created_by)),
                    dsl::last_updated_at.eq(diesel::upsert::excluded(dsl::last_updated_at)),
                    dsl::is_deleted.eq(false),
                ))
                .returning(BlacklistEntry::as_returning());
            conn.track_get_result::<alert_blacklist::table, _, _>(DatabaseOperation::Insert, query)
                .await
                .map(BlacklistUpsertOutcome::Stored)
        })
        .await
        .map_err(|error| report!(error).change_context(DatabaseError::Others))
    }

    pub async fn tombstone(
        self,
        conn: &DatabaseConnectionWithContext<'_>,
    ) -> StorageResult<BlacklistEntry> {
        let query = diesel::insert_into(alert_blacklist::table)
            .values(self)
            .on_conflict((dsl::rule_id, dsl::merchant_id, dsl::profile_id))
            .do_update()
            .set((
                dsl::reason.eq(diesel::upsert::excluded(dsl::reason)),
                dsl::created_by.eq(diesel::upsert::excluded(dsl::created_by)),
                dsl::last_updated_at.eq(diesel::upsert::excluded(dsl::last_updated_at)),
                dsl::is_deleted.eq(true),
            ))
            .returning(BlacklistEntry::as_returning());
        conn.track_get_result::<alert_blacklist::table, _, _>(DatabaseOperation::Insert, query)
            .await
            .map_err(|error| report!(error).change_context(DatabaseError::Others))
    }
}
