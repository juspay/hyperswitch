//! Every read and write of a customer's tokens goes through these functions. Only the admin APIs,
//! which carry no merchant, reach Redis directly.

use std::collections::HashMap;

use common_utils::{errors::CustomResult, id_type};
use router_env::{logger, tracing};

use super::{
    customer_tokens::TokenToFind, redis_store, retry_window, revenue_recovery_token_table_store,
    CustomerTokens, ExecuteTokenPick, LastTransactionDetails, PaymentProcessorTokenStatus,
    PaymentProcessorTokenWithRetryInfo, TokenEvent,
};
use crate::{core::configs::dimension_state::Dimensions, db::errors, SessionState};

/// Whose tokens: the merchant, and its customer at the payment processor
pub struct TokenOwner<'a> {
    pub merchant_id: &'a id_type::MerchantId,
    pub connector_customer_id: &'a str,
}

/// Where a merchant's tokens are stored. The token-table flag is read here and nowhere else.
enum TokenBackend {
    /// Today's store: every token in the customer's redis hash
    Redis,
    /// Each token in the token table, its retry history in a redis key of its own
    TokenTable,
}

impl TokenBackend {
    async fn for_merchant(state: &SessionState, merchant_id: &id_type::MerchantId) -> Self {
        let is_token_table_enabled = Dimensions::new()
            .with_processor_merchant_id(merchant_id.clone().into())
            .get_revrec_token_table_enabled(
                state.store.as_ref(),
                state.superposition_service.as_ref(),
                None,
            )
            .await;
        if is_token_table_enabled {
            Self::TokenTable
        } else {
            Self::Redis
        }
    }
}

/// All of the customer's tokens
pub async fn load(
    state: &SessionState,
    owner: &TokenOwner<'_>,
) -> CustomResult<CustomerTokens, errors::StorageError> {
    let tokens = match TokenBackend::for_merchant(state, owner.merchant_id).await {
        TokenBackend::Redis => {
            redis_store::get_connector_customer_payment_processor_tokens(
                state,
                owner.connector_customer_id,
            )
            .await?
        }
        TokenBackend::TokenTable => {
            revenue_recovery_token_table_store::get_connector_customer_payment_processor_tokens(
                state, owner,
            )
            .await?
        }
    };
    Ok(CustomerTokens::new(tokens))
}

/// The customer's token with this payment processor token, with its retry limits and wait time. The
/// customer has at most the one token asked for, so an invoice without a token gets no entry.
pub async fn find_tokens_with_retry_info(
    state: &SessionState,
    owner: &TokenOwner<'_>,
    payment_processor_token: Option<&str>,
) -> CustomResult<HashMap<String, PaymentProcessorTokenWithRetryInfo>, errors::StorageError> {
    let Some(payment_processor_token) = payment_processor_token else {
        return Ok(HashMap::new());
    };
    let Some(card) = find_token(state, owner, payment_processor_token).await? else {
        return Ok(HashMap::new());
    };

    let card = HashMap::from([(payment_processor_token.to_owned(), card)]);
    Ok(retry_window::get_tokens_with_retry_metadata(state, &card))
}

/// Stores what `event` did to the customer's tokens
pub async fn record(
    state: &SessionState,
    owner: &TokenOwner<'_>,
    event: TokenEvent,
) -> CustomResult<(), errors::StorageError> {
    match TokenBackend::for_merchant(state, owner.merchant_id).await {
        TokenBackend::Redis => redis_store::record(state, owner.connector_customer_id, event).await,
        TokenBackend::TokenTable => {
            revenue_recovery_token_table_store::record(state, owner, event).await
        }
    }
}

