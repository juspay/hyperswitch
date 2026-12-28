#[cfg(feature = "postgres")]
use error_stack::ResultExt;

use super::generics;
#[cfg(feature = "v1")]
use crate::backend::schema::payment_intent::dsl;
#[cfg(feature = "v2")]
use crate::backend::schema_v2::payment_intent::dsl;
#[cfg(feature = "kv_store")]
use crate::kv;
use crate::{
    backend::HasTable,
    errors,
    payment_intent::{self, PaymentIntent, PaymentIntentNew},
    DatabaseConnectionWithContext, StorageResult,
};
#[cfg(feature = "v1")]
use crate::{
    backend::{BoxedOrder, BoxedPred},
    payment_attempt::PaymentAttempt,
};

impl PaymentIntentNew {
    pub async fn insert(
        self,
        conn: &DatabaseConnectionWithContext<'_>,
    ) -> StorageResult<PaymentIntent> {
        Box::pin(generics::generic_insert(conn, self)).await
    }

    #[cfg(feature = "kv_store")]
    pub async fn generate_drainer_insert_query(
        self,
        conn: &mut DatabaseConnectionWithContext<'_>,
    ) -> StorageResult<kv::SerializableQuery> {
        kv::generate_insert_query(conn, self)
            .await
            .attach_printable("Failed to generate insert query for payment intent")
    }
}

impl PaymentIntent {
    #[cfg(feature = "v2")]
    pub async fn update(
        self,
        conn: &DatabaseConnectionWithContext<'_>,
        payment_intent_update: payment_intent::PaymentIntentUpdateInternal,
    ) -> StorageResult<Self> {
        match Box::pin(generics::generic_update_by_id::<
            <Self as HasTable>::Table,
            _,
            _,
            _,
        >(conn, self.id.to_owned(), payment_intent_update))
        .await
        {
            Err(error) => match error.current_context() {
                errors::DatabaseError::NoFieldsToUpdate => Ok(self),
                _ => Err(error),
            },
            Ok(payment_intent) => Ok(payment_intent),
        }
    }

    #[cfg(feature = "v2")]
    pub async fn find_by_global_id(
        conn: &DatabaseConnectionWithContext<'_>,
        id: &common_utils::id_type::GlobalPaymentId,
    ) -> StorageResult<Self> {
        generics::generic_find_by_id::<<Self as HasTable>::Table, _, _>(conn, id.to_owned()).await
    }

    #[cfg(feature = "v1")]
    pub async fn update(
        self,
        conn: &DatabaseConnectionWithContext<'_>,
        payment_intent: payment_intent::PaymentIntentUpdate,
    ) -> StorageResult<Self> {
        match Box::pin(generics::generic_update_with_unique_predicate_get_result::<
            <Self as HasTable>::Table,
            _,
            _,
            _,
        >(
            conn,
            // merchant_id is the row's own, so it narrows nothing for this payment; with
            // payment_id it is the unique key, so the update can touch only this row.
            dsl::payment_id
                .eq(self.payment_id.to_owned())
                .and(dsl::processor_merchant_id.eq(self.processor_merchant_id.to_owned()))
                .and(dsl::merchant_id.eq(self.merchant_id.to_owned())),
            payment_intent::PaymentIntentUpdateInternal::from(payment_intent),
        ))
        .await
        {
            Err(error) => match error.current_context() {
                errors::DatabaseError::NoFieldsToUpdate => Ok(self),
                _ => Err(error),
            },
            result => result,
        }
    }

