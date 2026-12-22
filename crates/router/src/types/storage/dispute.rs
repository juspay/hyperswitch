#[cfg(any(feature = "postgres", feature = "mongodb"))]
use common_utils::errors::CustomResult;
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use diesel_models::backend::HasTable;
pub use diesel_models::dispute::{Dispute, DisputeNew, DisputeUpdate};
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use diesel_models::errors;
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use error_stack::ResultExt;
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use hyperswitch_domain_models::disputes;

#[cfg(any(feature = "postgres", feature = "mongodb"))]
use crate::connection::DatabaseConnectionWithContext;

#[cfg(any(feature = "postgres", feature = "mongodb"))]
#[async_trait::async_trait]
pub trait DisputeDbExt: Sized {
    async fn filter_by_constraints(
        conn: &DatabaseConnectionWithContext<'_>,
        processor_merchant_id: &common_utils::id_type::MerchantId,
        dispute_list_constraints: &disputes::DisputeListConstraints,
    ) -> CustomResult<Vec<Self>, errors::DatabaseError>;

    #[cfg(feature = "v1")]
    async fn filter_by_constraints_for_platform(
        conn: &DatabaseConnectionWithContext<'_>,
        platform_merchant_id: &common_utils::id_type::MerchantId,
        dispute_list_constraints: &disputes::DisputeListConstraints,
    ) -> CustomResult<Vec<Self>, errors::DatabaseError>;

    #[cfg(feature = "v1")]
    async fn get_disputes_count_for_platform(
        conn: &DatabaseConnectionWithContext<'_>,
        platform_merchant_id: &common_utils::id_type::MerchantId,
        dispute_list_constraints: &disputes::DisputeListConstraints,
    ) -> CustomResult<i64, errors::DatabaseError>;

    async fn get_dispute_status_with_count(
        conn: &DatabaseConnectionWithContext<'_>,
        processor_merchant_id: &common_utils::id_type::MerchantId,
        profile_id_list: Option<Vec<common_utils::id_type::ProfileId>>,
        time_range: &common_utils::types::TimeRange,
    ) -> CustomResult<Vec<(common_enums::enums::DisputeStatus, i64)>, errors::DatabaseError>;
}

#[cfg(any(feature = "postgres", feature = "mongodb"))]
#[async_trait::async_trait]
impl DisputeDbExt for Dispute {
    async fn filter_by_constraints(
        conn: &DatabaseConnectionWithContext<'_>,
        processor_merchant_id: &common_utils::id_type::MerchantId,
        dispute_list_constraints: &disputes::DisputeListConstraints,
    ) -> CustomResult<Vec<Self>, errors::DatabaseError> {
        use diesel_models::backend::schema::dispute::dsl as d;

        let scope = d::processor_merchant_id
            .eq(processor_merchant_id.to_owned())
            .or(d::processor_merchant_id
                .is_null()
                .and(d::merchant_id.eq(processor_merchant_id.to_owned())))
            .boxed();
        Self::filter_ordered(
            conn,
            list_predicate(scope, dispute_list_constraints, true),
            d::created_at.desc(),
            Some(dispute_list_constraints.limit.as_i64()),
            Some(dispute_list_constraints.offset.as_i64()),
        )
        .await
        .change_context(errors::DatabaseError::NotFound)
        .attach_printable_lazy(|| "Error filtering records by predicate")
    }

    #[cfg(feature = "v1")]
    async fn filter_by_constraints_for_platform(
        conn: &DatabaseConnectionWithContext<'_>,
        platform_merchant_id: &common_utils::id_type::MerchantId,
        dispute_list_constraints: &disputes::DisputeListConstraints,
    ) -> CustomResult<Vec<Self>, errors::DatabaseError> {
        use diesel_models::backend::schema::dispute::dsl as d;

        Self::filter_ordered(
            conn,
            platform_predicate(platform_merchant_id, dispute_list_constraints),
            d::modified_at.desc(),
            Some(dispute_list_constraints.limit.as_i64()),
            Some(dispute_list_constraints.offset.as_i64()),
        )
        .await
        .change_context(errors::DatabaseError::NotFound)
        .attach_printable_lazy(|| "Error filtering platform dispute records")
    }

    #[cfg(feature = "v1")]
    async fn get_disputes_count_for_platform(
        conn: &DatabaseConnectionWithContext<'_>,
        platform_merchant_id: &common_utils::id_type::MerchantId,
        dispute_list_constraints: &disputes::DisputeListConstraints,
    ) -> CustomResult<i64, errors::DatabaseError> {
        let count = Self::count_matching(
            conn,
            platform_predicate(platform_merchant_id, dispute_list_constraints),
        )
        .await
        .change_context(errors::DatabaseError::NotFound)
        .attach_printable_lazy(|| "Error counting platform dispute records")?;
        i64::try_from(count)
            .change_context(errors::DatabaseError::Others)
            .attach_printable("dispute count does not fit in i64")
    }

