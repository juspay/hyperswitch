//! The customer's tokens in table mode: each token's details and last transaction in the token
//! table, and its 30-day retry history in a redis key of the token's own.
//! Schedules, declines, error codes and account updates are not stored.

use std::collections::HashMap;

use common_utils::{date_time, errors::CustomResult};
use error_stack::ResultExt;
use hyperswitch_domain_models::revenue_recovery::payment_processor_token::{
    CardMetadata, PaymentInstrumentMetadata, RevenueRecoveryPaymentProcessorToken,
    RevenueRecoveryPaymentProcessorTokenNew,
};
use redis_interface::RedisConnectionWithContext;
use router_env::{instrument, logger, tracing};
use time::PrimitiveDateTime;

use super::{
    store::TokenOwner,
    token,
    token_event::{self, TokenEvent},
    LastTransactionDetails, PaymentProcessorTokenDetails, PaymentProcessorTokenStatus,
};
use crate::{db::errors, SessionState};

/// A token's retry count per hour over the last 30 days
type RetryHistory = HashMap<PrimitiveDateTime, i32>;

/// The redis key that holds the token's retry history, such as
/// `customer:{merchant_id}:{connector_customer_id}:{payment_processor_token}:retry_history`
fn retry_history_key(owner: &TokenOwner<'_>, payment_processor_token: &str) -> String {
    format!(
        "customer:{}:{}:{}:retry_history",
        owner.merchant_id.get_string_repr(),
        owner.connector_customer_id,
        payment_processor_token
    )
}

/// All of the customer's tokens, by payment processor token
#[instrument(skip_all)]
pub(super) async fn load(
    state: &SessionState,
    owner: &TokenOwner<'_>,
) -> CustomResult<HashMap<String, PaymentProcessorTokenStatus>, errors::StorageError> {
    let rows = state
        .store
        .get_revenue_recovery_payment_processor_token_store()
        .list_revenue_recovery_payment_processor_tokens(
            owner.merchant_id,
            owner.connector_customer_id,
        )
        .await?;
    let payment_processor_tokens: Vec<&str> = rows
        .iter()
        .map(|row| row.payment_processor_token.as_str())
        .collect();
    let retry_histories = read_retry_histories(state, owner, &payment_processor_tokens).await?;

    Ok(rows
        .into_iter()
        .zip(retry_histories)
        .map(|(row, retry_history)| {
            (
                row.payment_processor_token.clone(),
                token_from_row(row, retry_history),
            )
        })
        .collect())
}

/// Stores what `event` did to the customer's tokens. Only a reported transaction, a charge and a
/// decline change what table mode stores.
pub(super) async fn record(
    state: &SessionState,
    owner: &TokenOwner<'_>,
    event: TokenEvent,
) -> CustomResult<(), errors::StorageError> {
    match event {
        TokenEvent::TransactionReported(reported_transaction) => {
            let reported_token = reported_transaction.to_token();
            upsert_token(
                state,
                owner,
                reported_token,
                reported_transaction.merchant_transaction,
            )
            .await
        }
        TokenEvent::Charged {
            payment_processor_token,
            merchant_transaction,
        } => {
            update_token_after_transaction(
                state,
                owner,
                payment_processor_token.as_deref(),
                None,
                None,
                merchant_transaction,
            )
            .await
        }
        TokenEvent::Declined {
            payment_processor_token,
            error_code,
            is_hard_decline,
            transaction,
        } => {
            update_token_after_transaction(
                state,
                owner,
                payment_processor_token.as_deref(),
                error_code,
                is_hard_decline,
                Some(transaction),
            )
            .await
        }
        TokenEvent::RetryScheduled { .. }
        | TokenEvent::ScheduleCleared { .. }
        | TokenEvent::TokenReplaced { .. }
        | TokenEvent::ExpiryUpdated { .. } => {
            logger::debug!(
                connector_customer_id = owner.connector_customer_id,
                "Token table mode stores no schedule or account update; event not recorded",
            );
            Ok(())
        }
    }
}

/// Adds the reported token to the customer's tokens, or merges it into the stored one as
/// `token_event::upsert_token` does
async fn upsert_token(
    state: &SessionState,
    owner: &TokenOwner<'_>,
    reported_token: PaymentProcessorTokenStatus,
    merchant_transaction: Option<LastTransactionDetails>,
) -> CustomResult<(), errors::StorageError> {
    let payment_processor_token = reported_token
        .payment_processor_token_details
        .payment_processor_token
        .clone();
    let mut tokens: HashMap<String, PaymentProcessorTokenStatus> =
        find_token(state, owner, &payment_processor_token)
            .await?
            .map(|stored_token| (payment_processor_token.clone(), stored_token))
            .into_iter()
            .collect();

    token_event::upsert_token(&mut tokens, reported_token, merchant_transaction);

    match tokens.remove(&payment_processor_token) {
        Some(upserted_token) => save_token(state, owner, &upserted_token).await,
        None => Ok(()),
    }
}

