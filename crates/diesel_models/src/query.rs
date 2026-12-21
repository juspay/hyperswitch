/// `filter_ordered` and `count_matching` for a table whose list queries take a condition built
/// at run time. They run on Postgres and MongoDB, and keep the SQL a boxed diesel list query
/// had. Written per table rather than through `generics::generic_filter`, whose bounds take
/// rustc many minutes to prove for wide tables such as `payment_intent`.
macro_rules! impl_list_queries {
    ($row:ty, $table:literal) => {
        impl $row {
            /// The rows matching `predicate` in `order`, one page at a time.
            pub async fn filter_ordered<O>(
                conn: &$crate::DatabaseConnectionWithContext<'_>,
                predicate: $crate::backend::BoxedPred<
                    <Self as diesel::associations::HasTable>::Table,
                >,
                order: O,
                limit: Option<i64>,
                offset: Option<i64>,
            ) -> $crate::StorageResult<Vec<Self>>
            where
                O: $crate::backend::Ordering,
                O::Pg: diesel::Expression,
                diesel::dsl::IntoBoxed<
                    'static,
                    <Self as diesel::associations::HasTable>::Table,
                    diesel::pg::Pg,
                >: diesel::query_dsl::methods::OrderDsl<
                    O::Pg,
                    Output = diesel::dsl::IntoBoxed<
                        'static,
                        <Self as diesel::associations::HasTable>::Table,
                        diesel::pg::Pg,
                    >,
                >,
            {
                use diesel::{associations::HasTable, QueryDsl};
                use error_stack::ResultExt;
                use $crate::backend::Predicate;

                #[cfg(feature = "mongodb")]
                if let Some(mongo) = conn.mongo() {
                    return $crate::mongo::exec::filter(
                        conn,
                        mongo,
                        $table,
                        predicate.mongo_filter(),
                        limit,
                        offset,
                        Some(order.mongo_sort()),
                    )
                    .await;
                }
                let mut query = $crate::list::into_boxed_list(<Self as HasTable>::table())
                    .filter(predicate.into_pg())
                    .order(order.into_pg());
                if let Some(limit) = limit {
                    query = query.limit(limit);
                }
                if let Some(offset) = offset {
                    query = query.offset(offset);
                }
                conn.track_get_results::<<Self as HasTable>::Table, _, Self>(
                    $crate::query::generics::db_metrics::DatabaseOperation::Filter,
                    query,
                )
                .await
                .map_err(error_stack::Report::from)
                .change_context($crate::errors::DatabaseError::Others)
                .attach_printable(concat!("Error filtering ", $table, " records"))
            }

            /// How many rows match `predicate`.
            pub async fn count_matching(
                conn: &$crate::DatabaseConnectionWithContext<'_>,
                predicate: $crate::backend::BoxedPred<
                    <Self as diesel::associations::HasTable>::Table,
                >,
            ) -> $crate::StorageResult<usize> {
                $crate::query::generics::generic_count::<
                    <Self as diesel::associations::HasTable>::Table,
                    _,
                >(conn, predicate)
                .await
            }
        }
    };
}

pub mod address;
pub mod api_keys;
pub mod blocklist_lookup;
pub mod business_profile;
mod capture;
pub mod card_issuer;
pub mod cards_info;
pub mod configs;
#[cfg(feature = "v2")]
pub mod revenue_recovery_payment_processor_token;
#[cfg(feature = "v2")]
pub mod revenue_recovery_retry_stats;

pub mod authentication;
pub mod authorization;
pub mod batch_blocklist_job;
pub mod blocklist;
pub mod blocklist_fingerprint;
pub mod callback_mapper;
pub mod customers;
pub mod dashboard_metadata;
pub mod dispute;
pub mod dynamic_routing_stats;
pub mod events;
pub mod file;
pub mod fraud_check;
pub mod generic_link;
pub mod generics;
pub mod gsm;
pub mod hierarchical_resource;
pub mod invoice;
pub mod locker_mock_up;
pub mod mandate;
pub mod merchant_account;
pub mod merchant_connector_account;
pub mod merchant_key_store;
pub mod organization;
pub mod payment_attempt;
pub mod payment_intent;
pub mod payment_link;
pub mod payment_method;
pub mod payout_attempt;
pub mod payouts;
pub mod process_tracker;
pub mod refund;
pub mod relay;
pub mod reverse_lookup;
pub mod role;
pub mod routing_algorithm;
pub mod subscription;
#[cfg(feature = "tokenization_v2")]
pub mod tokenization;
pub mod unified_translations;
pub mod user;
pub mod user_authentication_method;
pub mod user_key_store;
pub mod user_role;
mod utils;
