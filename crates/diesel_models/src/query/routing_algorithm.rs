#[cfg(feature = "postgres")]
use diesel::{ExpressionMethods, QueryDsl};
use error_stack::report;
#[cfg(feature = "postgres")]
use error_stack::ResultExt;
#[cfg(feature = "postgres")]
use time::PrimitiveDateTime;

#[cfg(feature = "postgres")]
use crate::query::generics::db_metrics::DatabaseOperation;
use crate::{
    backend::{schema::routing_algorithm::dsl, HasTable},
    enums,
    errors::DatabaseError,
    query::generics,
    routing_algorithm::{RoutingAlgorithm, RoutingProfileMetadata},
    DatabaseConnectionWithContext, StorageResult,
};

impl RoutingAlgorithm {
    pub async fn insert(self, conn: &DatabaseConnectionWithContext<'_>) -> StorageResult<Self> {
        generics::generic_insert(conn, self).await
    }

    pub async fn find_by_algorithm_id_merchant_id(
        conn: &DatabaseConnectionWithContext<'_>,
        algorithm_id: &common_utils::id_type::RoutingId,
        merchant_id: &common_utils::id_type::MerchantId,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::algorithm_id
                .eq(algorithm_id.to_owned())
                .and(dsl::merchant_id.eq(merchant_id.to_owned())),
        )
        .await
    }

    pub async fn find_by_algorithm_id_processor_merchant_id(
        conn: &DatabaseConnectionWithContext<'_>,
        algorithm_id: &common_utils::id_type::RoutingId,
        processor_merchant_id: &common_utils::id_type::MerchantId,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::algorithm_id
                .eq(algorithm_id.to_owned())
                .and(dsl::processor_merchant_id.eq(processor_merchant_id.to_owned())),
        )
        .await
    }

    pub async fn find_by_algorithm_id_profile_id(
        conn: &DatabaseConnectionWithContext<'_>,
        algorithm_id: &common_utils::id_type::RoutingId,
        profile_id: &common_utils::id_type::ProfileId,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::algorithm_id
                .eq(algorithm_id.to_owned())
                .and(dsl::profile_id.eq(profile_id.to_owned())),
        )
        .await
    }

    pub async fn find_metadata_by_algorithm_id_profile_id(
        conn: &DatabaseConnectionWithContext<'_>,
        algorithm_id: &common_utils::id_type::RoutingId,
        profile_id: &common_utils::id_type::ProfileId,
    ) -> StorageResult<RoutingProfileMetadata> {
        let predicate = dsl::algorithm_id
            .eq(algorithm_id.to_owned())
            .and(dsl::profile_id.eq(profile_id.to_owned()));
        #[cfg(feature = "mongodb")]
        if let Some(mongo) = conn.mongo() {
            return metadata_on_mongo(conn, mongo, &predicate, Some(1), None, false)
                .await?
                .into_iter()
                .next()
                .ok_or(report!(DatabaseError::NotFound));
        }
        #[cfg(feature = "postgres")]
        {
            let query = Self::table()
                .select((
                    dsl::profile_id,
                    dsl::algorithm_id,
                    dsl::name,
                    dsl::description,
                    dsl::kind,
                    dsl::created_at,
                    dsl::modified_at,
                    dsl::algorithm_for,
                ))
                .filter(predicate)
                .limit(1);
            conn.track_load::<Self, _, (
                common_utils::id_type::ProfileId,
                common_utils::id_type::RoutingId,
                String,
                Option<String>,
                enums::RoutingAlgorithmKind,
                PrimitiveDateTime,
                PrimitiveDateTime,
                enums::TransactionType,
            )>(DatabaseOperation::Filter, query)
                .await
                .change_context(DatabaseError::Others)?
                .into_iter()
                .next()
                .ok_or(report!(DatabaseError::NotFound))
                .map(
                    |(
                        profile_id,
                        algorithm_id,
                        name,
                        description,
                        kind,
                        created_at,
                        modified_at,
                        algorithm_for,
                    )| {
                        RoutingProfileMetadata {
                            profile_id,
                            algorithm_id,
                            name,
                            description,
                            kind,
                            created_at,
                            modified_at,
                            algorithm_for,
                        }
                    },
                )
        }
        #[cfg(not(feature = "postgres"))]
        Err(generics::no_postgres())
    }

    pub async fn list_metadata_by_profile_id(
        conn: &DatabaseConnectionWithContext<'_>,
        profile_id: &common_utils::id_type::ProfileId,
        limit: i64,
        offset: i64,
    ) -> StorageResult<Vec<RoutingProfileMetadata>> {
        let predicate = dsl::profile_id.eq(profile_id.to_owned());
        #[cfg(feature = "mongodb")]
        if let Some(mongo) = conn.mongo() {
            return metadata_on_mongo(conn, mongo, &predicate, Some(limit), Some(offset), true)
                .await;
        }
        #[cfg(feature = "postgres")]
        {
            let query = Self::table()
                .select((
                    dsl::algorithm_id,
                    dsl::profile_id,
                    dsl::name,
                    dsl::description,
                    dsl::kind,
                    dsl::created_at,
                    dsl::modified_at,
                    dsl::algorithm_for,
                ))
                .filter(predicate)
                // `algorithm_id` breaks ties on `modified_at`, which bulk-created rules share. Without
                // a total order the pages of one limit/offset walk overlap and leave rules unvisited.
                .order((dsl::modified_at.desc(), dsl::algorithm_id.asc()))
                .limit(limit)
                .offset(offset);
            Ok(conn
                .track_load::<Self, _, (
                    common_utils::id_type::RoutingId,
                    common_utils::id_type::ProfileId,
                    String,
                    Option<String>,
                    enums::RoutingAlgorithmKind,
                    PrimitiveDateTime,
                    PrimitiveDateTime,
                    enums::TransactionType,
                )>(DatabaseOperation::Filter, query)
                .await
                .change_context(DatabaseError::Others)?
                .into_iter()
                .map(
                    |(
                        algorithm_id,
                        profile_id,
                        name,
                        description,
                        kind,
                        created_at,
                        modified_at,
                        algorithm_for,
                    )| {
                        RoutingProfileMetadata {
                            algorithm_id,
                            name,
                            description,
                            kind,
                            created_at,
                            modified_at,
                            algorithm_for,
                            profile_id,
                        }
                    },
                )
                .collect())
        }
        #[cfg(not(feature = "postgres"))]
        Err(generics::no_postgres())
    }

    pub async fn list_metadata_by_merchant_id(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_id: &common_utils::id_type::MerchantId,
        limit: i64,
        offset: i64,
    ) -> StorageResult<Vec<RoutingProfileMetadata>> {
        let predicate =
            dsl::processor_merchant_id
                .eq(merchant_id.to_owned())
                .or(dsl::processor_merchant_id
                    .is_null()
                    .and(dsl::merchant_id.eq(merchant_id.to_owned())));
        #[cfg(feature = "mongodb")]
        if let Some(mongo) = conn.mongo() {
            return metadata_on_mongo(conn, mongo, &predicate, Some(limit), Some(offset), true)
                .await;
        }
        #[cfg(feature = "postgres")]
        {
            let query = Self::table()
                .select((
                    dsl::profile_id,
                    dsl::algorithm_id,
                    dsl::name,
                    dsl::description,
                    dsl::kind,
                    dsl::created_at,
                    dsl::modified_at,
                    dsl::algorithm_for,
                ))
                .filter(predicate)
                .limit(limit)
                .offset(offset)
                // `algorithm_id` breaks ties on `modified_at`, so the pages of one walk stay disjoint.
                .order((dsl::modified_at.desc(), dsl::algorithm_id.asc()));
            Ok(conn
                .track_load::<Self, _, (
                    common_utils::id_type::ProfileId,
                    common_utils::id_type::RoutingId,
                    String,
                    Option<String>,
                    enums::RoutingAlgorithmKind,
                    PrimitiveDateTime,
                    PrimitiveDateTime,
                    enums::TransactionType,
                )>(DatabaseOperation::Filter, query)
                .await
                .change_context(DatabaseError::Others)?
                .into_iter()
                .map(
                    |(
                        profile_id,
                        algorithm_id,
                        name,
                        description,
                        kind,
                        created_at,
                        modified_at,
                        algorithm_for,
                    )| {
                        RoutingProfileMetadata {
                            profile_id,
                            algorithm_id,
                            name,
                            description,
                            kind,
                            created_at,
                            modified_at,
                            algorithm_for,
                        }
                    },
                )
                .collect())
        }
        #[cfg(not(feature = "postgres"))]
        Err(generics::no_postgres())
    }

    pub async fn list_metadata_by_merchant_id_transaction_type(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_id: &common_utils::id_type::MerchantId,
        transaction_type: &enums::TransactionType,
        limit: i64,
        offset: i64,
    ) -> StorageResult<Vec<RoutingProfileMetadata>> {
        let predicate = dsl::processor_merchant_id
            .eq(merchant_id.to_owned())
            .or(dsl::processor_merchant_id
                .is_null()
                .and(dsl::merchant_id.eq(merchant_id.to_owned())))
            .and(dsl::algorithm_for.eq(transaction_type.to_owned()));
        #[cfg(feature = "mongodb")]
        if let Some(mongo) = conn.mongo() {
            return metadata_on_mongo(conn, mongo, &predicate, Some(limit), Some(offset), true)
                .await;
        }
        #[cfg(feature = "postgres")]
        {
            let query = Self::table()
                .select((
                    dsl::profile_id,
                    dsl::algorithm_id,
                    dsl::name,
                    dsl::description,
                    dsl::kind,
                    dsl::created_at,
                    dsl::modified_at,
                    dsl::algorithm_for,
                ))
                .filter(predicate)
                .limit(limit)
                .offset(offset)
                // `algorithm_id` breaks ties on `modified_at`, so the pages of one walk stay disjoint.
                .order((dsl::modified_at.desc(), dsl::algorithm_id.asc()));
            Ok(conn
                .track_load::<Self, _, (
                    common_utils::id_type::ProfileId,
                    common_utils::id_type::RoutingId,
                    String,
                    Option<String>,
                    enums::RoutingAlgorithmKind,
                    PrimitiveDateTime,
                    PrimitiveDateTime,
                    enums::TransactionType,
                )>(DatabaseOperation::Filter, query)
                .await
                .change_context(DatabaseError::Others)?
                .into_iter()
                .map(
                    |(
                        profile_id,
                        algorithm_id,
                        name,
                        description,
                        kind,
                        created_at,
                        modified_at,
                        algorithm_for,
                    )| {
                        RoutingProfileMetadata {
                            profile_id,
                            algorithm_id,
                            name,
                            description,
                            kind,
                            created_at,
                            modified_at,
                            algorithm_for,
                        }
                    },
                )
                .collect())
        }
        #[cfg(not(feature = "postgres"))]
        Err(generics::no_postgres())
    }

    /// Every rule id held by the given profiles, with the merchant that owns each profile —
    /// taken from here rather than `business_profile`, which is encrypted and needs the merchant
    /// to read. The kind rides along so callers can tell which rules a migration is expected to
    /// carry.
    ///
    /// The owner is `processor_merchant_id`, falling back to `merchant_id`. A rule written
    /// through a platform records the provider that made the call in `merchant_id` and the
    /// merchant the profile hangs off in `processor_merchant_id`; callers resolve the business
    /// profile under what this returns, and under the provider there is no such profile. The
    /// column is null on rules written before platform support, where the two are the same.
    pub async fn rule_ids_for_profiles(
        conn: &DatabaseConnectionWithContext<'_>,
        profile_ids: &[common_utils::id_type::ProfileId],
    ) -> StorageResult<
        Vec<(
            common_utils::id_type::ProfileId,
            common_utils::id_type::MerchantId,
            common_utils::id_type::RoutingId,
            enums::RoutingAlgorithmKind,
        )>,
    > {
        #[cfg(feature = "mongodb")]
        if let Some(mongo) = conn.mongo() {
            use crate::backend::{Ordering, Predicate};

            let rows: Vec<mongo_rows::RuleId> = crate::mongo::exec::filter(
                conn,
                mongo,
                "routing_algorithm",
                dsl::profile_id.eq_any(profile_ids.to_vec()).mongo_filter(),
                None,
                None,
                Some((dsl::profile_id.asc(), dsl::algorithm_id.asc()).mongo_sort()),
            )
            .await?;
            return Ok(rows
                .into_iter()
                .map(|row| {
                    (
                        row.profile_id,
                        row.processor_merchant_id.unwrap_or(row.merchant_id),
                        row.algorithm_id,
                        row.kind,
                    )
                })
                .collect());
        }
        #[cfg(feature = "postgres")]
        {
            let query = Self::table()
                .select((
                    dsl::profile_id,
                    dsl::processor_merchant_id,
                    dsl::merchant_id,
                    dsl::algorithm_id,
                    dsl::kind,
                ))
                .filter(dsl::profile_id.eq_any(profile_ids.to_vec()))
                .order((dsl::profile_id.asc(), dsl::algorithm_id.asc()));
            conn.track_load::<Self, _, (
                common_utils::id_type::ProfileId,
                Option<common_utils::id_type::MerchantId>,
                common_utils::id_type::MerchantId,
                common_utils::id_type::RoutingId,
                enums::RoutingAlgorithmKind,
            )>(DatabaseOperation::Filter, query)
                .await
                .change_context(DatabaseError::Others)
                .map(|rows| {
                    rows.into_iter()
                        .map(
                            |(
                                profile_id,
                                processor_merchant_id,
                                merchant_id,
                                algorithm_id,
                                kind,
                            )| {
                                (
                                    profile_id,
                                    processor_merchant_id.unwrap_or(merchant_id),
                                    algorithm_id,
                                    kind,
                                )
                            },
                        )
                        .collect()
                })
        }
        #[cfg(not(feature = "postgres"))]
        Err(generics::no_postgres())
    }

    /// A page of the profiles that hold routing rules. Grouped so the page is of profiles —
    /// paginating per rule would split one across pages. Ordered so paging is stable.
    pub async fn list_scope_page(
        conn: &DatabaseConnectionWithContext<'_>,
        limit: i64,
        offset: i64,
    ) -> StorageResult<
        Vec<(
            common_utils::id_type::ProfileId,
            common_utils::id_type::MerchantId,
        )>,
    > {
        #[cfg(feature = "mongodb")]
        if let Some(mongo) = conn.mongo() {
            let stages = vec![
                bson::doc! { "$group": {
                    "_id": { "merchant_id": "$merchant_id", "profile_id": "$profile_id" },
                } },
                bson::doc! { "$sort": { "_id.merchant_id": 1, "_id.profile_id": 1 } },
                bson::doc! { "$skip": offset },
                bson::doc! { "$limit": limit },
                bson::doc! { "$project": {
                    "_id": 0,
                    "profile_id": "$_id.profile_id",
                    "merchant_id": "$_id.merchant_id",
                } },
            ];
            return crate::mongo::exec::pipeline(conn, mongo, "routing_algorithm", stages)
                .await?
                .into_iter()
                .map(|document| {
                    crate::mongo::exec::decode_document::<mongo_rows::Scope>(document)
                        .map(|row| (row.profile_id, row.merchant_id))
                })
                .collect();
        }
        #[cfg(feature = "postgres")]
        {
            let query = Self::table()
                .group_by((dsl::merchant_id.pg(), dsl::profile_id.pg()))
                .select((dsl::profile_id.pg(), dsl::merchant_id.pg()))
                .order((dsl::merchant_id.pg().asc(), dsl::profile_id.pg().asc()))
                .limit(limit)
                .offset(offset);
            conn.track_load::<Self, _, (
                common_utils::id_type::ProfileId,
                common_utils::id_type::MerchantId,
            )>(DatabaseOperation::Filter, query)
                .await
                .change_context(DatabaseError::Others)
        }
        #[cfg(not(feature = "postgres"))]
        Err(generics::no_postgres())
    }
}

