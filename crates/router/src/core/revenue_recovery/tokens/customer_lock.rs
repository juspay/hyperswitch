//! The customer lock, which the customer's invoices take turns holding so that only one of them is
//! retried at a time. It is in Redis, keyed by the customer alone.

use common_utils::{errors::CustomResult, id_type};
use error_stack::ResultExt;
use redis_interface::{DelReply, SetnxReply};
use router_env::{instrument, tracing};
use time::PrimitiveDateTime;

use crate::{db::errors, SessionState};

/// Who holds the customer lock after an invoice asked for it
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CustomerLock {
    /// The invoice holds it: it took it now, or already held it
    Held,
    /// Another invoice of the customer holds it until `free_at`
    HeldByAnotherInvoice { free_at: PrimitiveDateTime },
}

pub(super) fn get_connector_customer_lock_key(connector_customer_id: &str) -> String {
    format!("customer:{connector_customer_id}:status")
}

/// Lock connector customer
#[instrument(skip_all)]
pub async fn lock_customer(
    state: &SessionState,
    connector_customer_id: &str,
    payment_id: &id_type::GlobalPaymentId,
) -> CustomResult<bool, errors::StorageError> {
    let redis_conn =
        state
            .store
            .get_redis_conn()
            .change_context(errors::StorageError::RedisError(
                errors::RedisError::RedisConnectionError.into(),
            ))?;

    let lock_key = get_connector_customer_lock_key(connector_customer_id);
    let seconds = &state.conf.revenue_recovery.redis_ttl_in_seconds;

    let result: bool = match redis_conn
        .set_key_if_not_exists_with_expiry(
            &lock_key.into(),
            payment_id.get_string_repr(),
            Some(*seconds),
        )
        .await
    {
        Ok(resp) => resp == SetnxReply::KeySet,
        Err(error) => {
            tracing::error!(operation = "lock_stream", err = ?error);
            false
        }
    };

    tracing::debug!(
        connector_customer_id = connector_customer_id,
        payment_id = payment_id.get_string_repr(),
        lock_acquired = %result,
        "Connector customer lock attempt"
    );

    Ok(result)
}

/// Takes the customer lock for the invoice `payment_id`, or says until when another invoice of the
/// customer holds it. Taking it and reading its holder is one Redis command, so two invoices cannot
/// both take it.
#[instrument(skip_all)]
pub async fn take_customer_lock(
    state: &SessionState,
    connector_customer_id: &str,
    payment_id: &id_type::GlobalPaymentId,
) -> CustomResult<CustomerLock, errors::StorageError> {
    let redis_conn =
        state
            .store
            .get_redis_conn()
            .change_context(errors::StorageError::RedisError(
                errors::RedisError::RedisConnectionError.into(),
            ))?;

    let lock_key = get_connector_customer_lock_key(connector_customer_id);
    let lock_seconds = state.conf.revenue_recovery.redis_ttl_in_seconds;

    let lock_reply = redis_conn
        .set_key_if_not_exists_and_get_value(
            &lock_key.clone().into(),
            payment_id.get_string_repr().to_owned(),
            Some(lock_seconds),
        )
        .await
        .change_context(errors::StorageError::RedisError(
            errors::RedisError::SetFailed.into(),
        ))?;

    let lock_holder = lock_reply.get_value();
    let is_held_by_this_invoice = lock_holder == payment_id.get_string_repr();
    if is_held_by_this_invoice {
        tracing::debug!(
            connector_customer_id,
            payment_id = payment_id.get_string_repr(),
            "Invoice holds the customer lock"
        );
        return Ok(CustomerLock::Held);
    }

    let seconds_until_free = redis_conn.get_ttl(&lock_key.into()).await.change_context(
        errors::StorageError::RedisError(errors::RedisError::GetFailed.into()),
    )?;
    let free_at =
        common_utils::date_time::now() + time::Duration::seconds(seconds_until_free.max(0));

    tracing::info!(
        connector_customer_id,
        payment_id = payment_id.get_string_repr(),
        lock_holder = %lock_holder,
        %free_at,
        "Another invoice of the customer holds the customer lock"
    );

    Ok(CustomerLock::HeldByAnotherInvoice { free_at })
}

/// Sets the lock to expire `exp_in_seconds` from now
#[instrument(skip_all)]
pub async fn extend_customer_lock(
    state: &SessionState,
    connector_customer_id: &str,
    exp_in_seconds: i64,
) -> CustomResult<(), errors::StorageError> {
    let redis_conn =
        state
            .store
            .get_redis_conn()
            .change_context(errors::StorageError::RedisError(
                errors::RedisError::RedisConnectionError.into(),
            ))?;

    let lock_key = get_connector_customer_lock_key(connector_customer_id);

    let result: bool = redis_conn
        .set_expiry(&lock_key.clone().into(), exp_in_seconds)
        .await
        .map_or_else(
            |error| {
                tracing::error!(operation = "update_lock_ttl", err = ?error);
                false
            },
            |_| true,
        );

    if result {
        tracing::debug!(
            lock_key = %lock_key,
            new_ttl_in_seconds = exp_in_seconds,
            "Redis key TTL updated successfully"
        );
    } else {
        tracing::error!(
            lock_key = %lock_key,
            "Failed to update TTL: key not found or error occurred"
        );
    }

    Ok(())
}

/// Unlock connector customer status
#[instrument(skip_all)]
pub async fn unlock_customer(
    state: &SessionState,
    connector_customer_id: &str,
    payment_id: &id_type::GlobalPaymentId,
) -> CustomResult<bool, errors::StorageError> {
    let redis_conn =
        state
            .store
            .get_redis_conn()
            .change_context(errors::StorageError::RedisError(
                errors::RedisError::RedisConnectionError.into(),
            ))?;

    let lock_key = get_connector_customer_lock_key(connector_customer_id);

    // Get the id used to lock that key
    let stored_lock_value: Option<String> = redis_conn
        .get_key(&lock_key.clone().into())
        .await
        .map_err(|err| {
            tracing::error!(?err, "Failed to get lock key");
            errors::StorageError::RedisError(errors::RedisError::RedisConnectionError.into())
        })?;

    // An invoice's outcome releases the lock whether or not the invoice took it, so a lock that is
    // not there is nothing to release
    let Some(stored_lock_value) = stored_lock_value else {
        tracing::debug!(connector_customer_id, "No customer lock to release");
        return Ok(false);
    };

    Some(stored_lock_value)
        .filter(|locked_value| locked_value == payment_id.get_string_repr())
        .ok_or_else(|| {
            tracing::warn!(
                connector_customer_id = %connector_customer_id,
                payment_id = %payment_id.get_string_repr(),
                "Unlock attempt by non-lock owner",
            );
            errors::StorageError::RedisError(errors::RedisError::DeleteFailed.into())
        })?;

    match redis_conn.delete_key(&lock_key.into()).await {
        Ok(DelReply::KeyDeleted) => {
            tracing::debug!(
                connector_customer_id = connector_customer_id,
                "Connector customer unlocked"
            );
            Ok(true)
        }
        Ok(DelReply::KeyNotDeleted) => {
            tracing::debug!("Tried to unlock a stream which is already unlocked");
            Ok(false)
        }
        Err(err) => {
            tracing::error!(?err, "Failed to delete lock key");
            Ok(false)
        }
    }
}
