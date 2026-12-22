#[cfg(any(feature = "postgres", feature = "mongodb"))]
use api_models::payments::AmountFilter;
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use common_utils::errors::CustomResult;
#[cfg(feature = "postgres")]
use diesel::{BoolExpressionMethods, ExpressionMethods, QueryDsl};
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use diesel_models::backend::HasTable;
#[cfg(feature = "postgres")]
use diesel_models::enums::Currency;
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use diesel_models::enums::RefundStatus;
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use diesel_models::errors;
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use diesel_models::list::PageOffset;
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use diesel_models::list::PageSize;
#[cfg(feature = "postgres")]
use diesel_models::query::generics::db_metrics;
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use diesel_models::refund::Refund;
#[cfg(all(feature = "postgres", feature = "v1"))]
use diesel_models::schema::refund::dsl;
#[cfg(all(feature = "postgres", feature = "v2"))]
use diesel_models::schema_v2::refund::dsl;
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use error_stack::ResultExt;
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use hyperswitch_domain_models::refunds;

#[cfg(any(feature = "postgres", feature = "mongodb"))]
use crate::connection::DatabaseConnectionWithContext;

#[cfg(any(feature = "postgres", feature = "mongodb"))]
#[async_trait::async_trait]
pub trait RefundDbExt: Sized {
    #[cfg(feature = "v1")]
    async fn filter_by_constraints(
        conn: &DatabaseConnectionWithContext<'_>,
        processor_merchant_id: &common_utils::id_type::MerchantId,
        refund_list_details: &refunds::RefundListConstraints,
        limit: PageSize,
        offset: PageOffset,
    ) -> CustomResult<Vec<Self>, errors::DatabaseError>;

    #[cfg(feature = "v2")]
    async fn filter_by_constraints(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_id: &common_utils::id_type::MerchantId,
        refund_list_details: refunds::RefundListConstraints,
        limit: PageSize,
        offset: PageOffset,
    ) -> CustomResult<Vec<Self>, errors::DatabaseError>;

    #[cfg(feature = "v1")]
    async fn filter_by_platform_constraints(
        conn: &DatabaseConnectionWithContext<'_>,
        platform_merchant_id: &common_utils::id_type::MerchantId,
        refund_list_details: &refunds::RefundListConstraints,
        limit: PageSize,
        offset: PageOffset,
    ) -> CustomResult<Vec<Self>, errors::DatabaseError>;

    #[cfg(feature = "v1")]
    async fn get_platform_refunds_count(
        conn: &DatabaseConnectionWithContext<'_>,
        platform_merchant_id: &common_utils::id_type::MerchantId,
        refund_list_details: &refunds::RefundListConstraints,
    ) -> CustomResult<i64, errors::DatabaseError>;

    #[cfg(feature = "v1")]
    async fn filter_by_meta_constraints(
        conn: &DatabaseConnectionWithContext<'_>,
        processor_merchant_id: &common_utils::id_type::MerchantId,
        refund_list_details: &common_utils::types::TimeRange,
    ) -> CustomResult<api_models::refunds::RefundListMetaData, errors::DatabaseError>;

    #[cfg(feature = "v1")]
    async fn get_refunds_count(
        conn: &DatabaseConnectionWithContext<'_>,
        processor_merchant_id: &common_utils::id_type::MerchantId,
        refund_list_details: &refunds::RefundListConstraints,
    ) -> CustomResult<i64, errors::DatabaseError>;

    #[cfg(feature = "v1")]
    async fn get_refund_status_with_count(
        conn: &DatabaseConnectionWithContext<'_>,
        processor_merchant_id: &common_utils::id_type::MerchantId,
        profile_id_list: Option<Vec<common_utils::id_type::ProfileId>>,
        time_range: &common_utils::types::TimeRange,
    ) -> CustomResult<Vec<(RefundStatus, i64)>, errors::DatabaseError>;

    #[cfg(feature = "v2")]
    async fn get_refunds_count(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_id: &common_utils::id_type::MerchantId,
        refund_list_details: refunds::RefundListConstraints,
    ) -> CustomResult<i64, errors::DatabaseError>;
}

