//! The only functions that read or change a customer's stored cards.

use common_utils::{errors::CustomResult, id_type};
use router_env::{logger, tracing};

use super::{redis_store, CustomerCards, LastTransactionDetails, PaymentProcessorTokenStatus};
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
