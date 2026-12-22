#[cfg(feature = "postgres")]
use diesel::{ExpressionMethods, TextExpressionMethods};
#[cfg(feature = "postgres")]
use error_stack::ResultExt;
#[cfg(feature = "postgres")]
use router_env::logger;

#[cfg(all(feature = "v1", feature = "postgres"))]
use crate::schema::{
    payment_attempt::dsl as payment_attempt_dsl, payment_intent::dsl as payment_intent_dsl,
    refund::dsl as refund_dsl,
};
#[cfg(all(feature = "v2", feature = "postgres"))]
use crate::schema_v2::{
    payment_attempt::dsl as payment_attempt_dsl, payment_intent::dsl as payment_intent_dsl,
    refund::dsl as refund_dsl,
};
#[cfg(feature = "postgres")]
use crate::{
    backend::{schema::dispute::dsl as dispute_dsl, HasTable},
    errors,
    query::generics::db_metrics::DatabaseOperation,
    DatabaseConnectionWithContext, Dispute, DisputeNew, PaymentAttempt, PaymentIntent, Refund,
    RefundNew, StorageResult,
};
#[cfg(all(feature = "v1", feature = "postgres"))]
use crate::{user, PaymentIntentNew};

#[cfg(all(feature = "v1", feature = "postgres"))]
pub async fn insert_payment_intents(
    conn: &DatabaseConnectionWithContext<'_>,
    batch: Vec<PaymentIntentNew>,
) -> StorageResult<Vec<PaymentIntent>> {
    let query = diesel::insert_into(<PaymentIntent>::table()).values(batch);

    conn.track_get_results::<PaymentIntent, _, _>(DatabaseOperation::Insert, query)
        .await
        .change_context(errors::DatabaseError::Others)
        .attach_printable("Error while inserting payment intents")
}

#[cfg(all(feature = "v1", feature = "postgres"))]
pub async fn insert_payment_attempts(
    conn: &DatabaseConnectionWithContext<'_>,
    batch: Vec<user::sample_data::PaymentAttemptBatchNew>,
) -> StorageResult<Vec<PaymentAttempt>> {
    let query = diesel::insert_into(<PaymentAttempt>::table()).values(batch);

    conn.track_get_results::<PaymentAttempt, _, _>(DatabaseOperation::Insert, query)
        .await
        .change_context(errors::DatabaseError::Others)
        .attach_printable("Error while inserting payment attempts")
}

#[cfg(feature = "postgres")]
pub async fn insert_refunds(
    conn: &DatabaseConnectionWithContext<'_>,
    batch: Vec<RefundNew>,
) -> StorageResult<Vec<Refund>> {
    let query = diesel::insert_into(<Refund>::table()).values(batch);

    conn.track_get_results::<Refund, _, _>(DatabaseOperation::Insert, query)
        .await
        .change_context(errors::DatabaseError::Others)
        .attach_printable("Error while inserting refunds")
}

#[cfg(feature = "postgres")]
pub async fn insert_disputes(
    conn: &DatabaseConnectionWithContext<'_>,
    batch: Vec<DisputeNew>,
) -> StorageResult<Vec<Dispute>> {
    let query = diesel::insert_into(<Dispute>::table()).values(batch);

    conn.track_get_results::<Dispute, _, _>(DatabaseOperation::Insert, query)
        .await
        .change_context(errors::DatabaseError::Others)
        .attach_printable("Error while inserting disputes")
}

#[cfg(all(feature = "v1", feature = "postgres"))]
pub async fn delete_payment_intents(
    conn: &DatabaseConnectionWithContext<'_>,
    merchant_id: &common_utils::id_type::MerchantId,
) -> StorageResult<Vec<PaymentIntent>> {
    let query = diesel::delete(<PaymentIntent>::table())
        .filter(payment_intent_dsl::merchant_id.eq(merchant_id.to_owned()))
        .filter(payment_intent_dsl::payment_id.like("test_%"));

    conn.track_get_results::<PaymentIntent, _, _>(DatabaseOperation::DeleteWithResult, query)
        .await
        .change_context(errors::DatabaseError::Others)
        .attach_printable("Error while deleting payment intents")
        .and_then(|result| match result.len() {
            n if n > 0 => {
                logger::debug!("{n} records deleted");
                Ok(result)
            }
            0 => Err(error_stack::report!(errors::DatabaseError::NotFound)
                .attach_printable("No records deleted")),
            _ => Ok(result),
        })
}

#[cfg(all(feature = "v2", feature = "postgres"))]
pub async fn delete_payment_intents(
    conn: &DatabaseConnectionWithContext<'_>,
    merchant_id: &common_utils::id_type::MerchantId,
) -> StorageResult<Vec<PaymentIntent>> {
    let query = diesel::delete(<PaymentIntent>::table())
        .filter(payment_intent_dsl::merchant_id.eq(merchant_id.to_owned()))
        .filter(payment_intent_dsl::merchant_reference_id.like("test_%"));

    conn.track_get_results::<PaymentIntent, _, _>(DatabaseOperation::DeleteWithResult, query)
        .await
        .change_context(errors::DatabaseError::Others)
        .attach_printable("Error while deleting payment intents")
        .and_then(|result| match result.len() {
            n if n > 0 => {
                logger::debug!("{n} records deleted");
                Ok(result)
            }
            0 => Err(error_stack::report!(errors::DatabaseError::NotFound)
                .attach_printable("No records deleted")),
            _ => Ok(result),
        })
}
#[cfg(feature = "postgres")]
pub async fn delete_payment_attempts(
    conn: &DatabaseConnectionWithContext<'_>,
    merchant_id: &common_utils::id_type::MerchantId,
) -> StorageResult<Vec<PaymentAttempt>> {
    let query = diesel::delete(<PaymentAttempt>::table())
        .filter(payment_attempt_dsl::merchant_id.eq(merchant_id.to_owned()))
        .filter(payment_attempt_dsl::payment_id.like("test_%"));

    conn.track_get_results::<PaymentAttempt, _, _>(DatabaseOperation::DeleteWithResult, query)
        .await
        .change_context(errors::DatabaseError::Others)
        .attach_printable("Error while deleting payment attempts")
        .and_then(|result| match result.len() {
            n if n > 0 => {
                logger::debug!("{n} records deleted");
                Ok(result)
            }
            0 => Err(error_stack::report!(errors::DatabaseError::NotFound)
                .attach_printable("No records deleted")),
            _ => Ok(result),
        })
}