#[cfg(any(feature = "postgres", feature = "mongodb"))]
#[async_trait::async_trait]
impl RefundDbExt for Refund {
    #[cfg(feature = "v1")]
    async fn filter_by_constraints(
        conn: &DatabaseConnectionWithContext<'_>,
        processor_merchant_id: &common_utils::id_type::MerchantId,
        refund_list_details: &refunds::RefundListConstraints,
        limit: PageSize,
        offset: PageOffset,
    ) -> CustomResult<Vec<Self>, errors::DatabaseError> {
        Self::filter_ordered(
            conn,
            list_predicate(processor_merchant_id, refund_list_details),
            diesel_models::backend::schema::refund::dsl::created_at.desc(),
            Some(limit.as_i64()),
            Some(offset.as_i64()),
        )
        .await
        .change_context(errors::DatabaseError::NotFound)
        .attach_printable_lazy(|| "Error filtering records by predicate")
    }

    #[cfg(feature = "v1")]
    async fn filter_by_platform_constraints(
        conn: &DatabaseConnectionWithContext<'_>,
        platform_merchant_id: &common_utils::id_type::MerchantId,
        refund_list_details: &refunds::RefundListConstraints,
        limit: PageSize,
        offset: PageOffset,
    ) -> CustomResult<Vec<Self>, errors::DatabaseError> {
        Self::filter_ordered(
            conn,
            platform_predicate(platform_merchant_id, refund_list_details),
            diesel_models::backend::schema::refund::dsl::modified_at.desc(),
            Some(limit.as_i64()),
            Some(offset.as_i64()),
        )
        .await
        .change_context(errors::DatabaseError::NotFound)
        .attach_printable_lazy(|| "Error filtering records by predicate")
    }

    #[cfg(feature = "v1")]
    async fn get_platform_refunds_count(
        conn: &DatabaseConnectionWithContext<'_>,
        platform_merchant_id: &common_utils::id_type::MerchantId,
        refund_list_details: &refunds::RefundListConstraints,
    ) -> CustomResult<i64, errors::DatabaseError> {
        let count = Self::count_matching(
            conn,
            platform_predicate(platform_merchant_id, refund_list_details),
        )
        .await
        .change_context(errors::DatabaseError::NotFound)
        .attach_printable_lazy(|| "Error filtering count of platform refunds")?;
        i64::try_from(count)
            .change_context(errors::DatabaseError::Others)
            .attach_printable("Refund count does not fit in an i64")
    }

    #[cfg(feature = "v2")]
    async fn filter_by_constraints(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_id: &common_utils::id_type::MerchantId,
        refund_list_details: refunds::RefundListConstraints,
        limit: PageSize,
        offset: PageOffset,
    ) -> CustomResult<Vec<Self>, errors::DatabaseError> {
        let mut filter = diesel_models::boxed_list_query!(
            Refund,
            scope = dsl::merchant_id.eq(merchant_id.to_owned()),
            order = dsl::created_at.desc()
        );

        if let Some(payment_id) = &refund_list_details.payment_id {
            filter = filter.filter(dsl::payment_id.eq(payment_id.to_owned()));
        }

        if let Some(refund_id) = &refund_list_details.refund_id {
            filter = filter.filter(dsl::id.eq(refund_id.to_owned()));
        }

        if let Some(time_range) = &refund_list_details.time_range {
            filter = filter.filter(dsl::created_at.ge(time_range.start_time));

            if let Some(end_time) = time_range.end_time {
                filter = filter.filter(dsl::created_at.le(end_time));
            }
        }

        filter = match refund_list_details.amount_filter {
            Some(AmountFilter {
                start_amount: Some(start),
                end_amount: Some(end),
            }) => filter.filter(dsl::refund_amount.between(start, end)),
            Some(AmountFilter {
                start_amount: Some(start),
                end_amount: None,
            }) => filter.filter(dsl::refund_amount.ge(start)),
            Some(AmountFilter {
                start_amount: None,
                end_amount: Some(end),
            }) => filter.filter(dsl::refund_amount.le(end)),
            _ => filter,
        };

        if let Some(connector) = refund_list_details.connector {
            filter = filter.filter(dsl::connector.eq_any(connector));
        }

        if let Some(connector_id_list) = refund_list_details.connector_id_list {
            filter = filter.filter(dsl::connector_id.eq_any(connector_id_list));
        }

        if let Some(filter_currency) = refund_list_details.currency {
            filter = filter.filter(dsl::currency.eq_any(filter_currency));
        }

        if let Some(filter_refund_status) = refund_list_details.refund_status {
            filter = filter.filter(dsl::refund_status.eq_any(filter_refund_status));
        }

        let filter = diesel_models::list::apply_pagination(filter, limit, offset);

        conn.track_get_results::<<Self as HasTable>::Table, _, _>(
            db_metrics::DatabaseOperation::Filter,
            filter,
        )
        .await
        .change_context(errors::DatabaseError::NotFound)
        .attach_printable_lazy(|| "Error filtering records by predicate")

        // todo!()
    }

