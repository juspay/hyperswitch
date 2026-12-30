//! The customer's tokens in Redis: one hash per customer, one JSON value per token.

use std::collections::HashMap;

use common_utils::errors::CustomResult;
use error_stack::ResultExt;
use router_env::{instrument, logger, tracing};
use time::PrimitiveDateTime;

use super::{
    token_event::{self, TokenEvent},
    LastTransactionDetails, PaymentProcessorTokenStatus,
};
use crate::{db::errors, SessionState};

pub(super) fn get_connector_customer_tokens_key(connector_customer_id: &str) -> String {
    format!("customer:{connector_customer_id}:tokens")
}

/// Get all payment processor tokens for a connector customer
#[instrument(skip_all)]
pub(super) async fn get_connector_customer_payment_processor_tokens(
    state: &SessionState,
    connector_customer_id: &str,
) -> CustomResult<HashMap<String, PaymentProcessorTokenStatus>, errors::StorageError> {
    let redis_conn =
        state
            .store
            .get_redis_conn()
            .change_context(errors::StorageError::RedisError(
                errors::RedisError::RedisConnectionError.into(),
            ))?;
    let tokens_key = get_connector_customer_tokens_key(connector_customer_id);

    let get_hash_err =
        errors::StorageError::RedisError(errors::RedisError::GetHashFieldFailed.into());

    let payment_processor_tokens: HashMap<String, String> = redis_conn
        .get_hash_fields(&tokens_key.into())
        .await
        .change_context(get_hash_err)?;

    let payment_processor_token_info_map: HashMap<String, PaymentProcessorTokenStatus> =
        payment_processor_tokens
            .into_iter()
            .filter_map(|(token_id, token_data)| {
                match serde_json::from_str::<PaymentProcessorTokenStatus>(&token_data) {
                    Ok(token_status) => Some((token_id, token_status)),
                    Err(err) => {
                        tracing::warn!(
                            connector_customer_id = %connector_customer_id,
                            token_id = %token_id,
                            error = %err,
                            "Failed to deserialize token data, skipping",
                        );
                        None
                    }
                }
            })
            .collect();
    tracing::debug!(
        connector_customer_id = connector_customer_id,
        "Fetched payment processor tokens",
    );

    Ok(payment_processor_token_info_map)
}

/// Update connector customer payment processor tokens or add if doesn't exist
#[instrument(skip_all)]
pub(super) async fn update_or_add_connector_customer_payment_processor_tokens(
    state: &SessionState,
    connector_customer_id: &str,
    payment_processor_token_info_map: HashMap<String, PaymentProcessorTokenStatus>,
) -> CustomResult<(), errors::StorageError> {
    let redis_conn =
        state
            .store
            .get_redis_conn()
            .change_context(errors::StorageError::RedisError(
                errors::RedisError::RedisConnectionError.into(),
            ))?;
    let tokens_key = get_connector_customer_tokens_key(connector_customer_id);

    // allocate capacity up-front to avoid rehashing
    let mut serialized_payment_processor_tokens: HashMap<String, String> =
        HashMap::with_capacity(payment_processor_token_info_map.len());

    // serialize all tokens, preserving explicit error handling and attachable diagnostics
    for (payment_processor_token_id, payment_processor_token_status) in
        payment_processor_token_info_map
    {
        // This write does not save the token to the token table, so it drops the marker a
        // token-table write left
        let payment_processor_token_status = PaymentProcessorTokenStatus {
            is_saved_in_token_table: None,
            ..payment_processor_token_status
        };
        let serialized = serde_json::to_string(&payment_processor_token_status)
            .change_context(errors::StorageError::SerializationFailed)
            .attach_printable("Failed to serialize token status")?;

        serialized_payment_processor_tokens.insert(payment_processor_token_id, serialized);
    }
    let seconds = &state.conf.revenue_recovery.redis_ttl_in_seconds;

    // Convert HashMap to Vec for hset_multiple
    let items: Vec<_> = serialized_payment_processor_tokens.into_iter().collect();

    // Update or add tokens
    redis_conn
        .set_hash_fields(&tokens_key.into(), items, Some(*seconds))
        .await
        .change_context(errors::StorageError::RedisError(
            errors::RedisError::SetHashFieldFailed.into(),
        ))?;

    tracing::info!(
        connector_customer_id = %connector_customer_id,
        "Successfully updated or added customer tokens",
    );

    Ok(())
}