    #[cfg(feature = "v2")]
    pub async fn find_by_merchant_reference_id_merchant_id(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_reference_id: &str,
        merchant_id: &common_utils::id_type::MerchantId,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::merchant_id
                .eq(merchant_id.to_owned())
                .and(dsl::merchant_reference_id.eq(merchant_reference_id.to_owned())),
        )
        .await
    }

    // This query should be removed in the future because direct queries to the intent table without an intent ID are not allowed.
    // In an active-active setup, a lookup table should be implemented, and the merchant reference ID will serve as the idempotency key.
    #[cfg(feature = "v2")]
    pub async fn find_by_merchant_reference_id_profile_id(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_reference_id: &common_utils::id_type::PaymentReferenceId,
        profile_id: &common_utils::id_type::ProfileId,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::profile_id
                .eq(profile_id.to_owned())
                .and(dsl::merchant_reference_id.eq(merchant_reference_id.to_owned())),
        )
        .await
    }

    #[cfg(feature = "v1")]
    pub async fn find_by_payment_id_processor_merchant_id(
        conn: &DatabaseConnectionWithContext<'_>,
        payment_id: &common_utils::id_type::PaymentId,
        processor_merchant_id: &common_utils::id_type::MerchantId,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::processor_merchant_id
                .eq(processor_merchant_id.to_owned())
                .and(dsl::payment_id.eq(payment_id.to_owned())),
        )
        .await
    }

    #[cfg(feature = "v1")]
    pub async fn find_by_payment_id_processor_merchant_id_profile_id(
        conn: &DatabaseConnectionWithContext<'_>,
        payment_id: &common_utils::id_type::PaymentId,
        processor_merchant_id: &common_utils::id_type::MerchantId,
        profile_id: &common_utils::id_type::ProfileId,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::processor_merchant_id
                .eq(processor_merchant_id.to_owned())
                .and(dsl::payment_id.eq(payment_id.to_owned()))
                .and(dsl::profile_id.eq(profile_id.to_owned())),
        )
        .await
    }

    #[cfg(feature = "v2")]
    pub async fn find_optional_by_merchant_reference_id_merchant_id(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_reference_id: &str,
        merchant_id: &common_utils::id_type::MerchantId,
    ) -> StorageResult<Option<Self>> {
        generics::generic_find_one_optional::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::merchant_id
                .eq(merchant_id.to_owned())
                .and(dsl::merchant_reference_id.eq(merchant_reference_id.to_owned())),
        )
        .await
    }

    #[cfg(feature = "v1")]
    pub async fn find_optional_by_payment_id_processor_merchant_id(
        conn: &DatabaseConnectionWithContext<'_>,
        payment_id: &common_utils::id_type::PaymentId,
        processor_merchant_id: &common_utils::id_type::MerchantId,
    ) -> StorageResult<Option<Self>> {
        generics::generic_find_one_optional::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::processor_merchant_id
                .eq(processor_merchant_id.to_owned())
                .and(dsl::payment_id.eq(payment_id.to_owned())),
        )
        .await
    }
}

#[cfg(feature = "v1")]
impl payment_intent::PaymentIntentUpdate {
    #[cfg(feature = "kv_store")]
    pub async fn generate_drainer_update_query(
        self,
        conn: &mut DatabaseConnectionWithContext<'_>,
        payment_id: common_utils::id_type::PaymentId,
        processor_merchant_id: Option<common_utils::id_type::MerchantId>,
    ) -> StorageResult<kv::SerializableQuery> {
        kv::generate_update_query_with_predicate::<<PaymentIntent as HasTable>::Table, _, _>(
            conn,
            dsl::payment_id
                .eq(payment_id)
                .and(dsl::processor_merchant_id.eq(processor_merchant_id)),
            payment_intent::PaymentIntentUpdateInternal::from(self),
        )
        .await
        .attach_printable("Failed to generate update query for payment intent")
    }
}

#[cfg(feature = "v2")]
impl payment_intent::PaymentIntentUpdateInternal {
    #[cfg(feature = "kv_store")]
    pub async fn generate_drainer_update_query(
        self,
        conn: &mut DatabaseConnectionWithContext<'_>,
        id: common_utils::id_type::GlobalPaymentId,
    ) -> StorageResult<kv::SerializableQuery> {
        kv::generate_update_query_by_id::<<PaymentIntent as HasTable>::Table, _, _>(conn, id, self)
            .await
            .attach_printable("Failed to generate update query for payment intent")
    }
}

#[cfg(feature = "v1")]
impl_list_queries!(PaymentIntent, "payment_intent");