/// The customer's token with this payment processor token, if it has one
pub async fn find_token(
    state: &SessionState,
    owner: &TokenOwner<'_>,
    payment_processor_token: &str,
) -> CustomResult<Option<PaymentProcessorTokenStatus>, errors::StorageError> {
    let card = match TokenBackend::for_merchant(state, owner.merchant_id).await {
        TokenBackend::Redis => {
            let tokens = redis_store::get_connector_customer_payment_processor_tokens(
                state,
                owner.connector_customer_id,
            )
            .await?;
            CustomerTokens::new(tokens)
                .find(payment_processor_token)
                .cloned()
        }
        TokenBackend::TokenTable => {
            revenue_recovery_token_table_store::get_payment_processor_token_using_token_id(
                state,
                owner,
                payment_processor_token,
            )
            .await?
        }
    };

    tracing::debug!(
        token_found = card.is_some(),
        customer_id = owner.connector_customer_id,
        "Fetched payment processor token & Checked existence ",
    );

    Ok(card)
}

/// The token's last MIT transaction when it failed; `None` otherwise or when it can't be read.
pub async fn find_last_mit_failure(
    state: &SessionState,
    owner: &TokenOwner<'_>,
    payment_processor_token: Option<&str>,
) -> Option<LastTransactionDetails> {
    let payment_processor_token = payment_processor_token?;
    find_token(state, owner, payment_processor_token)
        .await
        .inspect_err(|error| {
            logger::warn!(?error, "Failed to read the card's last failure");
        })
        .ok()
        .flatten()
        .and_then(|card| card.last_transaction_details)
        .filter(|transaction| !transaction.is_success)
}

/// The token an execute task pays with, or `None` when there is none or it is hard declined. A
/// hard declined token's schedule is cleared.
pub async fn resolve_token_for_execute(
    state: &SessionState,
    owner: &TokenOwner<'_>,
    pick: ExecuteTokenPick<'_>,
) -> CustomResult<Option<PaymentProcessorTokenStatus>, errors::StorageError> {
    let card = match pick.token_to_find() {
        Some(TokenToFind::ByToken(payment_processor_token)) => {
            find_token(state, owner, payment_processor_token).await?
        }
        Some(TokenToFind::Scheduled) => find_scheduled_token(state, owner).await?,
        None => None,
    };

    discard_hard_declined_token(state, owner, card).await
}

/// The token the decider scheduled the next retry on. Only the customer's redis hash holds that
/// schedule marker, so a table-mode customer has none until its cards are handled together.
async fn find_scheduled_token(
    state: &SessionState,
    owner: &TokenOwner<'_>,
) -> CustomResult<Option<PaymentProcessorTokenStatus>, errors::StorageError> {
    let card = match TokenBackend::for_merchant(state, owner.merchant_id).await {
        TokenBackend::Redis => redis_store::get_connector_customer_payment_processor_tokens(
            state,
            owner.connector_customer_id,
        )
        .await?
        .into_values()
        .find(|card| card.scheduled_at.is_some()),
        TokenBackend::TokenTable => None,
    };

    tracing::debug!(
        connector_customer_id = owner.connector_customer_id,
        "Fetched payment processor token with schedule time",
    );

    Ok(card)
}

/// A hard declined token cannot be retried, so its schedule is cleared and it is dropped
async fn discard_hard_declined_token(
    state: &SessionState,
    owner: &TokenOwner<'_>,
    card: Option<PaymentProcessorTokenStatus>,
) -> CustomResult<Option<PaymentProcessorTokenStatus>, errors::StorageError> {
    let Some(card) = card else {
        logger::warn!(
            connector_customer_id = owner.connector_customer_id,
            "No token found for the customer",
        );
        return Ok(None);
    };

    let is_hard_declined = card.is_hard_decline.unwrap_or(false);
    if is_hard_declined {
        logger::warn!(
            connector_customer_id = owner.connector_customer_id,
            "Token is hard declined, setting schedule time to None"
        );
        let payment_processor_token = card.payment_processor_token_details.payment_processor_token;
        record(
            state,
            owner,
            TokenEvent::ScheduleCleared {
                payment_processor_token,
            },
        )
        .await?;
        Ok(None)
    } else {
        Ok(Some(card))
    }
}
