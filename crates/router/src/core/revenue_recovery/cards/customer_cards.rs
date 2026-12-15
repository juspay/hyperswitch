use std::collections::HashMap;

use super::{retry_window, PaymentProcessorTokenStatus, PaymentProcessorTokenWithRetryInfo};
use crate::{core::revenue_recovery::card_selection::CardSelection, SessionState};

/// A customer's cards, loaded once, keyed by their token
pub struct CustomerCards {
    cards: HashMap<String, PaymentProcessorTokenStatus>,
}

impl CustomerCards {
    pub(super) fn new(cards: HashMap<String, PaymentProcessorTokenStatus>) -> Self {
        Self { cards }
    }

    /// How many cards the customer has
    pub fn count(&self) -> usize {
        self.cards.len()
    }

    /// The card with this token
    pub fn find(&self, payment_processor_token: &str) -> Option<&PaymentProcessorTokenStatus> {
        self.cards.get(payment_processor_token)
    }

    /// The card the decider scheduled the next retry on
    pub fn find_scheduled(&self) -> Option<&PaymentProcessorTokenStatus> {
        self.cards.values().find(|card| card.scheduled_at.is_some())
    }

    /// Every card, with its retry limits and wait time
    pub fn with_retry_info(
        &self,
        state: &SessionState,
    ) -> HashMap<String, PaymentProcessorTokenWithRetryInfo> {
        retry_window::get_tokens_with_retry_metadata(state, &self.cards)
    }

    /// The cards `card_selection` admits for an invoice whose card is `invoice_token`, with their
    /// retry limits and wait time
    pub fn admitted_with_retry_info(
        self,
        state: &SessionState,
        card_selection: CardSelection,
        invoice_token: Option<&str>,
    ) -> HashMap<String, PaymentProcessorTokenWithRetryInfo> {
        let admitted_cards: HashMap<_, _> = self
            .cards
            .into_iter()
            .filter(|(payment_processor_token, card)| {
                card_selection.admits(payment_processor_token, card, invoice_token)
            })
            .collect();
        retry_window::get_tokens_with_retry_metadata(state, &admitted_cards)
    }
}
