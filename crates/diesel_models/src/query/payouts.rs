#[cfg(feature = "postgres")]
use diesel::{ExpressionMethods, JoinOnDsl, NullableExpressionMethods, QueryDsl};
use error_stack::{report, ResultExt};

use super::generics;
#[cfg(feature = "kv_store")]
use crate::kv;
#[cfg(feature = "postgres")]
use crate::query::generics::db_metrics;
use crate::{
    backend::{
        schema::{payout_attempt, payouts::dsl},
        HasTable,
    },
    enums, errors,
    payouts::{Payouts, PayoutsNew, PayoutsUpdate, PayoutsUpdateInternal},
    DatabaseConnectionWithContext, StorageResult,
};

impl PayoutsNew {
    pub async fn insert(self, conn: &DatabaseConnectionWithContext<'_>) -> StorageResult<Payouts> {
        generics::generic_insert(conn, self).await
    }

    #[cfg(feature = "kv_store")]
    pub async fn generate_drainer_insert_query(
        self,
        conn: &mut DatabaseConnectionWithContext<'_>,
    ) -> StorageResult<kv::SerializableQuery> {
        kv::generate_insert_query(conn, self)
            .await
            .attach_printable("Failed to generate insert query for payouts")
    }
}
impl Payouts {
    pub async fn update(
        self,
        conn: &DatabaseConnectionWithContext<'_>,
        payout_update: PayoutsUpdate,
    ) -> StorageResult<Self> {
        match generics::generic_update_with_results::<<Self as HasTable>::Table, _, _, _>(
            conn,
            dsl::payout_id
                .eq(self.payout_id.to_owned())
                .and(dsl::merchant_id.eq(self.merchant_id.to_owned())),
            PayoutsUpdateInternal::from(payout_update),
        )
        .await
        {
            Err(error) => match error.current_context() {
                errors::DatabaseError::NoFieldsToUpdate => Ok(self),
                _ => Err(error),
            },
            Ok(mut payouts) => payouts
                .pop()
                .ok_or(error_stack::report!(errors::DatabaseError::NotFound)),
        }
    }

