use std::collections::HashMap;

use router_env::logger;

use super::{retry_window, PaymentProcessorTokenStatus, PaymentProcessorTokenWithRetryInfo};
use crate::{
    core::revenue_recovery::card_selection::CardSelection,
    types::storage::enums::RevenueRecoveryAlgorithmType, SessionState,
};

/// A customer's tokens, loaded once, keyed by their token
pub struct CustomerTokens {
    cards: HashMap<String, PaymentProcessorTokenStatus>,
}

impl CustomerTokens {
    pub(super) fn new(cards: HashMap<String, PaymentProcessorTokenStatus>) -> Self {
        Self { cards }
    }

    /// How many tokens the customer has
    pub fn count(&self) -> usize {
        self.cards.len()
    }

    /// The token with this payment processor token
    pub fn find(&self, payment_processor_token: &str) -> Option<&PaymentProcessorTokenStatus> {
        self.cards.get(payment_processor_token)
    }

    /// The token the decider scheduled the next retry on
    pub fn find_scheduled(&self) -> Option<&PaymentProcessorTokenStatus> {
        self.cards.values().find(|card| card.scheduled_at.is_some())
    }

    /// Every token, with its retry limits and wait time
    pub fn with_retry_info(
        &self,
        state: &SessionState,
    ) -> HashMap<String, PaymentProcessorTokenWithRetryInfo> {
        retry_window::get_tokens_with_retry_metadata(state, &self.cards)
    }

    /// The tokens `card_selection` admits for an invoice whose token is `invoice_token`, with their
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

/// The token an execute task pays with
pub enum ExecuteTokenPick<'a> {
    /// The token calculate picked and recorded on the task
    PickedByCalculate { payment_processor_token: &'a str },
    /// For a task queued before calculate recorded its pick: the token its retry type points to
    ByRetryType {
        retry_algorithm_type: RevenueRecoveryAlgorithmType,
        invoice_token: Option<&'a str>,
        smart_retry_uses_invoice_token: bool,
    },
}

/// How an execute task's token is looked up
pub(super) enum TokenToFind<'a> {
    ByToken(&'a str),
    Scheduled,
}

impl<'a> ExecuteTokenPick<'a> {
    /// How to look up the picked token, or `None` when the pick names no token
    pub(super) fn token_to_find(self) -> Option<TokenToFind<'a>> {
        match self {
            Self::PickedByCalculate {
                payment_processor_token,
            } => Some(TokenToFind::ByToken(payment_processor_token)),
            Self::ByRetryType {
                retry_algorithm_type,
                invoice_token,
                smart_retry_uses_invoice_token,
            } => match retry_algorithm_type {
                RevenueRecoveryAlgorithmType::Monitoring => {
                    logger::error!("Monitoring type found for Revenue Recovery retry payment");
                    None
                }
                RevenueRecoveryAlgorithmType::Cascading => invoice_token.map(TokenToFind::ByToken),
                // The A/B and adaptive smart paths decide against the invoice's own token, so they
                // resolve it by token rather than the `scheduled_at` marker, which only the
                // decider writes and is shared across invoices.
                RevenueRecoveryAlgorithmType::Smart if smart_retry_uses_invoice_token => {
                    invoice_token.map(TokenToFind::ByToken)
                }
                RevenueRecoveryAlgorithmType::Smart => Some(TokenToFind::Scheduled),
            },
        }
    }
}
