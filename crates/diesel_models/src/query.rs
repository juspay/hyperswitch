/// `count_grouped` for a table whose dashboards count rows per value of one column:
/// `SELECT column, COUNT(*) … WHERE predicate GROUP BY column` on Postgres, a `$group` on
/// MongoDB. Takes the backend column, its name as a field and the column's Rust type.
macro_rules! impl_grouped_count {
    ($row:ty, $table:literal, $column:path, $field:ident: $value:ty) => {
        impl $row {
            /// Rows matching `predicate`, counted per value of the column.
            pub async fn count_grouped(
                conn: &$crate::DatabaseConnectionWithContext<'_>,
                predicate: $crate::backend::BoxedPred<<Self as $crate::backend::HasTable>::Table>,
            ) -> $crate::StorageResult<Vec<($value, i64)>> {
                #[cfg(feature = "postgres")]
                use diesel::QueryDsl;
                #[cfg(feature = "postgres")]
                use error_stack::ResultExt;
                #[cfg(feature = "postgres")]
                use $crate::backend::HasTable;
                use $crate::backend::Predicate;

                #[cfg(feature = "mongodb")]
                if let Some(mongo) = conn.mongo() {
                    #[derive(router_derive::MongoDocument)]
                    struct Group {
                        $field: $value,
                        count: i64,
                    }

                    let filter = predicate.mongo_filter().map_err(|error| {
                        error_stack::report!($crate::errors::DatabaseError::Others)
                            .attach_printable(error)
                    })?;
                    let field = stringify!($field);
                    let stages = vec![
                        bson::doc! { "$match": filter },
                        bson::doc! { "$group": {
                            "_id": format!("${field}"),
                            "count": { "$sum": 1_i64 },
                        } },
                        bson::doc! { "$project": { "_id": 0, field: "$_id", "count": 1 } },
                    ];
                    return $crate::mongo::exec::pipeline(conn, mongo, $table, stages)
                        .await?
                        .into_iter()
                        .map(|document| {
                            $crate::mongo::exec::decode_document::<Group>(document)
                                .map(|group| (group.$field, group.count))
                        })
                        .collect();
                }
                #[cfg(feature = "postgres")]
                {
                    let query = $crate::list::into_boxed_list(
                        <Self as HasTable>::table()
                            .group_by($column.pg())
                            .select(($column.pg(), diesel::dsl::count_star())),
                    )
                    .filter(predicate.into_pg());
                    conn.track_get_results::<<Self as HasTable>::Table, _, ($value, i64)>(
                        $crate::query::generics::db_metrics::DatabaseOperation::Count,
                        query,
                    )
                    .await
                    .map_err(error_stack::Report::from)
                    .change_context($crate::errors::DatabaseError::Others)
                    .attach_printable(concat!(
                        "Error counting ",
                        $table,
                        " records per value"
                    ))
                }
                #[cfg(not(feature = "postgres"))]
                Err($crate::query::generics::no_postgres())
            }
        }
    };
}

/// `filter_ordered` and `count_matching` for a table whose list queries take a condition built
/// at run time. They run on Postgres and MongoDB, and keep the SQL a boxed diesel list query
/// had. Written per table rather than through `generics::generic_filter`, whose bounds take
/// rustc many minutes to prove for wide tables such as `payment_intent`.
macro_rules! impl_list_queries {
    ($row:ty, $table:literal) => {
        impl $row {
            /// The rows matching `predicate` in `order`, one page at a time.
            #[cfg(feature = "postgres")]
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

            /// The rows matching `predicate` in `order`, one page at a time.
            #[cfg(not(feature = "postgres"))]
            pub async fn filter_ordered<O: $crate::backend::Ordering>(
                conn: &$crate::DatabaseConnectionWithContext<'_>,
                predicate: $crate::backend::BoxedPred<<Self as $crate::backend::HasTable>::Table>,
                order: O,
                limit: Option<i64>,
                offset: Option<i64>,
            ) -> $crate::StorageResult<Vec<Self>> {
                use $crate::backend::Predicate;

                $crate::mongo::exec::filter(
                    conn,
                    $crate::query::generics::mongo(conn),
                    $table,
                    predicate.mongo_filter(),
                    limit,
                    offset,
                    Some(order.mongo_sort()),
                )
                .await
            }

            /// How many rows match `predicate`.
            pub async fn count_matching(
                conn: &$crate::DatabaseConnectionWithContext<'_>,
                predicate: $crate::backend::BoxedPred<<Self as $crate::backend::HasTable>::Table>,
            ) -> $crate::StorageResult<usize> {
                $crate::query::generics::generic_count::<
                    <Self as $crate::backend::HasTable>::Table,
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
#[cfg(feature = "postgres")]
mod utils;