    pub async fn find_by_merchant_id_payout_id(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_id: &common_utils::id_type::MerchantId,
        payout_id: &common_utils::id_type::PayoutId,
    ) -> StorageResult<Self> {
        generics::generic_find_one::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::merchant_id
                .eq(merchant_id.to_owned())
                .and(dsl::payout_id.eq(payout_id.to_owned())),
        )
        .await
    }

    pub async fn update_by_merchant_id_payout_id(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_id: &common_utils::id_type::MerchantId,
        payout_id: &common_utils::id_type::PayoutId,
        payout: PayoutsUpdate,
    ) -> StorageResult<Self> {
        generics::generic_update_with_results::<<Self as HasTable>::Table, _, _, _>(
            conn,
            dsl::merchant_id
                .eq(merchant_id.to_owned())
                .and(dsl::payout_id.eq(payout_id.to_owned())),
            PayoutsUpdateInternal::from(payout),
        )
        .await?
        .first()
        .cloned()
        .ok_or_else(|| {
            report!(errors::DatabaseError::NotFound).attach_printable("Error while updating payout")
        })
    }

    pub async fn find_optional_by_merchant_id_payout_id(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_id: &common_utils::id_type::MerchantId,
        payout_id: &common_utils::id_type::PayoutId,
    ) -> StorageResult<Option<Self>> {
        generics::generic_find_one_optional::<<Self as HasTable>::Table, _, _>(
            conn,
            dsl::merchant_id
                .eq(merchant_id.to_owned())
                .and(dsl::payout_id.eq(payout_id.to_owned())),
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn get_total_count_of_payouts(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_id: &common_utils::id_type::MerchantId,
        active_payout_ids: &[common_utils::id_type::PayoutId],
        profile_id_list: Option<Vec<common_utils::id_type::ProfileId>>,
        connector: Option<Vec<String>>,
        currency: Option<Vec<enums::Currency>>,
        status: Option<Vec<enums::PayoutStatus>>,
        payout_type: Option<Vec<enums::PayoutType>>,
    ) -> StorageResult<i64> {
        #[cfg(feature = "mongodb")]
        if let Some(mongo) = conn.mongo() {
            use crate::backend::Predicate;

            let mut predicate: crate::backend::BoxedPred<<Self as HasTable>::Table> =
                dsl::merchant_id
                    .eq(merchant_id.to_owned())
                    .and(dsl::payout_id.eq_any(active_payout_ids.to_vec()))
                    .boxed();
            if let Some(currency) = currency {
                predicate = predicate
                    .and(dsl::destination_currency.eq_any(currency))
                    .boxed();
            }
            if let Some(status) = status {
                predicate = predicate.and(dsl::status.eq_any(status)).boxed();
            }
            if let Some(payout_type) = payout_type {
                predicate = predicate.and(dsl::payout_type.eq_any(payout_type)).boxed();
            }
            if let Some(profile_id_list) = profile_id_list {
                predicate = predicate
                    .and(dsl::profile_id.eq_any(profile_id_list))
                    .boxed();
            }
            let attempt_filter = match connector {
                Some(connector) => payout_attempt::dsl::connector
                    .eq_any(connector)
                    .mongo_filter(),
                None => Ok(bson::Document::new()),
            };
            // The inner join counts a payout once per attempt, as Postgres does.
            let stages = vec![
                bson::doc! { "$match": mongo_filter(predicate.mongo_filter())? },
                attempts_lookup(mongo_filter(attempt_filter)?, Some(bson::doc! { "_id": 1 })),
                bson::doc! { "$unwind": "$_attempt" },
                bson::doc! { "$count": "count" },
            ];
            let documents = crate::mongo::exec::pipeline(conn, mongo, "payouts", stages).await?;
            return match documents.first().and_then(|document| document.get("count")) {
                None => Ok(0),
                Some(bson::Bson::Int32(count)) => Ok(i64::from(*count)),
                Some(bson::Bson::Int64(count)) => Ok(*count),
                Some(other) => Err(report!(errors::DatabaseError::Others))
                    .attach_printable(format!("payout count is not an integer: {other}")),
            };
        }
        #[cfg(feature = "postgres")]
        {
            let mut filter = crate::list::into_boxed_list(
                <Self as HasTable>::table()
                    .inner_join(
                        payout_attempt::table
                            .on(payout_attempt::dsl::payout_id.pg().eq(dsl::payout_id.pg())),
                    )
                    .count()
                    .filter(dsl::merchant_id.eq(merchant_id.to_owned()))
                    .filter(dsl::payout_id.eq_any(active_payout_ids.to_vec())),
            );

            if let Some(connector) = connector {
                filter = filter.filter(payout_attempt::dsl::connector.eq_any(connector));
            }
            if let Some(currency) = currency {
                filter = filter.filter(dsl::destination_currency.eq_any(currency));
            }
            if let Some(status) = status {
                filter = filter.filter(dsl::status.eq_any(status));
            }
            if let Some(payout_type) = payout_type {
                filter = filter.filter(dsl::payout_type.eq_any(payout_type));
            }
            if let Some(profile_id_list) = profile_id_list {
                filter = filter.filter(dsl::profile_id.eq_any(profile_id_list));
            }

            conn.track_get_result::<<Self as HasTable>::Table, _, i64>(
                db_metrics::DatabaseOperation::Filter,
                filter,
            )
            .await
            .change_context(errors::DatabaseError::Others)
            .attach_printable("Error filtering count of payouts")
        }
        #[cfg(not(feature = "postgres"))]
        Err(generics::no_postgres())
    }
}

impl PayoutsUpdate {
    #[cfg(feature = "kv_store")]
    pub async fn generate_drainer_update_query(
        self,
        conn: &mut DatabaseConnectionWithContext<'_>,
        payout_id: common_utils::id_type::PayoutId,
        merchant_id: common_utils::id_type::MerchantId,
    ) -> StorageResult<kv::SerializableQuery> {
        kv::generate_update_query_with_predicate::<<Payouts as HasTable>::Table, _, _>(
            conn,
            dsl::payout_id
                .eq(payout_id)
                .and(dsl::merchant_id.eq(merchant_id)),
            PayoutsUpdateInternal::from(self),
        )
        .await
        .attach_printable("Failed to generate update query for payouts")
    }
}

impl_list_queries!(Payouts, "payouts");

#[cfg(feature = "v1")]
impl Payouts {
    /// The payout ids of the join of payouts, their attempts and their customer: a payout
    /// appears once per attempt, only with a customer of `merchant_id`, newest first.
    pub async fn active_payout_ids(
        conn: &DatabaseConnectionWithContext<'_>,
        predicate: crate::backend::BoxedPred<<Self as HasTable>::Table>,
        merchant_id: &common_utils::id_type::MerchantId,
    ) -> StorageResult<Vec<String>> {
        #[cfg(feature = "mongodb")]
        if let Some(mongo) = conn.mongo() {
            let id_only = bson::doc! { "_id": 1 };
            let mut stages = payouts_with_customer(predicate, merchant_id, Some(id_only.clone()))?;
            stages.extend([
                attempts_lookup(bson::Document::new(), Some(id_only)),
                bson::doc! { "$unwind": "$_attempt" },
                bson::doc! { "$project": { "_id": 0, "payout_id": 1 } },
            ]);
            return crate::mongo::exec::pipeline(conn, mongo, "payouts", stages)
                .await?
                .into_iter()
                .map(|document| {
                    document
                        .get_str("payout_id")
                        .map(ToOwned::to_owned)
                        .map_err(|error| {
                            report!(errors::DatabaseError::Others)
                                .attach_printable(error.to_string())
                        })
                })
                .collect();
        }
        #[cfg(feature = "postgres")]
        {
            use crate::{
                backend::Predicate,
                schema::{customers, payout_attempt as poa, payouts as po},
            };

            let query = crate::list::into_boxed_list(
                po::table
                    .inner_join(poa::table.on(poa::payout_id.eq(po::payout_id)))
                    .left_join(
                        customers::table.on(customers::customer_id.nullable().eq(po::customer_id)),
                    )
                    .select(po::payout_id)
                    .filter(customers::merchant_id.eq(merchant_id.to_owned()))
                    .filter(predicate.on::<ActivePayoutIdsJoin>().into_pg())
                    .order(po::created_at.desc()),
            );
            conn.track_get_results::<<Self as HasTable>::Table, _, String>(
                db_metrics::DatabaseOperation::Filter,
                query,
            )
            .await
            .map_err(error_stack::Report::from)
            .change_context(errors::DatabaseError::Others)
            .attach_printable("Error filtering payout records")
        }
        #[cfg(not(feature = "postgres"))]
        Err(generics::no_postgres())
    }

    /// The join of payouts, their attempts, their customer and their address: one row per
    /// attempt matching `attempt_predicate`, only with a customer of `merchant_id`, newest payout
    /// first, paged after the join.
    pub async fn filter_with_attempts(
        conn: &DatabaseConnectionWithContext<'_>,
        predicate: crate::backend::BoxedPred<<Self as HasTable>::Table>,
        attempt_predicate: Option<
            crate::backend::BoxedPred<<crate::payout_attempt::PayoutAttempt as HasTable>::Table>,
        >,
        merchant_id: &common_utils::id_type::MerchantId,
        limit: Option<i64>,
        offset: Option<i64>,
    ) -> StorageResult<
        Vec<(
            Self,
            crate::payout_attempt::PayoutAttempt,
            Option<crate::customers::Customer>,
            Option<crate::address::Address>,
        )>,
    > {
        #[cfg(feature = "mongodb")]
        if let Some(mongo) = conn.mongo() {
            use crate::{backend::Predicate, mongo::exec::decode_document};

            let mut stages = payouts_with_customer(predicate, merchant_id, None)?;
            stages.extend([
                attempts_lookup(
                    match attempt_predicate {
                        Some(predicate) => mongo_filter(predicate.mongo_filter())?,
                        None => bson::Document::new(),
                    },
                    None,
                ),
                bson::doc! { "$unwind": "$_attempt" },
                bson::doc! { "$lookup": {
                    "from": "address",
                    "localField": "address_id",
                    "foreignField": "address_id",
                    "as": "_address",
                } },
                bson::doc! { "$unwind": { "path": "$_address", "preserveNullAndEmptyArrays": true } },
            ]);
            if let Some(offset) = offset {
                stages.push(bson::doc! { "$skip": offset });
            }
            if let Some(limit) = limit {
                stages.push(bson::doc! { "$limit": limit });
            }
            return crate::mongo::exec::pipeline(conn, mongo, "payouts", stages)
                .await?
                .into_iter()
                .map(|mut payout| {
                    let mut joined = |name: &str| match payout.remove(name) {
                        Some(bson::Bson::Document(document)) => Ok(Some(document)),
                        None | Some(bson::Bson::Null) => Ok(None),
                        Some(other) => Err(report!(errors::DatabaseError::Others)
                            .attach_printable(format!(
                                "joined `{name}` is not a document: {other}"
                            ))),
                    };
                    let attempt = joined("_attempt")?.ok_or_else(|| {
                        report!(errors::DatabaseError::Others)
                            .attach_printable("payout without attempt")
                    })?;
                    let customer = joined("_customer")?;
                    let address = joined("_address")?;
                    Ok((
                        decode_document(payout)?,
                        decode_document(attempt)?,
                        customer.map(decode_document).transpose()?,
                        address.map(decode_document).transpose()?,
                    ))
                })
                .collect();
        }
        #[cfg(feature = "postgres")]
        {
            use crate::{
                backend::Predicate,
                schema::{address, customers, payout_attempt as poa, payouts as po},
            };

            let mut query = crate::list::into_boxed_list(
                po::table
                    .inner_join(poa::table.on(poa::payout_id.eq(po::payout_id)))
                    .left_join(
                        customers::table.on(customers::customer_id.nullable().eq(po::customer_id)),
                    )
                    .left_outer_join(
                        address::table.on(address::address_id.nullable().eq(po::address_id)),
                    )
                    .select((
                        po::all_columns,
                        poa::all_columns,
                        customers::all_columns.nullable(),
                        address::all_columns.nullable(),
                    ))
                    .filter(customers::merchant_id.eq(merchant_id.to_owned()))
                    .filter(predicate.on::<PayoutsAndAttemptsJoin>().into_pg())
                    .order(po::created_at.desc()),
            );
            if let Some(attempt_predicate) = attempt_predicate {
                query = query.filter(attempt_predicate.on::<PayoutsAndAttemptsJoin>().into_pg());
            }
            if let Some(limit) = limit {
                query = query.limit(limit);
            }
            if let Some(offset) = offset {
                query = query.offset(offset);
            }
            conn.track_get_results::<<Self as HasTable>::Table, _, _>(
                db_metrics::DatabaseOperation::Filter,
                query,
            )
            .await
            .map_err(error_stack::Report::from)
            .change_context(errors::DatabaseError::Others)
            .attach_printable("Error filtering payout records")
        }
        #[cfg(not(feature = "postgres"))]
        Err(generics::no_postgres())
    }
}

/// `payouts INNER JOIN payout_attempt LEFT JOIN customers`.
#[cfg(all(feature = "v1", feature = "postgres"))]
type ActivePayoutIdsJoin = diesel::dsl::LeftJoinQuerySource<
    diesel::dsl::InnerJoinQuerySource<
        crate::schema::payouts::table,
        crate::schema::payout_attempt::table,
        diesel::dsl::Eq<
            crate::schema::payout_attempt::payout_id,
            crate::schema::payouts::payout_id,
        >,
    >,
    crate::schema::customers::table,
    diesel::dsl::Eq<
        diesel::dsl::Nullable<crate::schema::customers::customer_id>,
        crate::schema::payouts::customer_id,
    >,
>;

/// `payouts INNER JOIN payout_attempt LEFT JOIN customers LEFT JOIN address`.
#[cfg(all(feature = "v1", feature = "postgres"))]
type PayoutsAndAttemptsJoin = diesel::dsl::LeftJoinQuerySource<
    ActivePayoutIdsJoin,
    crate::schema::address::table,
    diesel::dsl::Eq<
        diesel::dsl::Nullable<crate::schema::address::address_id>,
        crate::schema::payouts::address_id,
    >,
>;

/// Payouts matching `predicate`, newest first, each with its customer under `merchant_id` as
/// `_customer`. A payout without one is dropped, as the Postgres join's `WHERE` on the
/// customer's merchant drops it.
#[cfg(feature = "mongodb")]
fn payouts_with_customer(
    predicate: crate::backend::BoxedPred<<Payouts as HasTable>::Table>,
    merchant_id: &common_utils::id_type::MerchantId,
    customer_projection: Option<bson::Document>,
) -> StorageResult<Vec<bson::Document>> {
    use crate::backend::Predicate;

    let customer_of_merchant = mongo_filter(
        crate::backend::schema::customers::dsl::merchant_id
            .eq(merchant_id.to_owned())
            .mongo_filter(),
    )?;
    let mut customer_pipeline = vec![
        bson::doc! { "$match": customer_of_merchant },
        bson::doc! { "$match": { "$expr": { "$eq": ["$customer_id", "$$customer_id"] } } },
    ];
    customer_pipeline
        .extend(customer_projection.map(|projection| bson::doc! { "$project": projection }));
    Ok(vec![
        bson::doc! { "$match": mongo_filter(predicate.mongo_filter())? },
        bson::doc! { "$sort": { "created_at": -1 } },
        bson::doc! { "$lookup": {
            "from": "customers",
            "let": { "customer_id": "$customer_id" },
            "pipeline": customer_pipeline,
            "as": "_customer",
        } },
        bson::doc! { "$unwind": "$_customer" },
    ])
}

/// The attempts of each payout matching `filter`, joined on `payout_id` as `_attempt`.
#[cfg(feature = "mongodb")]
fn attempts_lookup(filter: bson::Document, projection: Option<bson::Document>) -> bson::Document {
    let mut pipeline = vec![bson::doc! { "$match": filter }];
    pipeline.extend(projection.map(|projection| bson::doc! { "$project": projection }));
    bson::doc! { "$lookup": {
        "from": "payout_attempt",
        "localField": "payout_id",
        "foreignField": "payout_id",
        "pipeline": pipeline,
        "as": "_attempt",
    } }
}

#[cfg(feature = "mongodb")]
fn mongo_filter(filter: crate::mongo::filter::Filter) -> StorageResult<bson::Document> {
    filter.map_err(|error| report!(errors::DatabaseError::Others).attach_printable(error))
}

impl_grouped_count!(Payouts, "payouts", dsl::status, status: enums::PayoutStatus);