// Get payment processor token using token id
#[instrument(skip_all)]
pub(super) async fn get_payment_processor_token_using_token_id(
    state: &SessionState,
    connector_customer_id: &str,
    payment_processor_token: &str,
) -> CustomResult<Option<PaymentProcessorTokenStatus>, errors::StorageError> {
    // Get all tokens for the customer
    let tokens_map =
        get_connector_customer_payment_processor_tokens(state, connector_customer_id).await?;
    let token_details = tokens_map.get(payment_processor_token).cloned();

    tracing::debug!(
        token_found = token_details.is_some(),
        customer_id = connector_customer_id,
        "Fetched payment processor token & Checked existence ",
    );

    Ok(token_details)
}

/// Stores what `event` did to the customer's tokens. Each write reads the tokens again and writes
/// back only the tokens it changed.
pub(super) async fn record(
    state: &SessionState,
    connector_customer_id: &str,
    event: TokenEvent,
) -> CustomResult<(), errors::StorageError> {
    match event {
        TokenEvent::TransactionReported(reported_transaction) => {
            upsert_payment_processor_token(
                state,
                connector_customer_id,
                reported_transaction.to_token(),
                reported_transaction.merchant_transaction,
            )
            .await
        }
        TokenEvent::Charged {
            payment_processor_token,
            merchant_transaction,
        } => {
            update_payment_processor_token_after_transaction(
                state,
                connector_customer_id,
                None,
                None,
                merchant_transaction,
                payment_processor_token.as_deref(),
            )
            .await
        }
        TokenEvent::Declined {
            payment_processor_token,
            error_code,
            is_hard_decline,
            transaction,
        } => {
            update_payment_processor_token_after_transaction(
                state,
                connector_customer_id,
                error_code,
                is_hard_decline,
                Some(transaction),
                payment_processor_token.as_deref(),
            )
            .await
        }
        TokenEvent::RetryScheduled {
            payment_processor_token,
            scheduled_at,
            decision_threshold,
        } => {
            update_payment_processor_tokens_schedule_time_to_none(state, connector_customer_id)
                .await?;
            update_payment_processor_token_schedule_time(
                state,
                connector_customer_id,
                &payment_processor_token,
                Some(scheduled_at),
                decision_threshold,
            )
            .await
        }
        TokenEvent::ScheduleCleared {
            payment_processor_token,
        } => {
            update_payment_processor_token_schedule_time(
                state,
                connector_customer_id,
                &payment_processor_token,
                None,
                None,
            )
            .await
        }
        TokenEvent::TokenReplaced {
            replaced_token,
            new_token_details,
            attempt_id,
            new_card_info,
        } => {
            upsert_payment_processor_token(
                state,
                connector_customer_id,
                token_event::deactivated_token(&replaced_token),
                None,
            )
            .await?;
            logger::info!("Successfully deactivated old token.");

            upsert_payment_processor_token(
                state,
                connector_customer_id,
                token_event::replacing_token(
                    &replaced_token,
                    new_token_details,
                    attempt_id,
                    new_card_info,
                ),
                None,
            )
            .await?;
            logger::info!("Successfully updated token with new token information.");
            Ok(())
        }
        TokenEvent::ExpiryUpdated {
            card,
            updated_mandate_details,
        } => {
            upsert_payment_processor_token(
                state,
                connector_customer_id,
                token_event::token_with_updated_expiry(&card, &updated_mandate_details),
                None,
            )
            .await?;
            logger::info!("Successfully updated token expiry information.");
            Ok(())
        }
    }
}

// Upsert payment processor token. For a stored token, `daily_retry_history` of `token_data` is
// added to what it holds.
#[instrument(skip_all)]
async fn upsert_payment_processor_token(
    state: &SessionState,
    connector_customer_id: &str,
    token_data: PaymentProcessorTokenStatus,
    last_transaction: Option<LastTransactionDetails>,
) -> CustomResult<(), errors::StorageError> {
    let mut token_map =
        get_connector_customer_payment_processor_tokens(state, connector_customer_id).await?;

    let token_id = token_data
        .payment_processor_token_details
        .payment_processor_token
        .clone();

    token_event::upsert_token(&mut token_map, token_data, last_transaction);

    // Only this token is written back, so a write to another token of the customer made since
    // the read is not overwritten.
    update_or_add_connector_customer_payment_processor_tokens(
        state,
        connector_customer_id,
        token_map.remove_entry(&token_id).into_iter().collect(),
    )
    .await?;
    tracing::debug!(
        connector_customer_id = connector_customer_id,
        "Upsert payment processor tokens",
    );

    Ok(())
}