#[cfg(feature = "postgres")]
pub async fn delete_refunds(
    conn: &DatabaseConnectionWithContext<'_>,
    merchant_id: &common_utils::id_type::MerchantId,
) -> StorageResult<Vec<Refund>> {
    let query = diesel::delete(<Refund>::table())
        .filter(refund_dsl::merchant_id.eq(merchant_id.to_owned()))
        .filter(refund_dsl::payment_id.like("test_%"));

    conn.track_get_results::<Refund, _, _>(DatabaseOperation::DeleteWithResult, query)
        .await
        .change_context(errors::DatabaseError::Others)
        .attach_printable("Error while deleting refunds")
        .and_then(|result| match result.len() {
            n if n > 0 => {
                logger::debug!("{n} records deleted");
                Ok(result)
            }
            0 => Err(error_stack::report!(errors::DatabaseError::NotFound)
                .attach_printable("No records deleted")),
            _ => Ok(result),
        })
}

#[cfg(feature = "postgres")]
pub async fn delete_disputes(
    conn: &DatabaseConnectionWithContext<'_>,
    merchant_id: &common_utils::id_type::MerchantId,
) -> StorageResult<Vec<Dispute>> {
    let query = diesel::delete(<Dispute>::table())
        .filter(dispute_dsl::merchant_id.eq(merchant_id.to_owned()))
        .filter(dispute_dsl::dispute_id.like("test_%"));

    conn.track_get_results::<Dispute, _, _>(DatabaseOperation::DeleteWithResult, query)
        .await
        .change_context(errors::DatabaseError::Others)
        .attach_printable("Error while deleting disputes")
        .and_then(|result| match result.len() {
            n if n > 0 => {
                logger::debug!("{n} records deleted");
                Ok(result)
            }
            0 => Err(error_stack::report!(errors::DatabaseError::NotFound)
                .attach_printable("No records deleted")),
            _ => Ok(result),
        })
}

/// Sample data has no MongoDB form yet: without Postgres each call fails, as it does on a MongoDB
/// connection of a build with Postgres.
#[cfg(not(feature = "postgres"))]
mod no_mongo_form {
    use common_utils::id_type::MerchantId;

    use crate::{
        query::generics::no_mongo_form as failed, DatabaseConnectionWithContext, Dispute,
        DisputeNew, PaymentAttempt, PaymentIntent, Refund, RefundNew, StorageResult,
    };
    #[cfg(feature = "v1")]
    use crate::{user::sample_data::PaymentAttemptBatchNew, PaymentIntentNew};

    #[cfg(feature = "v1")]
    pub async fn insert_payment_intents(
        _: &DatabaseConnectionWithContext<'_>,
        _: Vec<PaymentIntentNew>,
    ) -> StorageResult<Vec<PaymentIntent>> {
        Err(failed())
    }

    #[cfg(feature = "v1")]
    pub async fn insert_payment_attempts(
        _: &DatabaseConnectionWithContext<'_>,
        _: Vec<PaymentAttemptBatchNew>,
    ) -> StorageResult<Vec<PaymentAttempt>> {
        Err(failed())
    }

    pub async fn insert_refunds(
        _: &DatabaseConnectionWithContext<'_>,
        _: Vec<RefundNew>,
    ) -> StorageResult<Vec<Refund>> {
        Err(failed())
    }

    pub async fn insert_disputes(
        _: &DatabaseConnectionWithContext<'_>,
        _: Vec<DisputeNew>,
    ) -> StorageResult<Vec<Dispute>> {
        Err(failed())
    }

    pub async fn delete_payment_intents(
        _: &DatabaseConnectionWithContext<'_>,
        _: &MerchantId,
    ) -> StorageResult<Vec<PaymentIntent>> {
        Err(failed())
    }

    pub async fn delete_payment_attempts(
        _: &DatabaseConnectionWithContext<'_>,
        _: &MerchantId,
    ) -> StorageResult<Vec<PaymentAttempt>> {
        Err(failed())
    }

    pub async fn delete_refunds(
        _: &DatabaseConnectionWithContext<'_>,
        _: &MerchantId,
    ) -> StorageResult<Vec<Refund>> {
        Err(failed())
    }

    pub async fn delete_disputes(
        _: &DatabaseConnectionWithContext<'_>,
        _: &MerchantId,
    ) -> StorageResult<Vec<Dispute>> {
        Err(failed())
    }
}
#[cfg(not(feature = "postgres"))]
pub use no_mongo_form::*;