/// Counts a transaction on the token as `token_event::token_after_transaction` does. A token that
/// is not known, or not stored, changes nothing.
async fn update_token_after_transaction(
    state: &SessionState,
    owner: &TokenOwner<'_>,
    payment_processor_token: Option<&str>,
    error_code: Option<String>,
    is_hard_decline: Option<bool>,
    transaction: Option<LastTransactionDetails>,
) -> CustomResult<(), errors::StorageError> {
    let stored_token = match payment_processor_token {
        Some(payment_processor_token) => find_token(state, owner, payment_processor_token).await?,
        None => None,
    };
    let Some(stored_token) = stored_token else {
        logger::debug!(
            connector_customer_id = owner.connector_customer_id,
            "No stored token to count the transaction on",
        );
        return Ok(());
    };

    let updated_token = token_event::token_after_transaction(
        &stored_token,
        error_code,
        is_hard_decline,
        transaction,
    );
    save_token(state, owner, &updated_token).await
}

/// The customer's token with this payment processor token, if the table holds it
async fn find_token(
    state: &SessionState,
    owner: &TokenOwner<'_>,
    payment_processor_token: &str,
) -> CustomResult<Option<PaymentProcessorTokenStatus>, errors::StorageError> {
    let row = state
        .store
        .get_revenue_recovery_payment_processor_token_store()
        .find_revenue_recovery_payment_processor_token(
            owner.merchant_id,
            owner.connector_customer_id,
            payment_processor_token,
        )
        .await?;
    let Some(row) = row else {
        return Ok(None);
    };

    let retry_history = read_retry_history(state, owner, payment_processor_token).await?;
    Ok(Some(token_from_row(row, retry_history)))
}

/// Writes the token's row, then its retry history
async fn save_token(
    state: &SessionState,
    owner: &TokenOwner<'_>,
    token: &PaymentProcessorTokenStatus,
) -> CustomResult<(), errors::StorageError> {
    state
        .store
        .get_revenue_recovery_payment_processor_token_store()
        .upsert_revenue_recovery_payment_processor_tokens(vec![row_from_token(owner, token)])
        .await?;

    write_retry_history(
        state,
        owner,
        &token
            .payment_processor_token_details
            .payment_processor_token,
        &token.daily_retry_history,
    )
    .await
}

/// The token a row and its retry history make. What the table does not store is `None`, and every
/// stored token is active.
fn token_from_row(
    row: RevenueRecoveryPaymentProcessorToken,
    retry_history: RetryHistory,
) -> PaymentProcessorTokenStatus {
    PaymentProcessorTokenStatus {
        payment_processor_token_details: token_details(
            row.payment_processor_token,
            row.payment_instrument_metadata,
        ),
        inserted_by_attempt_id: None,
        error_code: None,
        daily_retry_history: retry_history,
        scheduled_at: None,
        is_hard_decline: None,
        modified_at: Some(row.modified_at),
        is_active: Some(true),
        account_update_history: None,
        decision_threshold: None,
        last_transaction_details: row.last_transaction_details,
    }
}

/// The row that saves the token. The table keeps a stored row's `created_at`.
fn row_from_token(
    owner: &TokenOwner<'_>,
    token: &PaymentProcessorTokenStatus,
) -> RevenueRecoveryPaymentProcessorTokenNew {
    let now = date_time::now();
    let details = &token.payment_processor_token_details;
    RevenueRecoveryPaymentProcessorTokenNew {
        merchant_id: owner.merchant_id.clone(),
        payment_processor_customer_id: owner.connector_customer_id.to_owned(),
        payment_processor_token: details.payment_processor_token.clone(),
        payment_instrument_metadata: Some(PaymentInstrumentMetadata::Card(card_metadata(details))),
        last_transaction_details: token.last_transaction_details,
        created_at: now,
        modified_at: token.modified_at.unwrap_or(now),
    }
}

/// The token's card details as the table stores them
fn card_metadata(details: &PaymentProcessorTokenDetails) -> CardMetadata {
    CardMetadata {
        expiry_month: details.expiry_month.clone(),
        expiry_year: details.expiry_year.clone(),
        card_issuer: details.card_issuer.clone(),
        last_four_digits: details.last_four_digits.clone(),
        card_network: details.card_network.clone(),
        card_type: details.card_type.clone(),
        card_isin: details.card_isin.clone(),
    }
}

