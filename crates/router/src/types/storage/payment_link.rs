#[cfg(any(feature = "postgres", feature = "mongodb"))]
use diesel_models::backend::HasTable;
pub use diesel_models::payment_link::{PaymentLink, PaymentLinkNew};
#[cfg(feature = "postgres")]
pub use diesel_models::{query::generics::db_metrics, schema::payment_link::dsl};
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use error_stack::ResultExt;

#[cfg(any(feature = "postgres", feature = "mongodb"))]
use crate::{connection::DatabaseConnectionWithContext, core::errors, core::errors::CustomResult};

#[cfg(any(feature = "postgres", feature = "mongodb"))]
#[async_trait::async_trait]
pub trait PaymentLinkDbExt: Sized {
    async fn filter_by_constraints(
        conn: &DatabaseConnectionWithContext<'_>,
        processor_merchant_id: &common_utils::id_type::MerchantId,
        payment_link_list_constraints: &api_models::payments::PaymentLinkListConstraints,
        profile_id: Option<common_utils::id_type::ProfileId>,
    ) -> CustomResult<Vec<Self>, errors::DatabaseError>;

    async fn get_total_count_of_payment_links(
        conn: &DatabaseConnectionWithContext<'_>,
        processor_merchant_id: &common_utils::id_type::MerchantId,
        payment_link_list_constraints: &api_models::payments::PaymentLinkListConstraints,
        profile_id: Option<common_utils::id_type::ProfileId>,
    ) -> CustomResult<i64, errors::DatabaseError>;
}

#[cfg(any(feature = "postgres", feature = "mongodb"))]
#[async_trait::async_trait]
impl PaymentLinkDbExt for PaymentLink {
    async fn filter_by_constraints(
        conn: &DatabaseConnectionWithContext<'_>,
        processor_merchant_id: &common_utils::id_type::MerchantId,
        payment_link_list_constraints: &api_models::payments::PaymentLinkListConstraints,
        profile_id: Option<common_utils::id_type::ProfileId>,
    ) -> CustomResult<Vec<Self>, errors::DatabaseError> {
        Self::filter_ordered(
            conn,
            list_predicate(
                processor_merchant_id,
                payment_link_list_constraints,
                profile_id,
            ),
            diesel_models::backend::schema::payment_link::dsl::created_at.desc(),
            Some(payment_link_list_constraints.limit.as_i64()),
            Some(payment_link_list_constraints.offset.as_i64()),
        )
        .await
        .change_context(errors::DatabaseError::Others)
        .attach_printable("Error filtering payment link by specified constraints")
    }

    async fn get_total_count_of_payment_links(
        conn: &DatabaseConnectionWithContext<'_>,
        processor_merchant_id: &common_utils::id_type::MerchantId,
        payment_link_list_constraints: &api_models::payments::PaymentLinkListConstraints,
        profile_id: Option<common_utils::id_type::ProfileId>,
    ) -> CustomResult<i64, errors::DatabaseError> {
        let count = Self::count_matching(
            conn,
            list_predicate(
                processor_merchant_id,
                payment_link_list_constraints,
                profile_id,
            ),
        )
        .await
        .change_context(errors::DatabaseError::Others)
        .attach_printable("Error counting payment links by specified constraints")?;
        i64::try_from(count)
            .change_context(errors::DatabaseError::Others)
            .attach_printable("payment link count does not fit in i64")
    }
}

/// The payment links a payment link list or count selects.
#[cfg(any(feature = "postgres", feature = "mongodb"))]
fn list_predicate(
    processor_merchant_id: &common_utils::id_type::MerchantId,
    payment_link_list_constraints: &api_models::payments::PaymentLinkListConstraints,
    profile_id: Option<common_utils::id_type::ProfileId>,
) -> diesel_models::backend::BoxedPred<<PaymentLink as HasTable>::Table> {
    use diesel_models::backend::schema::payment_link::dsl as l;

    let mut predicate = l::processor_merchant_id
        .eq(processor_merchant_id.to_owned())
        .or(l::processor_merchant_id
            .is_null()
            .and(l::merchant_id.eq(processor_merchant_id.to_owned())))
        .boxed();
    if let Some(profile_id) = profile_id {
        predicate = predicate.and(l::profile_id.eq(profile_id)).boxed();
    }
    if let Some(time_range) = payment_link_list_constraints.time_range {
        predicate = predicate
            .and(l::created_at.ge(time_range.start_time))
            .boxed();
        if let Some(end_time) = time_range.end_time {
            predicate = predicate.and(l::created_at.le(end_time)).boxed();
        }
    }
    predicate
}
