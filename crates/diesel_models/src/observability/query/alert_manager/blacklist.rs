use diesel::{dsl::count_star, prelude::*};
use error_stack::ResultExt;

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
            .change_context(DatabaseError::Others)
    }
}

impl BlacklistEntryNew {
    pub async fn upsert_with_limit(
        self,
        conn: &DatabaseConnectionWithContext<'_>,
        max_active_rules: i64,
    ) -> StorageResult<BlacklistUpsertOutcome> {
        conn.transaction_async(move |conn| async move {
            // Locking the singleton row serializes the cap check with the write; a waiting
            // transaction then reads the committed count under READ COMMITTED.
            conn.track_first::<alert_blacklist_write_lock::table, _, i16>(
                DatabaseOperation::FindOne,
                alert_blacklist_write_lock::table
                    .select(alert_blacklist_write_lock::lock_key)
                    .for_update(),
            )
            .await?;

            let already_active = conn
                .track_first::<alert_blacklist::table, _, bool>(
                    DatabaseOperation::FindOne,
                    dsl::alert_blacklist
                        .filter(dsl::rule_id.eq(self.rule_id.clone()))
                        .filter(dsl::merchant_id.eq(self.merchant_id.clone()))
                        .filter(dsl::profile_id.eq(self.profile_id.clone()))
                        .select(dsl::is_deleted),
                )
                .await
                .optional()?
                .is_some_and(|deleted| !deleted);

            if max_active_rules > 0 && !already_active {
                let active_count = conn
                    .track_first::<alert_blacklist::table, _, i64>(
                        DatabaseOperation::Count,
                        dsl::alert_blacklist
                            .filter(dsl::is_deleted.eq(false))
                            .select(count_star()),
                    )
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
        .change_context::<DatabaseError>(DatabaseError::Others)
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
            .change_context(DatabaseError::Others)
    }
}