    #[cfg(feature = "v1")]
    async fn filter_by_meta_constraints(
        conn: &DatabaseConnectionWithContext<'_>,
        processor_merchant_id: &common_utils::id_type::MerchantId,
        refund_list_details: &common_utils::types::TimeRange,
    ) -> CustomResult<api_models::refunds::RefundListMetaData, errors::DatabaseError> {
        let start_time = refund_list_details.start_time;

        let end_time = refund_list_details
            .end_time
            .unwrap_or_else(common_utils::date_time::now);

        #[cfg(feature = "mongodb")]
        if conn.is_mongo() {
            use diesel_models::backend::schema::refund::dsl as r;

            let predicate = r::processor_merchant_id
                .eq(processor_merchant_id.to_owned())
                .or(r::processor_merchant_id
                    .is_null()
                    .and(r::merchant_id.eq(processor_merchant_id.to_owned())))
                .and(r::created_at.ge(start_time))
                .and(r::created_at.le(end_time))
                .boxed();
            let (connector, currency, refund_status) =
                Self::filter_values_on_mongo(conn, predicate)
                    .await
                    .change_context(errors::DatabaseError::Others)
                    .attach_printable("Error filtering refund records")?;
            return Ok(api_models::refunds::RefundListMetaData {
                connector,
                currency,
                refund_status,
            });
        }

        #[cfg(feature = "postgres")]
        {
            let filter = <Self as HasTable>::table()
                .filter(
                    dsl::processor_merchant_id
                        .eq(processor_merchant_id.to_owned())
                        .or(dsl::processor_merchant_id
                            .is_null()
                            .and(dsl::merchant_id.eq(processor_merchant_id.to_owned()))),
                )
                .order(dsl::created_at.desc())
                .filter(dsl::created_at.ge(start_time))
                .filter(dsl::created_at.le(end_time));

            let filter_connector: Vec<String> = conn
                .track_get_results::<<Self as HasTable>::Table, _, String>(
                    db_metrics::DatabaseOperation::Filter,
                    filter
                        .clone()
                        .select(dsl::connector)
                        .distinct()
                        .order_by(dsl::connector.asc()),
                )
                .await
                .change_context(errors::DatabaseError::Others)
                .attach_printable("Error filtering records by connector")?;

            let filter_currency: Vec<Currency> = conn
                .track_get_results::<<Self as HasTable>::Table, _, Currency>(
                    db_metrics::DatabaseOperation::Filter,
                    filter
                        .clone()
                        .select(dsl::currency)
                        .distinct()
                        .order_by(dsl::currency.asc()),
                )
                .await
                .change_context(errors::DatabaseError::Others)
                .attach_printable("Error filtering records by currency")?;

            let filter_status: Vec<RefundStatus> = conn
                .track_get_results::<<Self as HasTable>::Table, _, RefundStatus>(
                    db_metrics::DatabaseOperation::Filter,
                    filter
                        .select(dsl::refund_status)
                        .distinct()
                        .order_by(dsl::refund_status.asc()),
                )
                .await
                .change_context(errors::DatabaseError::Others)
                .attach_printable("Error filtering records by refund status")?;

            let meta = api_models::refunds::RefundListMetaData {
                connector: filter_connector,
                currency: filter_currency,
                refund_status: filter_status,
            };

            Ok(meta)
        }
        #[cfg(not(feature = "postgres"))]
        Err(
            error_stack::report!(errors::DatabaseError::Others).attach_printable(
                "this build has no Postgres; the query was expected to run on MongoDB",
            ),
        )
    }

    #[cfg(feature = "v1")]
    async fn get_refunds_count(
        conn: &DatabaseConnectionWithContext<'_>,
        processor_merchant_id: &common_utils::id_type::MerchantId,
        refund_list_details: &refunds::RefundListConstraints,
    ) -> CustomResult<i64, errors::DatabaseError> {
        let count = Self::count_matching(
            conn,
            list_predicate(processor_merchant_id, refund_list_details),
        )
        .await
        .change_context(errors::DatabaseError::NotFound)
        .attach_printable_lazy(|| "Error filtering count of refunds")?;
        i64::try_from(count)
            .change_context(errors::DatabaseError::Others)
            .attach_printable("refund count does not fit in i64")
    }

