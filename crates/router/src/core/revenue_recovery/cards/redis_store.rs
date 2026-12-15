use std::collections::HashMap;

use common_utils::{date_time, errors::CustomResult};
use error_stack::ResultExt;
use router_env::{instrument, logger, tracing};
use time::{PrimitiveDateTime, Time};

use super::{
    card_event::{self, CardEvent},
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
        // This write does not save the card to the token table, so it drops the marker a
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

/// Stores what `event` did to the customer's cards. Each write reads the cards again and writes
/// back only the cards it changed.
pub(super) async fn record(
    state: &SessionState,
    connector_customer_id: &str,
    event: CardEvent,
) -> CustomResult<(), errors::StorageError> {
    match event {
        CardEvent::TransactionReported(reported_transaction) => {
            upsert_payment_processor_token(
                state,
                connector_customer_id,
                reported_transaction.to_card(),
                reported_transaction.merchant_transaction,
            )
            .await
        }
        CardEvent::Charged {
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
        CardEvent::Declined {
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
        CardEvent::RetryScheduled {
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
        CardEvent::ScheduleCleared {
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
        CardEvent::TokenReplaced {
            replaced_card,
            new_card,
            attempt_id,
            new_card_info,
        } => {
            upsert_payment_processor_token(
                state,
                connector_customer_id,
                card_event::deactivated_card(&replaced_card),
                None,
            )
            .await?;
            logger::info!("Successfully deactivated old token.");

            upsert_payment_processor_token(
                state,
                connector_customer_id,
                card_event::replacing_card(&replaced_card, new_card, attempt_id, new_card_info),
                None,
            )
            .await?;
            logger::info!("Successfully updated token with new token information.");
            Ok(())
        }
        CardEvent::ExpiryUpdated {
            card,
            updated_mandate_details,
        } => {
            upsert_payment_processor_token(
                state,
                connector_customer_id,
                card_event::card_with_updated_expiry(&card, &updated_mandate_details),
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

    card_event::upsert_card(&mut token_map, token_data, last_transaction);

    // Only this card is written back, so a write to another card of the customer made since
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

// Update a card's record after a transaction on it: error code, decline flag, retry history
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
                    card_event::card_after_transaction(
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
        let updated_status = card_event::card_with_schedule(&status, None, None);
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
                card_event::card_with_schedule(status, schedule_time, decision_threshold)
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

/// Redis-based token management struct
pub struct RedisTokenManager;

impl RedisTokenManager {
    pub async fn get_connector_customer_payment_processor_tokens(
        state: &SessionState,
        connector_customer_id: &str,
    ) -> CustomResult<HashMap<String, PaymentProcessorTokenStatus>, errors::StorageError> {
        get_connector_customer_payment_processor_tokens(state, connector_customer_id).await
    }

    pub async fn upsert_payment_processor_token(
        state: &SessionState,
        connector_customer_id: &str,
        token_data: PaymentProcessorTokenStatus,
        last_transaction: Option<LastTransactionDetails>,
    ) -> CustomResult<(), errors::StorageError> {
        upsert_payment_processor_token(state, connector_customer_id, token_data, last_transaction)
            .await
    }

    pub async fn update_payment_processor_token_after_transaction(
        state: &SessionState,
        connector_customer_id: &str,
        error_code: &Option<String>,
        is_hard_decline: &Option<bool>,
        last_transaction: Option<LastTransactionDetails>,
        payment_processor_token_id: Option<&str>,
    ) -> CustomResult<(), errors::StorageError> {
        update_payment_processor_token_after_transaction(
            state,
            connector_customer_id,
            error_code.clone(),
            *is_hard_decline,
            last_transaction,
            payment_processor_token_id,
        )
        .await
    }

    pub async fn update_payment_processor_tokens_schedule_time_to_none(
        state: &SessionState,
        connector_customer_id: &str,
    ) -> CustomResult<(), errors::StorageError> {
        update_payment_processor_tokens_schedule_time_to_none(state, connector_customer_id).await
    }

    pub async fn update_payment_processor_token_schedule_time(
        state: &SessionState,
        connector_customer_id: &str,
        payment_processor_token: &str,
        schedule_time: Option<PrimitiveDateTime>,
        decision_threshold: Option<f64>,
    ) -> CustomResult<(), errors::StorageError> {
        update_payment_processor_token_schedule_time(
            state,
            connector_customer_id,
            payment_processor_token,
            schedule_time,
            decision_threshold,
        )
        .await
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

    pub async fn get_payment_processor_token_using_token_id(
        state: &SessionState,
        connector_customer_id: &str,
        payment_processor_token: &str,
    ) -> CustomResult<Option<PaymentProcessorTokenStatus>, errors::StorageError> {
        get_payment_processor_token_using_token_id(
            state,
            connector_customer_id,
            payment_processor_token,
        )
        .await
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

                    update_payment_processor_token_schedule_time(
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
