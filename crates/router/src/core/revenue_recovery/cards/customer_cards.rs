use std::collections::HashMap;

use router_env::logger;

use super::{retry_window, PaymentProcessorTokenStatus, PaymentProcessorTokenWithRetryInfo};
use crate::{
    core::revenue_recovery::card_selection::CardSelection,
    types::storage::enums::RevenueRecoveryAlgorithmType, SessionState,
};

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

/// The card an execute task pays with
pub enum ExecuteCardPick<'a> {
    /// The card calculate picked and recorded on the task
    PickedByCalculate { payment_processor_token: &'a str },
    /// For a task queued before calculate recorded its pick: the card its retry type points to
    ByRetryType {
        retry_algorithm_type: RevenueRecoveryAlgorithmType,
        invoice_token: Option<&'a str>,
        smart_retry_uses_invoice_token: bool,
    },
}

/// How an execute task's card is looked up
pub(super) enum CardToFind<'a> {
    ByToken(&'a str),
    Scheduled,
}

impl<'a> ExecuteCardPick<'a> {
    /// How to look up the picked card, or `None` when the pick names no card
    pub(super) fn card_to_find(self) -> Option<CardToFind<'a>> {
        match self {
            Self::PickedByCalculate {
                payment_processor_token,
            } => Some(CardToFind::ByToken(payment_processor_token)),
            Self::ByRetryType {
                retry_algorithm_type,
                invoice_token,
                smart_retry_uses_invoice_token,
            } => match retry_algorithm_type {
                RevenueRecoveryAlgorithmType::Monitoring => {
                    logger::error!("Monitoring type found for Revenue Recovery retry payment");
                    None
                }
                RevenueRecoveryAlgorithmType::Cascading => invoice_token.map(CardToFind::ByToken),
                // The A/B and adaptive smart paths decide against the invoice's own card, so they
                // resolve it by token rather than the `scheduled_at` marker, which only the
                // decider writes and is shared across invoices.
                RevenueRecoveryAlgorithmType::Smart if smart_retry_uses_invoice_token => {
                    invoice_token.map(CardToFind::ByToken)
                }
                RevenueRecoveryAlgorithmType::Smart => Some(CardToFind::Scheduled),
            },
        }
    }
}