    #[cfg(feature = "v2")]
    async fn get_refunds_count(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_id: &common_utils::id_type::MerchantId,
        refund_list_details: refunds::RefundListConstraints,
    ) -> CustomResult<i64, errors::DatabaseError> {
        let mut filter = diesel_models::list::into_boxed_list(
            <Self as HasTable>::table()
                .count()
                .filter(dsl::merchant_id.eq(merchant_id.to_owned())),
        );

        if let Some(payment_id) = &refund_list_details.payment_id {
            filter = filter.filter(dsl::payment_id.eq(payment_id.to_owned()));
        }

        if let Some(refund_id) = &refund_list_details.refund_id {
            filter = filter.filter(dsl::id.eq(refund_id.to_owned()));
        }

        if let Some(time_range) = refund_list_details.time_range {
            filter = filter.filter(dsl::created_at.ge(time_range.start_time));

            if let Some(end_time) = time_range.end_time {
                filter = filter.filter(dsl::created_at.le(end_time));
            }
        }

        filter = match refund_list_details.amount_filter {
            Some(AmountFilter {
                start_amount: Some(start),
                end_amount: Some(end),
            }) => filter.filter(dsl::refund_amount.between(start, end)),
            Some(AmountFilter {
                start_amount: Some(start),
                end_amount: None,
            }) => filter.filter(dsl::refund_amount.ge(start)),
            Some(AmountFilter {
                start_amount: None,
                end_amount: Some(end),
            }) => filter.filter(dsl::refund_amount.le(end)),
            _ => filter,
        };

        if let Some(connector) = refund_list_details.connector {
            filter = filter.filter(dsl::connector.eq_any(connector));
        }

        if let Some(connector_id_list) = refund_list_details.connector_id_list {
            filter = filter.filter(dsl::connector_id.eq_any(connector_id_list));
        }

        if let Some(filter_currency) = refund_list_details.currency {
            filter = filter.filter(dsl::currency.eq_any(filter_currency));
        }

        if let Some(filter_refund_status) = refund_list_details.refund_status {
            filter = filter.filter(dsl::refund_status.eq_any(filter_refund_status));
        }

        conn.track_get_result::<<Self as HasTable>::Table, _, i64>(
            db_metrics::DatabaseOperation::Count,
            filter,
        )
        .await
        .change_context(errors::DatabaseError::NotFound)
        .attach_printable_lazy(|| "Error filtering count of refunds")
    }

    #[cfg(feature = "v1")]
    async fn get_refund_status_with_count(
        conn: &DatabaseConnectionWithContext<'_>,
        processor_merchant_id: &common_utils::id_type::MerchantId,
        profile_id_list: Option<Vec<common_utils::id_type::ProfileId>>,
        time_range: &common_utils::types::TimeRange,
    ) -> CustomResult<Vec<(RefundStatus, i64)>, errors::DatabaseError> {
        #[cfg(feature = "v1")]
        use diesel_models::backend::schema::refund::dsl as r;
        #[cfg(feature = "v2")]
        use diesel_models::backend::schema_v2::refund::dsl as r;

        let mut predicate = r::processor_merchant_id
            .eq(processor_merchant_id.to_owned())
            .or(r::processor_merchant_id
                .is_null()
                .and(r::merchant_id.eq(processor_merchant_id.to_owned())))
            .boxed();
        if let Some(profile_id) = profile_id_list {
            predicate = predicate.and(r::profile_id.eq_any(profile_id)).boxed();
        }
        predicate = predicate
            .and(r::created_at.ge(time_range.start_time))
            .boxed();
        if let Some(end_time) = time_range.end_time {
            predicate = predicate.and(r::created_at.le(end_time)).boxed();
        }
        Self::count_grouped(conn, predicate)
            .await
            .change_context(errors::DatabaseError::NotFound)
            .attach_printable_lazy(|| "Error filtering status count of refunds")
    }
}

