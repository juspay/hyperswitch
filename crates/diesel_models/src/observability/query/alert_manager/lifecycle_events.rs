use diesel::{pg::Pg, prelude::*};
use error_stack::ResultExt;
use time::PrimitiveDateTime;

use crate::{
    errors::DatabaseError,
    observability::{
        alert_manager::lifecycle_events::{
            LifecycleEvent, LifecycleEventListParams, LifecycleEventNew,
        },
        schema::alert_lifecycle_events::{self, dsl},
    },
    query::generics::db_metrics::DatabaseOperation,
    DatabaseConnectionWithContext, StorageResult,
};

impl LifecycleEvent {
    pub async fn list_overlapping(
        conn: &DatabaseConnectionWithContext<'_>,
        from: Option<PrimitiveDateTime>,
        to: Option<PrimitiveDateTime>,
    ) -> StorageResult<Vec<Self>> {
        let mut query = crate::list::into_boxed_list(dsl::alert_lifecycle_events);
        if let Some(from) = from {
            query = query.filter(dsl::last_seen.ge(from));
        }
        if let Some(to) = to {
            query = query.filter(dsl::first_seen.le(to));
        }
        let query = query.order(dsl::alert_key);
        conn.track_load::<alert_lifecycle_events::table, _, _>(DatabaseOperation::Filter, query)
            .await
            .change_context(DatabaseError::Others)
    }

    fn filter_by_params(
        params: &LifecycleEventListParams,
    ) -> alert_lifecycle_events::BoxedQuery<'static, Pg> {
        let mut query = crate::list::into_boxed_list(dsl::alert_lifecycle_events);
        if let Some(from) = params.from {
            query = query.filter(dsl::first_seen.ge(from));
        }
        if let Some(to) = params.to {
            query = query.filter(dsl::first_seen.le(to));
        }
        if let Some(alert_key) = &params.alert_key {
            query = query.filter(dsl::alert_key.eq_any(alert_key.clone()));
        }
        if let Some(detector) = &params.detector {
            query = query.filter(dsl::detector.eq_any(detector.clone()));
        }
        if let Some(state) = &params.state {
            query = query.filter(dsl::state.eq_any(state.clone()));
        }
        if let Some(merchant_id) = &params.merchant_id {
            query = query.filter(dsl::merchant_id.eq_any(merchant_id.clone()));
        }
        if let Some(profile_id) = &params.profile_id {
            query = query.filter(dsl::profile_id.eq_any(profile_id.clone()));
        }
        if let Some(connector) = &params.connector {
            query = query.filter(dsl::connector.eq_any(connector.clone()));
        }
        if let Some(severity) = &params.severity {
            query = query.filter(dsl::severity.eq_any(severity.clone()));
        }
        if let Some(exclude_alert_key) = &params.exclude_alert_key {
            query = query.filter(dsl::alert_key.ne_all(exclude_alert_key.clone()));
        }
        query
    }

    pub async fn list_by_params(
        conn: &DatabaseConnectionWithContext<'_>,
        params: &LifecycleEventListParams,
    ) -> StorageResult<Vec<Self>> {
        let query = Self::filter_by_params(params);
        let query = match params.limit {
            Some(limit) => crate::list::apply_pagination(
                // The severities critical, high and medium sort in that order.
                query.order((
                    dsl::severity.asc(),
                    dsl::failed.desc(),
                    dsl::sr.asc(),
                    dsl::merchant_id.asc(),
                    dsl::profile_id.asc(),
                    dsl::alert_key.asc(),
                )),
                limit,
                params.offset,
            ),
            None => query.order(dsl::alert_key),
        };
        conn.track_load::<alert_lifecycle_events::table, _, _>(DatabaseOperation::Filter, query)
            .await
            .change_context(DatabaseError::Others)
    }

    pub async fn count_by_params(
        conn: &DatabaseConnectionWithContext<'_>,
        params: &LifecycleEventListParams,
    ) -> StorageResult<i64> {
        let query = Self::filter_by_params(params).select(diesel::dsl::count_star());
        conn.track_get_result::<alert_lifecycle_events::table, _, i64>(
            DatabaseOperation::Count,
            query,
        )
        .await
        .change_context(DatabaseError::Others)
    }

    pub async fn replace_batch_and_cleanup(
        rows: Vec<LifecycleEventNew>,
        retention_cutoff: PrimitiveDateTime,
        conn: &DatabaseConnectionWithContext<'_>,
    ) -> StorageResult<usize> {
        let persisted = rows.len();
        conn.transaction_async(move |conn| async move {
            for row in rows {
                // Only a newer snapshot may overwrite a stored episode.
                let query = diesel::query_dsl::methods::FilterDsl::filter(
                    diesel::insert_into(alert_lifecycle_events::table)
                        .values(row)
                        .on_conflict(dsl::alert_key)
                        .do_update()
                        .set((
                            dsl::detector.eq(diesel::upsert::excluded(dsl::detector)),
                            dsl::merchant_id.eq(diesel::upsert::excluded(dsl::merchant_id)),
                            dsl::profile_id.eq(diesel::upsert::excluded(dsl::profile_id)),
                            dsl::state.eq(diesel::upsert::excluded(dsl::state)),
                            dsl::first_seen.eq(diesel::upsert::excluded(dsl::first_seen)),
                            dsl::last_seen.eq(diesel::upsert::excluded(dsl::last_seen)),
                            dsl::recovered_at.eq(diesel::upsert::excluded(dsl::recovered_at)),
                            dsl::runs.eq(diesel::upsert::excluded(dsl::runs)),
                            dsl::severity.eq(diesel::upsert::excluded(dsl::severity)),
                            dsl::sr.eq(diesel::upsert::excluded(dsl::sr)),
                            dsl::failed.eq(diesel::upsert::excluded(dsl::failed)),
                            dsl::total.eq(diesel::upsert::excluded(dsl::total)),
                            dsl::connector.eq(diesel::upsert::excluded(dsl::connector)),
                            dsl::notified_at.eq(diesel::upsert::excluded(dsl::notified_at)),
                            dsl::ts_slack.eq(diesel::upsert::excluded(dsl::ts_slack)),
                            dsl::sent.eq(diesel::upsert::excluded(dsl::sent)),
                            dsl::last_updated_at.eq(diesel::upsert::excluded(dsl::last_updated_at)),
                        )),
                    diesel::upsert::excluded(dsl::last_updated_at).gt(dsl::last_updated_at),
                );
                conn.track_execute::<alert_lifecycle_events::table, _>(
                    DatabaseOperation::Insert,
                    query,
                )
                .await?;
            }

            conn.track_execute::<alert_lifecycle_events::table, _>(
                DatabaseOperation::Delete,
                diesel::delete(
                    dsl::alert_lifecycle_events.filter(dsl::last_updated_at.lt(retention_cutoff)),
                ),
            )
            .await?;

            Ok::<usize, diesel::result::Error>(persisted)
        })
        .await
        .change_context(DatabaseError::Others)
    }
}
