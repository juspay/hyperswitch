//! Every read and write of a customer's tokens goes through these functions. Only the admin APIs,
//! which carry no merchant, reach Redis directly.

use common_utils::{errors::CustomResult, id_type};
use router_env::{logger, tracing};

use super::{
    customer_tokens::TokenToFind, redis_store, table_store, CustomerTokens, ExecuteTokenPick,
    LastTransactionDetails, PaymentProcessorTokenStatus, TokenEvent,
};
use crate::{core::configs::dimension_state::Dimensions, db::errors, SessionState};

/// Whose tokens: the merchant, and its customer at the payment processor
pub struct TokenOwner<'a> {
    pub merchant_id: &'a id_type::MerchantId,
    pub connector_customer_id: &'a str,
}

/// Whether the owner's merchant keeps its tokens in the token table rather than in redis. The
/// token-table flag is read here and nowhere else.
async fn is_token_table_enabled(state: &SessionState, owner: &TokenOwner<'_>) -> bool {
    Dimensions::new()
        .with_processor_merchant_id(owner.merchant_id.clone().into())
        .get_revrec_token_table_enabled(
            state.store.as_ref(),
            state.superposition_service.as_ref(),
            None,
        )
        .await
}

/// All of the customer's tokens
pub async fn load(
    state: &SessionState,
    owner: &TokenOwner<'_>,
) -> CustomResult<CustomerTokens, errors::StorageError> {
    let is_token_table_enabled = is_token_table_enabled(state, owner).await;
    let tokens = if is_token_table_enabled {
        table_store::load(state, owner).await?
    } else {
        redis_store::get_connector_customer_payment_processor_tokens(
            state,
            owner.connector_customer_id,
        )
        .await?
    };
    Ok(CustomerTokens::new(tokens))
}

/// Stores what `event` did to the customer's tokens
pub async fn record(
    state: &SessionState,
    owner: &TokenOwner<'_>,
    event: TokenEvent,
) -> CustomResult<(), errors::StorageError> {
    let is_token_table_enabled = is_token_table_enabled(state, owner).await;
    if is_token_table_enabled {
        table_store::record(state, owner, event).await
    } else {
        redis_store::record(state, owner.connector_customer_id, event).await
    }
}

/// The customer's token with this payment processor token, if it has one
pub async fn find_token(
    state: &SessionState,
    owner: &TokenOwner<'_>,
    payment_processor_token: &str,
) -> CustomResult<Option<PaymentProcessorTokenStatus>, errors::StorageError> {
    let card = load(state, owner)
        .await?
        .find(payment_processor_token)
        .cloned();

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

/// The token the decider scheduled the next retry on
async fn find_scheduled_token(
    state: &SessionState,
    owner: &TokenOwner<'_>,
) -> CustomResult<Option<PaymentProcessorTokenStatus>, errors::StorageError> {
    let card = load(state, owner).await?.find_scheduled().cloned();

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