/// The payments list's join of intents to their active attempts.
#[cfg(feature = "v1")]
impl PaymentIntent {
    /// Intents matching `predicate` with their active attempt matching `attempt_predicate`, in
    /// `order`, one page at a time: one row per joined pair, as an inner join gives.
    pub async fn filter_with_active_attempts(
        conn: &DatabaseConnectionWithContext<'_>,
        predicate: BoxedPred<<Self as HasTable>::Table>,
        attempt_predicate: BoxedPred<<PaymentAttempt as HasTable>::Table>,
        order: Option<BoxedOrder<<Self as HasTable>::Table>>,
        limit: Option<i64>,
        offset: Option<i64>,
    ) -> StorageResult<Vec<(Self, PaymentAttempt)>> {
        #[cfg(feature = "mongodb")]
        if let Some(mongo) = conn.mongo() {
            use crate::{backend::Ordering, mongo::exec};

            let order = order
                .map(|order| order.mongo_sort())
                .transpose()
                .map_err(others)?
                .unwrap_or_default();
            let mut stages = vec![bson::doc! { "$match": predicate_filter(&predicate)? }];
            // The order is on intent columns only, so sorting before the join gives the joined
            // rows in that order: `$lookup` and `$unwind` keep the order of their input.
            stages.extend(exec::sort_stages(&order));
            stages.extend(active_attempt_join(&attempt_predicate)?);
            let rank_fields = exec::sort_rank_fields(&order);
            if !rank_fields.is_empty() {
                // An exclusion `$project`, not `$unset`: Amazon DocumentDB 5.0 has no `$unset` stage.
                let excluded: bson::Document = rank_fields
                    .into_iter()
                    .map(|field| (field, bson::Bson::Int32(0)))
                    .collect();
                stages.push(bson::doc! { "$project": excluded });
            }
            if let Some(offset) = offset {
                stages.push(bson::doc! { "$skip": offset });
            }
            if let Some(limit) = limit {
                stages.push(bson::doc! { "$limit": limit });
            }
            return exec::pipeline(conn, mongo, "payment_intent", stages)
                .await?
                .into_iter()
                .map(|mut intent| {
                    let attempt = match intent.remove("_attempt") {
                        Some(bson::Bson::Document(attempt)) => attempt,
                        other => {
                            return Err(others(format!(
                                "joined attempt is not a document: {other:?}"
                            )))
                        }
                    };
                    Ok((
                        exec::decode_document(intent)?,
                        exec::decode_document(attempt)?,
                    ))
                })
                .collect();
        }
        #[cfg(feature = "postgres")]
        {
            use diesel::QueryDsl;

            use crate::backend::{Ordering, Predicate};

            let mut query = crate::list::into_boxed_list(
                active_attempt_join_pg()
                    .filter(predicate.on::<ActiveAttemptJoin>().into_pg())
                    .filter(attempt_predicate.on::<ActiveAttemptJoin>().into_pg()),
            );
            if let Some(order) = order {
                query = query.order(order.on::<ActiveAttemptJoin>().into_pg());
            }
            if let Some(limit) = limit {
                query = query.limit(limit);
            }
            if let Some(offset) = offset {
                query = query.offset(offset);
            }
            conn.track_get_results::<<Self as HasTable>::Table, _, (Self, PaymentAttempt)>(
                generics::db_metrics::DatabaseOperation::Filter,
                query,
            )
            .await
            .map_err(error_stack::Report::from)
            .change_context(errors::DatabaseError::Others)
            .attach_printable("Error filtering payment records")
        }
        #[cfg(not(feature = "postgres"))]
        Err(generics::no_postgres())
    }

    /// The active attempt ids of the intents matching `predicate`, newest first.
    pub async fn active_attempt_ids(
        conn: &DatabaseConnectionWithContext<'_>,
        predicate: BoxedPred<<Self as HasTable>::Table>,
    ) -> StorageResult<Vec<String>> {
        #[cfg(feature = "mongodb")]
        if let Some(mongo) = conn.mongo() {
            use crate::backend::{Ordering, Predicate};

            #[derive(router_derive::MongoDocument)]
            struct ActiveAttemptId {
                active_attempt_id: String,
            }

            let rows: Vec<ActiveAttemptId> = crate::mongo::exec::filter(
                conn,
                mongo,
                "payment_intent",
                predicate.mongo_filter(),
                None,
                None,
                Some(dsl::created_at.desc().mongo_sort()),
            )
            .await?;
            return Ok(rows.into_iter().map(|row| row.active_attempt_id).collect());
        }
        #[cfg(feature = "postgres")]
        {
            use diesel::{ExpressionMethods, QueryDsl};

            use crate::backend::Predicate;

            let query = crate::list::into_boxed_list(
                <Self as HasTable>::table()
                    .select(crate::schema::payment_intent::active_attempt_id)
                    .filter(predicate.into_pg())
                    .order(crate::schema::payment_intent::created_at.desc()),
            );
            conn.track_get_results::<<Self as HasTable>::Table, _, String>(
                generics::db_metrics::DatabaseOperation::Filter,
                query,
            )
            .await
            .map_err(error_stack::Report::from)
            .change_context(errors::DatabaseError::Others)
            .attach_printable("Error filtering payment records")
        }
        #[cfg(not(feature = "postgres"))]
        Err(generics::no_postgres())
    }