/// The refunds of a merchant that a refund list or count selects. Written with backend columns,
/// so the one condition runs on Postgres and MongoDB.
#[cfg(all(any(feature = "postgres", feature = "mongodb"), feature = "v1"))]
fn list_predicate(
    processor_merchant_id: &common_utils::id_type::MerchantId,
    refund_list_details: &refunds::RefundListConstraints,
) -> diesel_models::backend::BoxedPred<<Refund as HasTable>::Table> {
    use diesel_models::backend::schema::refund::dsl as r;

    let mut predicate = r::processor_merchant_id
        .eq(processor_merchant_id.to_owned())
        .or(r::processor_merchant_id
            .is_null()
            .and(r::merchant_id.eq(processor_merchant_id.to_owned())))
        .boxed();

    match (
        &refund_list_details.payment_id,
        &refund_list_details.refund_id,
    ) {
        (Some(pid), Some(ref_id)) => {
            predicate = predicate
                .and(
                    r::payment_id
                        .eq(pid.to_owned())
                        .or(r::refund_id.eq(ref_id.to_owned())),
                )
                .boxed();
        }
        (Some(pid), None) => {
            predicate = predicate.and(r::payment_id.eq(pid.to_owned())).boxed();
        }
        (None, Some(ref_id)) => {
            predicate = predicate.and(r::refund_id.eq(ref_id.to_owned())).boxed();
        }
        (None, None) => {}
    }
    with_list_filters(predicate, refund_list_details)
}

/// The list's filters past its scope and ids.
#[cfg(all(any(feature = "postgres", feature = "mongodb"), feature = "v1"))]
fn with_list_filters(
    mut predicate: diesel_models::backend::BoxedPred<<Refund as HasTable>::Table>,
    refund_list_details: &refunds::RefundListConstraints,
) -> diesel_models::backend::BoxedPred<<Refund as HasTable>::Table> {
    use diesel_models::backend::schema::refund::dsl as r;

    if let Some(profile_id) = &refund_list_details.profile_id {
        predicate = predicate
            .and(r::profile_id.eq_any(profile_id.to_owned()))
            .boxed();
    }

    if let Some(time_range) = refund_list_details.time_range {
        predicate = predicate
            .and(r::created_at.ge(time_range.start_time))
            .boxed();

        if let Some(end_time) = time_range.end_time {
            predicate = predicate.and(r::created_at.le(end_time)).boxed();
        }
    }

    match refund_list_details.amount_filter {
        Some(AmountFilter {
            start_amount: Some(start),
            end_amount: Some(end),
        }) => predicate = predicate.and(r::refund_amount.between(start, end)).boxed(),
        Some(AmountFilter {
            start_amount: Some(start),
            end_amount: None,
        }) => predicate = predicate.and(r::refund_amount.ge(start)).boxed(),
        Some(AmountFilter {
            start_amount: None,
            end_amount: Some(end),
        }) => predicate = predicate.and(r::refund_amount.le(end)).boxed(),
        _ => {}
    }

    if let Some(connector) = refund_list_details.connector.clone() {
        predicate = predicate.and(r::connector.eq_any(connector)).boxed();
    }

    if let Some(merchant_connector_id) = refund_list_details.merchant_connector_id.clone() {
        predicate = predicate
            .and(r::merchant_connector_id.eq_any(merchant_connector_id))
            .boxed();
    }

    if let Some(filter_currency) = &refund_list_details.currency {
        predicate = predicate
            .and(r::currency.eq_any(filter_currency.clone()))
            .boxed();
    }

    if let Some(filter_refund_status) = &refund_list_details.refund_status {
        predicate = predicate
            .and(r::refund_status.eq_any(filter_refund_status.clone()))
            .boxed();
    }

    predicate
}

/// The platform list's conditions: the platform's refunds, of one processor when given.
#[cfg(all(any(feature = "postgres", feature = "mongodb"), feature = "v1"))]
fn platform_predicate(
    platform_merchant_id: &common_utils::id_type::MerchantId,
    refund_list_details: &refunds::RefundListConstraints,
) -> diesel_models::backend::BoxedPred<<Refund as HasTable>::Table> {
    use diesel_models::backend::schema::refund::dsl as r;

    let mut predicate = r::merchant_id.eq(platform_merchant_id.to_owned()).boxed();

    if let Some(processor_merchant_id) = &refund_list_details.processor_merchant_id {
        predicate = predicate
            .and(r::processor_merchant_id.eq(processor_merchant_id.to_owned()))
            .boxed();
    }

    if let Some(payment_id) = &refund_list_details.payment_id {
        predicate = predicate
            .and(r::payment_id.eq(payment_id.to_owned()))
            .boxed();
    }

    if let Some(refund_id) = &refund_list_details.refund_id {
        predicate = predicate.and(r::refund_id.eq(refund_id.to_owned())).boxed();
    }

    with_list_filters(predicate, refund_list_details)
}