/// The token's details from its row; a row without card details gives none
fn token_details(
    payment_processor_token: String,
    payment_instrument_metadata: Option<PaymentInstrumentMetadata>,
) -> PaymentProcessorTokenDetails {
    let card = payment_instrument_metadata.map(|metadata| match metadata {
        PaymentInstrumentMetadata::Card(card) => card,
    });
    PaymentProcessorTokenDetails {
        payment_processor_token,
        expiry_month: card.as_ref().and_then(|card| card.expiry_month.clone()),
        expiry_year: card.as_ref().and_then(|card| card.expiry_year.clone()),
        card_issuer: card.as_ref().and_then(|card| card.card_issuer.clone()),
        last_four_digits: card.as_ref().and_then(|card| card.last_four_digits.clone()),
        card_network: card.as_ref().and_then(|card| card.card_network.clone()),
        card_type: card.as_ref().and_then(|card| card.card_type.clone()),
        card_isin: card.and_then(|card| card.card_isin),
    }
}

/// The redis connection the retry histories are kept on
fn redis_connection(
    state: &SessionState,
) -> CustomResult<RedisConnectionWithContext, errors::StorageError> {
    state
        .store
        .get_redis_conn()
        .change_context(errors::StorageError::RedisError(
            errors::RedisError::RedisConnectionError.into(),
        ))
}

/// The retry history of each of `payment_processor_tokens`, in the same order, read in one redis
/// call. A history that is not stored, or does not parse, is read as empty.
async fn read_retry_histories(
    state: &SessionState,
    owner: &TokenOwner<'_>,
    payment_processor_tokens: &[&str],
) -> CustomResult<Vec<RetryHistory>, errors::StorageError> {
    let keys: Vec<_> = payment_processor_tokens
        .iter()
        .map(|payment_processor_token| retry_history_key(owner, payment_processor_token).into())
        .collect();
    let stored_histories: Vec<Option<String>> = redis_connection(state)?
        .get_multiple_keys(&keys)
        .await
        .change_context(errors::StorageError::RedisError(
            errors::RedisError::GetFailed.into(),
        ))?;

    Ok(payment_processor_tokens
        .iter()
        .zip(stored_histories)
        .map(|(payment_processor_token, stored_history)| {
            stored_history
                .map(|stored_history| parse_retry_history(payment_processor_token, &stored_history))
                .unwrap_or_default()
        })
        .collect())
}

/// The token's retry history: empty when none is stored, or when it does not parse
async fn read_retry_history(
    state: &SessionState,
    owner: &TokenOwner<'_>,
    payment_processor_token: &str,
) -> CustomResult<RetryHistory, errors::StorageError> {
    let stored_history: Option<String> = redis_connection(state)?
        .get_key(&retry_history_key(owner, payment_processor_token).into())
        .await
        .change_context(errors::StorageError::RedisError(
            errors::RedisError::GetFailed.into(),
        ))?;

    Ok(stored_history
        .map(|stored_history| parse_retry_history(payment_processor_token, &stored_history))
        .unwrap_or_default())
}

/// A stored retry history, or an empty one when it does not parse
fn parse_retry_history(payment_processor_token: &str, stored_history: &str) -> RetryHistory {
    token::parse_datetime_key(&mut serde_json::Deserializer::from_str(stored_history))
        .inspect_err(|error| {
            tracing::warn!(
                payment_processor_token,
                %error,
                "Token retry history does not parse; reading it as empty",
            );
        })
        .unwrap_or_default()
}

/// Writes the token's retry history, renewing its expiry
async fn write_retry_history(
    state: &SessionState,
    owner: &TokenOwner<'_>,
    payment_processor_token: &str,
    retry_history: &RetryHistory,
) -> CustomResult<(), errors::StorageError> {
    let serialized_history = serde_json::to_string(retry_history)
        .change_context(errors::StorageError::SerializationFailed)
        .attach_printable("Failed to serialize token retry history")?;
    let ttl_in_seconds = state.conf.revenue_recovery.redis_ttl_in_seconds;

    redis_connection(state)?
        .set_key_with_expiry(
            &retry_history_key(owner, payment_processor_token).into(),
            serialized_history,
            ttl_in_seconds,
        )
        .await
        .change_context(errors::StorageError::RedisError(
            errors::RedisError::SetExFailed.into(),
        ))
}
