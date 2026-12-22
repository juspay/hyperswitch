#[cfg(any(feature = "postgres", feature = "mongodb"))]
use common_utils::errors::CustomResult;
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use diesel_models::backend::schema::mandate::dsl;
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use diesel_models::errors;
pub use diesel_models::mandate::{
    Mandate, MandateNew, MandateUpdate, MandateUpdateInternal, SingleUseMandate,
};
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use error_stack::ResultExt;

#[cfg(any(feature = "postgres", feature = "mongodb"))]
use crate::connection::DatabaseConnectionWithContext;

#[cfg(any(feature = "postgres", feature = "mongodb"))]
#[async_trait::async_trait]
pub trait MandateDbExt: Sized {
    async fn filter_by_constraints(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_id: &common_utils::id_type::MerchantId,
        mandate_list_constraints: api_models::mandates::MandateListConstraints,
    ) -> CustomResult<Vec<Self>, errors::DatabaseError>;
}

#[cfg(any(feature = "postgres", feature = "mongodb"))]
#[async_trait::async_trait]
impl MandateDbExt for Mandate {
    async fn filter_by_constraints(
        conn: &DatabaseConnectionWithContext<'_>,
        merchant_id: &common_utils::id_type::MerchantId,
        mandate_list_constraints: api_models::mandates::MandateListConstraints,
    ) -> CustomResult<Vec<Self>, errors::DatabaseError> {
        let mut predicate = dsl::merchant_id.eq(merchant_id.to_owned()).boxed();

        if let Some(created_time) = mandate_list_constraints.created_time {
            predicate = predicate.and(dsl::created_at.eq(created_time)).boxed();
        }
        if let Some(created_time_lt) = mandate_list_constraints.created_time_lt {
            predicate = predicate.and(dsl::created_at.lt(created_time_lt)).boxed();
        }
        if let Some(created_time_gt) = mandate_list_constraints.created_time_gt {
            predicate = predicate.and(dsl::created_at.gt(created_time_gt)).boxed();
        }
        if let Some(created_time_lte) = mandate_list_constraints.created_time_lte {
            predicate = predicate.and(dsl::created_at.le(created_time_lte)).boxed();
        }
        if let Some(created_time_gte) = mandate_list_constraints.created_time_gte {
            predicate = predicate.and(dsl::created_at.ge(created_time_gte)).boxed();
        }
        if let Some(connector) = mandate_list_constraints.connector {
            predicate = predicate.and(dsl::connector.eq(connector)).boxed();
        }
        if let Some(mandate_status) = mandate_list_constraints.mandate_status {
            predicate = predicate
                .and(dsl::mandate_status.eq(mandate_status))
                .boxed();
        }

        Self::filter_ordered(
            conn,
            predicate,
            dsl::created_at.desc(),
            mandate_list_constraints.limit,
            mandate_list_constraints.offset,
        )
        .await
        // The query built here returns an empty Vec when no records are found, and if any error does occur,
        // it would be an internal database error, due to which we are raising a DatabaseError::Unknown error
        .change_context(errors::DatabaseError::Others)
        .attach_printable("Error filtering mandates by specified constraints")
    }
}
