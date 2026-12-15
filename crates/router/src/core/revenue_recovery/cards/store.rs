//! Every read and write of a customer's cards goes through these functions. Only the admin APIs,
//! which carry no merchant, reach Redis directly.

use common_utils::{errors::CustomResult, id_type};
use router_env::{logger, tracing};

use super::{
    customer_cards::CardToFind, redis_store, CardEvent, CustomerCards, ExecuteCardPick,
    LastTransactionDetails, PaymentProcessorTokenStatus,
};
use crate::{db::errors, SessionState};

/// Whose cards: the merchant, and its customer at the payment processor
pub struct CardOwner<'a> {
    pub merchant_id: &'a id_type::MerchantId,
    pub connector_customer_id: &'a str,
}

// Every card is in Redis for now. The token-table flag will choose the backend for the owner's
// merchant here, and nowhere else.

/// All of the customer's cards
pub async fn load(
    state: &SessionState,
    owner: &CardOwner<'_>,
) -> CustomResult<CustomerCards, errors::StorageError> {
    redis_store::get_connector_customer_payment_processor_tokens(state, owner.connector_customer_id)
        .await
        .map(CustomerCards::new)
}

/// Stores what `event` did to the customer's cards
pub async fn record(
    state: &SessionState,
    owner: &CardOwner<'_>,
    event: CardEvent,
) -> CustomResult<(), errors::StorageError> {
    redis_store::record(state, owner.connector_customer_id, event).await
}

/// The customer's card with this token, if it has one
pub async fn find_card(
    state: &SessionState,
    owner: &CardOwner<'_>,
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

/// The card's last MIT transaction when it failed; `None` otherwise or when it can't be read.
pub async fn find_last_mit_failure(
    state: &SessionState,
    owner: &CardOwner<'_>,
    payment_processor_token: Option<&str>,
) -> Option<LastTransactionDetails> {
    let payment_processor_token = payment_processor_token?;
    find_card(state, owner, payment_processor_token)
        .await
        .inspect_err(|error| {
            logger::warn!(?error, "Failed to read the card's last failure");
        })
        .ok()
        .flatten()
        .and_then(|card| card.last_transaction_details)
        .filter(|transaction| !transaction.is_success)
}

/// The card an execute task pays with, or `None` when there is none or it is hard declined. A
/// hard declined card's schedule is cleared.
pub async fn resolve_card_for_execute(
    state: &SessionState,
    owner: &CardOwner<'_>,
    pick: ExecuteCardPick<'_>,
) -> CustomResult<Option<PaymentProcessorTokenStatus>, errors::StorageError> {
    let card = match pick.card_to_find() {
        Some(CardToFind::ByToken(payment_processor_token)) => {
            find_card(state, owner, payment_processor_token).await?
        }
        Some(CardToFind::Scheduled) => find_scheduled_card(state, owner).await?,
        None => None,
    };

    discard_hard_declined_card(state, owner, card).await
}

/// The card the decider scheduled the next retry on
async fn find_scheduled_card(
    state: &SessionState,
    owner: &CardOwner<'_>,
) -> CustomResult<Option<PaymentProcessorTokenStatus>, errors::StorageError> {
    let card = load(state, owner).await?.find_scheduled().cloned();

    tracing::debug!(
        connector_customer_id = owner.connector_customer_id,
        "Fetched payment processor token with schedule time",
    );

    Ok(card)
}

/// A hard declined card cannot be retried, so its schedule is cleared and it is dropped
async fn discard_hard_declined_card(
    state: &SessionState,
    owner: &CardOwner<'_>,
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
            CardEvent::ScheduleCleared {
                payment_processor_token,
            },
        )
        .await?;
        Ok(None)
    } else {
        Ok(Some(card))
    }
}