    /// How many rows `filter_with_active_attempts` would give without a page.
    pub async fn count_with_active_attempts(
        conn: &DatabaseConnectionWithContext<'_>,
        predicate: BoxedPred<<Self as HasTable>::Table>,
        attempt_predicate: BoxedPred<<PaymentAttempt as HasTable>::Table>,
    ) -> StorageResult<i64> {
        #[cfg(feature = "mongodb")]
        if let Some(mongo) = conn.mongo() {
            let mut stages = vec![bson::doc! { "$match": predicate_filter(&predicate)? }];
            stages.extend(active_attempt_join(&attempt_predicate)?);
            stages.push(bson::doc! { "$count": "count" });
            let counted =
                crate::mongo::exec::pipeline(conn, mongo, "payment_intent", stages).await?;
            // `$count` gives no document at all when nothing matches.
            return match counted.first() {
                None => Ok(0),
                Some(document) => match document.get("count") {
                    Some(bson::Bson::Int32(count)) => Ok(i64::from(*count)),
                    Some(bson::Bson::Int64(count)) => Ok(*count),
                    other => Err(others(format!("unexpected count: {other:?}"))),
                },
            };
        }
        #[cfg(feature = "postgres")]
        {
            use diesel::QueryDsl;

            use crate::backend::Predicate;

            let query = crate::list::into_boxed_list(
                active_attempt_join_pg()
                    .count()
                    .filter(predicate.on::<ActiveAttemptJoin>().into_pg())
                    .filter(attempt_predicate.on::<ActiveAttemptJoin>().into_pg()),
            );
            conn.track_get_result::<<Self as HasTable>::Table, _, i64>(
                generics::db_metrics::DatabaseOperation::Count,
                query,
            )
            .await
            .map_err(error_stack::Report::from)
            .change_context(errors::DatabaseError::Others)
            .attach_printable("Error counting payment records")
        }
        #[cfg(not(feature = "postgres"))]
        Err(generics::no_postgres())
    }
}

/// `payment_intent INNER JOIN payment_attempt ON attempt_id = active_attempt_id`.
#[cfg(all(feature = "v1", feature = "postgres"))]
type ActiveAttemptJoin = diesel::dsl::InnerJoinQuerySource<
    crate::schema::payment_intent::table,
    crate::schema::payment_attempt::table,
    diesel::dsl::Eq<
        crate::schema::payment_attempt::attempt_id,
        crate::schema::payment_intent::active_attempt_id,
    >,
>;

#[cfg(all(feature = "v1", feature = "postgres"))]
fn active_attempt_join_pg() -> diesel::dsl::InnerJoin<
    crate::schema::payment_intent::table,
    diesel::dsl::On<
        crate::schema::payment_attempt::table,
        diesel::dsl::Eq<
            crate::schema::payment_attempt::attempt_id,
            crate::schema::payment_intent::active_attempt_id,
        >,
    >,
> {
    use diesel::{ExpressionMethods, JoinOnDsl, QueryDsl};

    use crate::schema::{payment_attempt, payment_intent};

    payment_intent::table.inner_join(
        payment_attempt::table
            .on(payment_attempt::attempt_id.eq(payment_intent::active_attempt_id)),
    )
}

/// `INNER JOIN payment_attempt ON attempt_id = active_attempt_id`, keeping the attempts that
/// match `attempt_predicate`, as `_attempt`.
#[cfg(all(feature = "v1", feature = "mongodb"))]
fn active_attempt_join(
    attempt_predicate: &BoxedPred<<PaymentAttempt as HasTable>::Table>,
) -> StorageResult<Vec<bson::Document>> {
    Ok(crate::mongo::exec::inner_join(
        "payment_attempt",
        "active_attempt_id",
        "attempt_id",
        "_attempt",
        predicate_filter(attempt_predicate)?,
    ))
}

#[cfg(all(feature = "v1", feature = "mongodb"))]
fn predicate_filter(predicate: &impl crate::backend::Predicate) -> StorageResult<bson::Document> {
    predicate.mongo_filter().map_err(others)
}

#[cfg(all(feature = "v1", feature = "mongodb"))]
fn others(message: impl std::fmt::Display) -> error_stack::Report<errors::DatabaseError> {
    error_stack::report!(errors::DatabaseError::Others).attach_printable(message.to_string())
}

impl_grouped_count!(PaymentIntent, "payment_intent", dsl::status, status: common_enums::IntentStatus);
