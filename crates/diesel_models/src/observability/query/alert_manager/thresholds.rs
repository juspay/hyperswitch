use diesel::prelude::*;
use error_stack::ResultExt;

use crate::{
    errors::DatabaseError,
    observability::{
        alert_manager::thresholds::{
            ThresholdOverride, ThresholdOverrideNew, ThresholdUpsertOutcome,
        },
        schema::success_rate_threshold_overrides::{self, dsl},
    },
    query::generics::{self, db_metrics::DatabaseOperation},
    DatabaseConnectionWithContext, StorageResult,
};

impl ThresholdOverride {
    pub async fn list_active(conn: &DatabaseConnectionWithContext<'_>) -> StorageResult<Vec<Self>> {
        let query = dsl::success_rate_threshold_overrides
            .filter(dsl::is_deleted.eq(false))
            .order((dsl::merchant_id, dsl::profile_id, dsl::name, dsl::product))
            .select(Self::as_select());
        conn.track_load::<success_rate_threshold_overrides::table, _, _>(
            DatabaseOperation::Filter,
            query,
        )
        .await
        .change_context(DatabaseError::Others)
    }
}

impl ThresholdOverrideNew {
    pub async fn upsert_with_limit(
        self,
        conn: &DatabaseConnectionWithContext<'_>,
        max_active_rules: i64,
    ) -> StorageResult<ThresholdUpsertOutcome> {
        let already_active = generics::generic_find_by_id_optional::<
            success_rate_threshold_overrides::table,
            _,
            ThresholdOverride,
        >(
            conn,
            (
                self.name.clone(),
                self.product.clone(),
                self.merchant_id.clone(),
                self.profile_id.clone(),
            ),
        )
        .await?
        .is_some_and(|existing| !existing.is_deleted);

        if max_active_rules > 0 && !already_active {
            let active_count =
                generics::generic_count::<success_rate_threshold_overrides::table, _>(
                    conn,
                    dsl::is_deleted.eq(false),
                )
                .await?;
            if i64::try_from(active_count).map_or(true, |count| count >= max_active_rules) {
                return Ok(ThresholdUpsertOutcome::ActiveRuleLimitReached);
            }
        }

        let query = diesel::insert_into(success_rate_threshold_overrides::table)
            .values(self)
            .on_conflict((dsl::name, dsl::product, dsl::merchant_id, dsl::profile_id))
            .do_update()
            .set((
                dsl::min_volume.eq(diesel::upsert::excluded(dsl::min_volume)),
                dsl::min_impacted_volume.eq(diesel::upsert::excluded(dsl::min_impacted_volume)),
                dsl::tolerance.eq(diesel::upsert::excluded(dsl::tolerance)),
                dsl::diff_threshold.eq(diesel::upsert::excluded(dsl::diff_threshold)),
                dsl::updated_by.eq(diesel::upsert::excluded(dsl::updated_by)),
                dsl::last_updated_at.eq(diesel::upsert::excluded(dsl::last_updated_at)),
                dsl::is_deleted.eq(false),
            ))
            .returning(ThresholdOverride::as_returning());
        conn.track_get_result::<success_rate_threshold_overrides::table, _, _>(
            DatabaseOperation::Insert,
            query,
        )
        .await
        .map(ThresholdUpsertOutcome::Stored)
        .change_context(DatabaseError::Others)
    }

    pub async fn tombstone(
        self,
        conn: &DatabaseConnectionWithContext<'_>,
    ) -> StorageResult<ThresholdOverride> {
        let query = diesel::insert_into(success_rate_threshold_overrides::table)
            .values(self)
            .on_conflict((dsl::name, dsl::product, dsl::merchant_id, dsl::profile_id))
            .do_update()
            .set((
                dsl::min_volume.eq(Option::<f64>::None),
                dsl::min_impacted_volume.eq(Option::<f64>::None),
                dsl::tolerance.eq(Option::<f64>::None),
                dsl::diff_threshold.eq(Option::<f64>::None),
                dsl::updated_by.eq(diesel::upsert::excluded(dsl::updated_by)),
                dsl::last_updated_at.eq(diesel::upsert::excluded(dsl::last_updated_at)),
                dsl::is_deleted.eq(true),
            ))
            .returning(ThresholdOverride::as_returning());
        conn.track_get_result::<success_rate_threshold_overrides::table, _, _>(
            DatabaseOperation::Insert,
            query,
        )
        .await
        .change_context(DatabaseError::Others)
    }
}
