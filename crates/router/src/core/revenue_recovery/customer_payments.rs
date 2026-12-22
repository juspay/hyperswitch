//! A customer's latest full payments made while present, in Redis: one JSON value per connector
//! customer.

use common_utils::{date_time, errors::CustomResult};
use error_stack::ResultExt;
use hyperswitch_domain_models::revenue_recovery::retry_stats_document::delta_hours_slot;
use router_env::{instrument, logger, tracing};
use serde::{Deserialize, Serialize};
use time::PrimitiveDateTime;

use crate::{db::errors, SessionState};

/// A customer's latest full payments, each with the hours since the last MIT failure on the
/// invoice's card.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct CustomerPaymentRecord {
    /// The latest `revenue_recovery.customer_payment_limit` of them, oldest first
    pub recent_payments: Vec<CustomerPayment>,
}

/// A customer-initiated full payment
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct CustomerPayment {
    /// When it was made
    pub paid_at: PrimitiveDateTime,
    /// Hours from the last MIT failure on the invoice's card to it
    pub hours_since_failure: u16,
}

impl CustomerPaymentRecord {
    /// A record of one payment at `paid_at`, or `None` unless it is 0..=359 hours after
    /// `failed_at`.
    pub fn for_customer_payment(
        paid_at: PrimitiveDateTime,
        failed_at: PrimitiveDateTime,
    ) -> Option<Self> {
        let paid_at = paid_at.min(date_time::now());
        delta_hours_slot(failed_at, paid_at).map(|hours_since_failure| Self {
            recent_payments: vec![CustomerPayment {
                paid_at,
                hours_since_failure,
            }],
        })
    }

    /// `stored` plus `update`'s payments, each `paid_at` once, keeping the latest `limit`.
    pub fn merge(update: Self, stored: Option<Self>, limit: usize) -> Self {
        let mut record = stored.unwrap_or_default();
        for payment in update.recent_payments {
            if !record
                .recent_payments
                .iter()
                .any(|kept| kept.paid_at == payment.paid_at)
            {
                record.recent_payments.push(payment);
            }
        }
        record
            .recent_payments
            .sort_by_key(|payment| payment.paid_at);
        let older = record.recent_payments.len().saturating_sub(limit);
        record.recent_payments.drain(..older);
        record
    }
}

fn get_connector_customer_payments_key(connector_customer_id: &str) -> String {
    format!("customer:{connector_customer_id}:customer_payments")
}

/// The customer's kept payments; `None` when they have none or their record does not parse.
#[instrument(skip_all)]
pub async fn get_customer_payments(
    state: &SessionState,
    connector_customer_id: &str,
) -> CustomResult<Option<CustomerPaymentRecord>, errors::StorageError> {
    let redis_conn =
        state
            .store
            .get_redis_conn()
            .change_context(errors::StorageError::RedisError(
                errors::RedisError::RedisConnectionError.into(),
            ))?;
    let payments_key = get_connector_customer_payments_key(connector_customer_id);

    match redis_conn
        .get_and_deserialize_key::<CustomerPaymentRecord>(
            &payments_key.into(),
            "CustomerPaymentRecord",
        )
        .await
    {
        Ok(record) => Ok(Some(record)),
        Err(error) if matches!(error.current_context(), errors::RedisError::NotFound) => Ok(None),
        Err(error)
            if matches!(
                error.current_context(),
                errors::RedisError::JsonDeserializationFailed
            ) =>
        {
            logger::warn!(
                ?error,
                "Customer payments record does not parse; reading none"
            );
            Ok(None)
        }
        Err(error) => Err(error.change_context(errors::StorageError::RedisError(
            errors::RedisError::GetFailed.into(),
        ))),
    }
}

/// Adds `update`'s payments to the customer's, keeping the latest
/// `revenue_recovery.customer_payment_limit`, for `redis_ttl_in_seconds` from now.
#[instrument(skip_all)]
pub async fn record_customer_payment(
    state: &SessionState,
    connector_customer_id: &str,
    update: CustomerPaymentRecord,
) -> CustomResult<(), errors::StorageError> {
    let stored = get_customer_payments(state, connector_customer_id).await?;
    let record = CustomerPaymentRecord::merge(
        update,
        stored,
        state.conf.revenue_recovery.customer_payment_limit.0,
    );
    let redis_conn =
        state
            .store
            .get_redis_conn()
            .change_context(errors::StorageError::RedisError(
                errors::RedisError::RedisConnectionError.into(),
            ))?;
    let payments_key = get_connector_customer_payments_key(connector_customer_id);
    let seconds = state.conf.revenue_recovery.redis_ttl_in_seconds;

    redis_conn
        .serialize_and_set_key_with_expiry(&payments_key.into(), &record, seconds)
        .await
        .change_context(errors::StorageError::RedisError(
            errors::RedisError::SetFailed.into(),
        ))?;

    Ok(())
}