    async fn get_dispute_status_with_count(
        conn: &DatabaseConnectionWithContext<'_>,
        processor_merchant_id: &common_utils::id_type::MerchantId,
        profile_id_list: Option<Vec<common_utils::id_type::ProfileId>>,
        time_range: &common_utils::types::TimeRange,
    ) -> CustomResult<Vec<(common_enums::DisputeStatus, i64)>, errors::DatabaseError> {
        use diesel_models::backend::schema::dispute::dsl as d;

        let mut predicate = d::processor_merchant_id
            .eq(processor_merchant_id.to_owned())
            .or(d::processor_merchant_id
                .is_null()
                .and(d::merchant_id.eq(processor_merchant_id.to_owned())))
            .boxed();
        if let Some(profile_id) = profile_id_list {
            predicate = predicate.and(d::profile_id.eq_any(profile_id)).boxed();
        }
        predicate = predicate
            .and(d::created_at.ge(time_range.start_time))
            .boxed();
        if let Some(end_time) = time_range.end_time {
            predicate = predicate.and(d::created_at.le(end_time)).boxed();
        }
        Self::count_grouped(conn, predicate)
            .await
            .change_context(errors::DatabaseError::NotFound)
            .attach_printable_lazy(|| "Error filtering records by predicate")
    }
}

#[cfg(any(feature = "postgres", feature = "mongodb"))]
type DisputePredicate = diesel_models::backend::BoxedPred<<Dispute as HasTable>::Table>;

/// The platform's disputes a platform dispute list or count selects.
#[cfg(all(any(feature = "postgres", feature = "mongodb"), feature = "v1"))]
fn platform_predicate(
    platform_merchant_id: &common_utils::id_type::MerchantId,
    dispute_list_constraints: &disputes::DisputeListConstraints,
) -> DisputePredicate {
    use diesel_models::backend::schema::dispute::dsl as d;

    let mut scope = d::merchant_id.eq(platform_merchant_id.to_owned()).boxed();
    if let Some(processor_merchant_id) = &dispute_list_constraints.processor_merchant_id {
        scope = scope
            .and(d::processor_merchant_id.eq_any(processor_merchant_id.clone()))
            .boxed();
    }
    list_predicate(scope, dispute_list_constraints, false)
}

/// `scope` narrowed by the list constraints. With `either_id`, a payment id and a dispute id
/// together match either one, as the merchant dispute list has always done; otherwise both
/// must match, as on the platform list.
#[cfg(any(feature = "postgres", feature = "mongodb"))]
fn list_predicate(
    scope: DisputePredicate,
    dispute_list_constraints: &disputes::DisputeListConstraints,
    either_id: bool,
) -> DisputePredicate {
    use diesel_models::backend::schema::dispute::dsl as d;

    let mut predicate = scope;
    match (
        &dispute_list_constraints.payment_id,
        &dispute_list_constraints.dispute_id,
    ) {
        (Some(payment_id), Some(dispute_id)) if either_id => {
            predicate = predicate
                .and(
                    d::payment_id
                        .eq(payment_id.to_owned())
                        .or(d::dispute_id.eq(dispute_id.clone())),
                )
                .boxed();
        }
        (payment_id, dispute_id) => {
            if let Some(payment_id) = payment_id {
                predicate = predicate
                    .and(d::payment_id.eq(payment_id.to_owned()))
                    .boxed();
            }
            if let Some(dispute_id) = dispute_id {
                predicate = predicate.and(d::dispute_id.eq(dispute_id.clone())).boxed();
            }
        }
    }
    if let Some(time_range) = dispute_list_constraints.time_range {
        predicate = predicate
            .and(d::created_at.ge(time_range.start_time))
            .boxed();
        if let Some(end_time) = time_range.end_time {
            predicate = predicate.and(d::created_at.le(end_time)).boxed();
        }
    }
    if let Some(profile_id) = &dispute_list_constraints.profile_id {
        predicate = predicate
            .and(d::profile_id.eq_any(profile_id.clone()))
            .boxed();
    }
    if let Some(connector_list) = &dispute_list_constraints.connector {
        predicate = predicate
            .and(d::connector.eq_any(connector_list.clone()))
            .boxed();
    }
    if let Some(reason) = &dispute_list_constraints.reason {
        predicate = predicate
            .and(d::connector_reason.eq(reason.clone()))
            .boxed();
    }
    if let Some(dispute_stage) = &dispute_list_constraints.dispute_stage {
        predicate = predicate
            .and(d::dispute_stage.eq_any(dispute_stage.clone()))
            .boxed();
    }
    if let Some(dispute_status) = &dispute_list_constraints.dispute_status {
        predicate = predicate
            .and(d::dispute_status.eq_any(dispute_status.clone()))
            .boxed();
    }
    if let Some(currency_list) = &dispute_list_constraints.currency {
        predicate = predicate
            .and(d::dispute_currency.eq_any(currency_list.clone()))
            .boxed();
    }
    if let Some(merchant_connector_id) = &dispute_list_constraints.merchant_connector_id {
        predicate = predicate
            .and(d::merchant_connector_id.eq(merchant_connector_id.clone()))
            .boxed();
    }
    predicate
}