/// Routing metadata on MongoDB, in the order the Postgres queries use when `ordered`.
#[cfg(feature = "mongodb")]
async fn metadata_on_mongo(
    conn: &DatabaseConnectionWithContext<'_>,
    mongo: &crate::mongo::MongoConnection,
    predicate: &impl crate::backend::Predicate,
    limit: Option<i64>,
    offset: Option<i64>,
    ordered: bool,
) -> StorageResult<Vec<RoutingProfileMetadata>> {
    use crate::backend::Ordering;

    crate::mongo::exec::filter(
        conn,
        mongo,
        "routing_algorithm",
        predicate.mongo_filter(),
        limit,
        offset,
        ordered.then(|| (dsl::modified_at.desc(), dsl::algorithm_id.asc()).mongo_sort()),
    )
    .await
}

/// Rows of the routing scope queries on MongoDB.
#[cfg(feature = "mongodb")]
mod mongo_rows {
    use common_utils::id_type;

    use crate::enums;

    #[derive(router_derive::MongoDocument)]
    pub(super) struct RuleId {
        pub profile_id: id_type::ProfileId,
        pub processor_merchant_id: Option<id_type::MerchantId>,
        pub merchant_id: id_type::MerchantId,
        pub algorithm_id: id_type::RoutingId,
        pub kind: enums::RoutingAlgorithmKind,
    }

    #[derive(router_derive::MongoDocument)]
    pub(super) struct Scope {
        pub profile_id: id_type::ProfileId,
        pub merchant_id: id_type::MerchantId,
    }
}