// Update a token's record after a transaction on it: error code, decline flag, retry history
// and last transaction
#[instrument(skip_all)]
async fn update_payment_processor_token_after_transaction(
    state: &SessionState,
    connector_customer_id: &str,
    error_code: Option<String>,
    is_hard_decline: Option<bool>,
    last_transaction: Option<LastTransactionDetails>,
    payment_processor_token_id: Option<&str>,
) -> CustomResult<(), errors::StorageError> {
    let updated_token = match payment_processor_token_id {
        Some(token_id) => {
            get_connector_customer_payment_processor_tokens(state, connector_customer_id)
                .await?
                .values()
                .find(|status| {
                    status
                        .payment_processor_token_details
                        .payment_processor_token
                        == token_id
                })
                .map(|status| {
                    token_event::token_after_transaction(
                        status,
                        error_code,
                        is_hard_decline,
                        last_transaction,
                    )
                })
        }
        None => None,
    };

    match updated_token {
        Some(token) => {
            let mut tokens_map = HashMap::new();
            tokens_map.insert(
                token
                    .payment_processor_token_details
                    .payment_processor_token
                    .clone(),
                token.clone(),
            );

            update_or_add_connector_customer_payment_processor_tokens(
                state,
                connector_customer_id,
                tokens_map,
            )
            .await?;
            tracing::debug!(
                connector_customer_id = connector_customer_id,
                "Updated payment processor tokens with error code",
            );
            Ok(())
        }
        None => {
            tracing::debug!(
                connector_customer_id = connector_customer_id,
                "No Token found with token id to update error code",
            );
            Ok(())
        }
    }
}

// Update all payment processor token schedule time to None
#[instrument(skip_all)]
async fn update_payment_processor_tokens_schedule_time_to_none(
    state: &SessionState,
    connector_customer_id: &str,
) -> CustomResult<(), errors::StorageError> {
    let tokens_map =
        get_connector_customer_payment_processor_tokens(state, connector_customer_id).await?;

    let mut updated_tokens_map = HashMap::new();

    for (token_id, status) in tokens_map {
        let updated_status = token_event::token_with_schedule(&status, None, None);
        updated_tokens_map.insert(token_id, updated_status);
    }

    update_or_add_connector_customer_payment_processor_tokens(
        state,
        connector_customer_id,
        updated_tokens_map,
    )
    .await?;

    tracing::debug!(
        connector_customer_id = connector_customer_id,
        "Updated all payment processor tokens schedule time to None",
    );

    Ok(())
}

// Update payment processor token schedule time
#[instrument(skip_all)]
async fn update_payment_processor_token_schedule_time(
    state: &SessionState,
    connector_customer_id: &str,
    payment_processor_token: &str,
    schedule_time: Option<PrimitiveDateTime>,
    decision_threshold: Option<f64>,
) -> CustomResult<(), errors::StorageError> {
    let updated_token =
        get_connector_customer_payment_processor_tokens(state, connector_customer_id)
            .await?
            .values()
            .find(|status| {
                status
                    .payment_processor_token_details
                    .payment_processor_token
                    == payment_processor_token
            })
            .map(|status| {
                token_event::token_with_schedule(status, schedule_time, decision_threshold)
            });

    match updated_token {
        Some(token) => {
            let mut tokens_map = HashMap::new();
            tokens_map.insert(
                token
                    .payment_processor_token_details
                    .payment_processor_token
                    .clone(),
                token.clone(),
            );
            update_or_add_connector_customer_payment_processor_tokens(
                state,
                connector_customer_id,
                tokens_map,
            )
            .await?;
            tracing::debug!(
                connector_customer_id = connector_customer_id,
                "Updated payment processor tokens with schedule time",
            );
            Ok(())
        }
        None => {
            tracing::debug!(
                connector_customer_id = connector_customer_id,
                "Payment processor tokens not found",
            );
            Ok(())
        }
    }
}
