use std::collections::HashMap;

use common_utils::{date_time, errors::CustomResult};
use error_stack::ResultExt;
use router_env::{instrument, logger, tracing};
use time::{PrimitiveDateTime, Time};

use super::{
    retry_window, LastTransactionDetails, PaymentProcessorTokenStatus,
    PaymentProcessorTokenWithRetryInfo,
};
use crate::{db::errors, types::storage::enums::RevenueRecoveryAlgorithmType, SessionState};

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

/// Redis-based token management struct
pub struct RedisTokenManager;

impl RedisTokenManager {
    pub async fn get_connector_customer_payment_processor_tokens(
        state: &SessionState,
        connector_customer_id: &str,
    ) -> CustomResult<HashMap<String, PaymentProcessorTokenStatus>, errors::StorageError> {
        get_connector_customer_payment_processor_tokens(state, connector_customer_id).await
    }

    /// Update connector customer payment processor tokens or add if doesn't exist
    #[instrument(skip_all)]
    pub async fn update_or_add_connector_customer_payment_processor_tokens(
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

    // Upsert payment processor token. For a stored token, `daily_retry_history` of `token_data` is
    // added to what it holds.
    #[instrument(skip_all)]
    pub async fn upsert_payment_processor_token(
        state: &SessionState,
        connector_customer_id: &str,
        token_data: PaymentProcessorTokenStatus,
        last_transaction: Option<LastTransactionDetails>,
    ) -> CustomResult<bool, errors::StorageError> {
        let mut token_map =
            Self::get_connector_customer_payment_processor_tokens(state, connector_customer_id)
                .await?;

        let token_id = token_data
            .payment_processor_token_details
            .payment_processor_token
            .clone();
        let was_existing = token_map.contains_key(&token_id);

        let error_code = token_data.error_code.clone();

        let last_external_attempt_at = token_data.modified_at;

        let now_utc = date_time::now().assume_utc();
        let reference_time = PrimitiveDateTime::new(
            now_utc.date(),
            Time::from_hms(now_utc.hour(), 0, 0).unwrap_or(Time::MIDNIGHT),
        );

        token_map
            .get_mut(&token_id)
            .map(|existing_token| {
                retry_window::normalize_retry_window(existing_token, reference_time);

                for (date, &value) in &token_data.daily_retry_history {
                    existing_token
                        .daily_retry_history
                        .entry(*date)
                        .and_modify(|v| *v += value)
                        .or_insert(value);
                }
                existing_token.account_update_history = token_data.account_update_history.clone();
                // Keep the stored network when the incoming data does not carry one, as the retry
                // config and gsm lookups read it back from here.
                let card_network = token_data
                    .payment_processor_token_details
                    .card_network
                    .clone()
                    .or_else(|| {
                        existing_token
                            .payment_processor_token_details
                            .card_network
                            .clone()
                    });
                // The same for the issuer and funding type, which the retry stats are keyed on.
                let card_issuer = token_data
                    .payment_processor_token_details
                    .card_issuer
                    .clone()
                    .or_else(|| {
                        existing_token
                            .payment_processor_token_details
                            .card_issuer
                            .clone()
                    });
                let card_type = token_data
                    .payment_processor_token_details
                    .card_type
                    .clone()
                    .or_else(|| {
                        existing_token
                            .payment_processor_token_details
                            .card_type
                            .clone()
                    });
                existing_token.payment_processor_token_details =
                    token_data.payment_processor_token_details.clone();
                existing_token.payment_processor_token_details.card_network = card_network;
                existing_token.payment_processor_token_details.card_issuer = card_issuer;
                existing_token.payment_processor_token_details.card_type = card_type;

                existing_token.record_merchant_transaction(last_transaction);

                existing_token
                    .modified_at
                    .zip(last_external_attempt_at)
                    .and_then(|(existing_token_modified_at, last_external_attempt_at)| {
                        (last_external_attempt_at > existing_token_modified_at)
                            .then_some(last_external_attempt_at)
                    })
                    .or_else(|| {
                        existing_token
                            .modified_at
                            .is_none()
                            .then_some(last_external_attempt_at)
                            .flatten()
                    })
                    .map(|last_external_attempt_at| {
                        existing_token.modified_at = Some(last_external_attempt_at);
                        existing_token.error_code = error_code;
                        existing_token.is_hard_decline = token_data.is_hard_decline;
                        token_data
                            .is_active
                            .map(|is_active| existing_token.is_active = Some(is_active));
                    });
            })
            .or_else(|| {
                let mut new_token = PaymentProcessorTokenStatus {
                    last_transaction_details: None,
                    ..token_data
                };
                new_token.record_merchant_transaction(last_transaction);
                token_map.insert(token_id.clone(), new_token);
                None
            });

        // Only this card is written back, so a write to another card of the customer made since
        // the read is not overwritten.
        Self::update_or_add_connector_customer_payment_processor_tokens(
            state,
            connector_customer_id,
            token_map.remove_entry(&token_id).into_iter().collect(),
        )
        .await?;
        tracing::debug!(
            connector_customer_id = connector_customer_id,
            "Upsert payment processor tokens",
        );

        Ok(!was_existing)
    }

    // Update a card's record after a transaction on it: error code, decline flag, retry history
    // and last transaction
    #[instrument(skip_all)]
    pub async fn update_payment_processor_token_after_transaction(
        state: &SessionState,
        connector_customer_id: &str,
        error_code: &Option<String>,
        is_hard_decline: &Option<bool>,
        last_transaction: Option<LastTransactionDetails>,
        payment_processor_token_id: Option<&str>,
    ) -> CustomResult<bool, errors::StorageError> {
        let now_utc = date_time::now().assume_utc();
        let reference_time = PrimitiveDateTime::new(
            now_utc.date(),
            Time::from_hms(now_utc.hour(), 0, 0).unwrap_or(Time::MIDNIGHT),
        );
        let updated_token = match payment_processor_token_id {
            Some(token_id) => {
                Self::get_connector_customer_payment_processor_tokens(state, connector_customer_id)
                    .await?
                    .values()
                    .find(|status| {
                        status
                            .payment_processor_token_details
                            .payment_processor_token
                            == token_id
                    })
                    .map(|status| {
                        let mut token = PaymentProcessorTokenStatus {
                            error_code: error_code.clone(),
                            scheduled_at: None,
                            is_hard_decline: *is_hard_decline,
                            modified_at: Some(date_time::now()),
                            ..status.clone()
                        };
                        token.record_merchant_transaction(last_transaction);
                        token
                    })
            }
            None => None,
        };

        match updated_token {
            Some(mut token) => {
                retry_window::normalize_retry_window(&mut token, reference_time);

                match token.error_code {
                    None => token.daily_retry_history.clear(),
                    Some(_) => {
                        let current_count = token
                            .daily_retry_history
                            .get(&reference_time)
                            .copied()
                            .unwrap_or(retry_window::INITIAL_RETRY_COUNT);
                        token
                            .daily_retry_history
                            .insert(reference_time, current_count + 1);
                    }
                }

                let mut tokens_map = HashMap::new();
                tokens_map.insert(
                    token
                        .payment_processor_token_details
                        .payment_processor_token
                        .clone(),
                    token.clone(),
                );

                Self::update_or_add_connector_customer_payment_processor_tokens(
                    state,
                    connector_customer_id,
                    tokens_map,
                )
                .await?;
                tracing::debug!(
                    connector_customer_id = connector_customer_id,
                    "Updated payment processor tokens with error code",
                );
                Ok(true)
            }
            None => {
                tracing::debug!(
                    connector_customer_id = connector_customer_id,
                    "No Token found with token id to update error code",
                );
                Ok(false)
            }
        }
    }

    // Update all payment processor token schedule time to None
    #[instrument(skip_all)]
    pub async fn update_payment_processor_tokens_schedule_time_to_none(
        state: &SessionState,
        connector_customer_id: &str,
    ) -> CustomResult<(), errors::StorageError> {
        let tokens_map =
            Self::get_connector_customer_payment_processor_tokens(state, connector_customer_id)
                .await?;

        let mut updated_tokens_map = HashMap::new();

        for (token_id, status) in tokens_map {
            let updated_status = PaymentProcessorTokenStatus {
                payment_processor_token_details: status.payment_processor_token_details.clone(),
                inserted_by_attempt_id: status.inserted_by_attempt_id.clone(),
                error_code: status.error_code.clone(),
                daily_retry_history: status.daily_retry_history.clone(),
                scheduled_at: None,
                is_hard_decline: status.is_hard_decline,
                modified_at: Some(date_time::now()),
                is_active: status.is_active,
                account_update_history: status.account_update_history.clone(),
                decision_threshold: status.decision_threshold,
                last_transaction_details: status.last_transaction_details,
            };
            updated_tokens_map.insert(token_id, updated_status);
        }

        Self::update_or_add_connector_customer_payment_processor_tokens(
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
    pub async fn update_payment_processor_token_schedule_time(
        state: &SessionState,
        connector_customer_id: &str,
        payment_processor_token: &str,
        schedule_time: Option<PrimitiveDateTime>,
        decision_threshold: Option<f64>,
    ) -> CustomResult<bool, errors::StorageError> {
        let updated_token =
            Self::get_connector_customer_payment_processor_tokens(state, connector_customer_id)
                .await?
                .values()
                .find(|status| {
                    status
                        .payment_processor_token_details
                        .payment_processor_token
                        == payment_processor_token
                })
                .map(|status| PaymentProcessorTokenStatus {
                    payment_processor_token_details: status.payment_processor_token_details.clone(),
                    inserted_by_attempt_id: status.inserted_by_attempt_id.clone(),
                    error_code: status.error_code.clone(),
                    daily_retry_history: status.daily_retry_history.clone(),
                    scheduled_at: schedule_time,
                    is_hard_decline: status.is_hard_decline,
                    modified_at: Some(date_time::now()),
                    is_active: status.is_active,
                    account_update_history: status.account_update_history.clone(),
                    decision_threshold: decision_threshold.or(status.decision_threshold),
                    last_transaction_details: status.last_transaction_details,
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
                Self::update_or_add_connector_customer_payment_processor_tokens(
                    state,
                    connector_customer_id,
                    tokens_map,
                )
                .await?;
                tracing::debug!(
                    connector_customer_id = connector_customer_id,
                    "Updated payment processor tokens with schedule time",
                );
                Ok(true)
            }
            None => {
                tracing::debug!(
                    connector_customer_id = connector_customer_id,
                    "Payment processor tokens not found",
                );
                Ok(false)
            }
        }
    }

    // Get payment processor token with schedule time
    #[instrument(skip_all)]
    pub async fn get_payment_processor_token_with_schedule_time(
        state: &SessionState,
        connector_customer_id: &str,
    ) -> CustomResult<Option<PaymentProcessorTokenStatus>, errors::StorageError> {
        let tokens =
            Self::get_connector_customer_payment_processor_tokens(state, connector_customer_id)
                .await?;

        let scheduled_token = tokens
            .values()
            .find(|status| status.scheduled_at.is_some())
            .cloned();

        tracing::debug!(
            connector_customer_id = connector_customer_id,
            "Fetched payment processor token with schedule time",
        );

        Ok(scheduled_token)
    }

    // Get payment processor token using token id
    #[instrument(skip_all)]
    pub async fn get_payment_processor_token_using_token_id(
        state: &SessionState,
        connector_customer_id: &str,
        payment_processor_token: &str,
    ) -> CustomResult<Option<PaymentProcessorTokenStatus>, errors::StorageError> {
        // Get all tokens for the customer
        let tokens_map =
            Self::get_connector_customer_payment_processor_tokens(state, connector_customer_id)
                .await?;
        let token_details = tokens_map.get(payment_processor_token).cloned();

        tracing::debug!(
            token_found = token_details.is_some(),
            customer_id = connector_customer_id,
            "Fetched payment processor token & Checked existence ",
        );

        Ok(token_details)
    }

    /// The card's last MIT transaction when it failed; `None` otherwise or when it can't be read.
    pub async fn get_last_mit_failure(
        state: &SessionState,
        connector_customer_id: &str,
        payment_processor_token: Option<&str>,
    ) -> Option<LastTransactionDetails> {
        let payment_processor_token = payment_processor_token?;
        Self::get_payment_processor_token_using_token_id(
            state,
            connector_customer_id,
            payment_processor_token,
        )
        .await
        .inspect_err(|error| {
            logger::warn!(?error, "Failed to read the card's last failure");
        })
        .ok()
        .flatten()
        .and_then(|token| token.last_transaction_details)
        .filter(|transaction| !transaction.is_success)
    }

    // Check if all tokens are hard declined or no token found for the customer
    #[instrument(skip_all)]
    pub async fn are_all_tokens_hard_declined(
        state: &SessionState,
        connector_customer_id: &str,
    ) -> CustomResult<bool, errors::StorageError> {
        let tokens_map =
            Self::get_connector_customer_payment_processor_tokens(state, connector_customer_id)
                .await?;
        let all_hard_declined = tokens_map
            .values()
            .all(|token| token.is_hard_decline.unwrap_or(false));

        tracing::debug!(
            connector_customer_id = connector_customer_id,
            all_hard_declined,
            "Checked if all tokens are hard declined or no token found for the customer",
        );

        Ok(all_hard_declined)
    }

    // Get the token this invoice last used, by id
    async fn get_invoice_token(
        state: &SessionState,
        connector_customer_id: &str,
        last_token_used: Option<&str>,
    ) -> CustomResult<Option<PaymentProcessorTokenStatus>, errors::StorageError> {
        match last_token_used {
            Some(token_id) => {
                Self::get_payment_processor_token_using_token_id(
                    state,
                    connector_customer_id,
                    token_id,
                )
                .await
            }
            None => Ok(None),
        }
    }

    // Get the token calculate picked for a retry, unless it has been hard declined since
    pub async fn get_retryable_token_using_token_id(
        state: &SessionState,
        connector_customer_id: &str,
        payment_processor_token: &str,
    ) -> CustomResult<Option<PaymentProcessorTokenStatus>, errors::StorageError> {
        let token = Self::get_payment_processor_token_using_token_id(
            state,
            connector_customer_id,
            payment_processor_token,
        )
        .await?;

        Self::discard_hard_declined_token(state, connector_customer_id, token).await
    }

    // Get token based on retry type, for an EXECUTE task queued before calculate recorded the
    // token it picked
    // The A/B and adaptive smart paths decide against the invoice's own token, so they resolve it
    // by id rather than the `scheduled_at` marker, which only the decider writes and is shared
    // across invoices.
    pub async fn get_token_based_on_retry_type(
        state: &SessionState,
        connector_customer_id: &str,
        retry_algorithm_type: RevenueRecoveryAlgorithmType,
        last_token_used: Option<&str>,
        smart_retry_uses_invoice_token: bool,
    ) -> CustomResult<Option<PaymentProcessorTokenStatus>, errors::StorageError> {
        let mut token = None;
        match retry_algorithm_type {
            RevenueRecoveryAlgorithmType::Monitoring => {
                logger::error!("Monitoring type found for Revenue Recovery retry payment");
            }

            RevenueRecoveryAlgorithmType::Cascading => {
                token =
                    Self::get_invoice_token(state, connector_customer_id, last_token_used).await?;
            }

            RevenueRecoveryAlgorithmType::Smart if smart_retry_uses_invoice_token => {
                token =
                    Self::get_invoice_token(state, connector_customer_id, last_token_used).await?;
            }

            RevenueRecoveryAlgorithmType::Smart => {
                token = Self::get_payment_processor_token_with_schedule_time(
                    state,
                    connector_customer_id,
                )
                .await?;
            }
        }

        Self::discard_hard_declined_token(state, connector_customer_id, token).await
    }

    // A hard declined token cannot be retried, so its schedule time is cleared and it is dropped
    async fn discard_hard_declined_token(
        state: &SessionState,
        connector_customer_id: &str,
        token: Option<PaymentProcessorTokenStatus>,
    ) -> CustomResult<Option<PaymentProcessorTokenStatus>, errors::StorageError> {
        let token = match token {
            Some(t) => {
                if t.is_hard_decline.unwrap_or(false) {
                    // Update the schedule time to None for hard declined tokens

                    logger::warn!(
                        connector_customer_id = connector_customer_id,
                        "Token is hard declined, setting schedule time to None"
                    );

                    Self::update_payment_processor_token_schedule_time(
                        state,
                        connector_customer_id,
                        &t.payment_processor_token_details.payment_processor_token,
                        None,
                        None,
                    )
                    .await?;

                    None
                } else {
                    Some(t)
                }
            }
            None => {
                logger::warn!(
                    connector_customer_id = connector_customer_id,
                    "No token found for the customer",
                );
                None
            }
        };

        Ok(token)
    }
    pub async fn get_payment_processor_metadata_for_connector_customer(
        state: &SessionState,
        customer_id: &str,
    ) -> CustomResult<HashMap<String, PaymentProcessorTokenWithRetryInfo>, errors::StorageError>
    {
        let token_map =
            Self::get_connector_customer_payment_processor_tokens(state, customer_id).await?;

        let token_data = retry_window::get_tokens_with_retry_metadata(state, &token_map);

        Ok(token_data)
    }
}
