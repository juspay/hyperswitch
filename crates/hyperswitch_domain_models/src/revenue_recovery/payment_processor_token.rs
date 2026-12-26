use common_enums::enums::{AttemptStatus, CardNetwork, StandardisedCode};
use common_utils::{date_time, errors::ParsingError, id_type};
use hyperswitch_masking::Secret;
use serde::{Deserialize, Serialize};
use time::PrimitiveDateTime;

use crate::payments::payment_attempt::PaymentAttempt;

/// A card that a payment processor customer has in revenue recovery
#[derive(Clone, Debug)]
pub struct RevenueRecoveryPaymentProcessorToken {
    pub merchant_id: id_type::MerchantId,
    /// The customer's id at the payment processor, such as Stripe's `cus_...`
    pub payment_processor_customer_id: String,
    /// The payment processor's token for the card, such as Stripe's `pm_...`
    pub payment_processor_token: String,
    pub payment_instrument_metadata: Option<PaymentInstrumentMetadata>,
    pub last_transaction_details: Option<LastTransactionDetails>,
    pub is_default: Option<bool>,
    pub created_at: PrimitiveDateTime,
    pub modified_at: PrimitiveDateTime,
}

/// A card to save: inserted when new, otherwise overwriting the stored card but for `is_default`
/// and `created_at`
#[derive(Clone, Debug)]
pub struct RevenueRecoveryPaymentProcessorTokenNew {
    pub merchant_id: id_type::MerchantId,
    pub payment_processor_customer_id: String,
    pub payment_processor_token: String,
    pub payment_instrument_metadata: Option<PaymentInstrumentMetadata>,
    pub last_transaction_details: Option<LastTransactionDetails>,
    pub created_at: PrimitiveDateTime,
    pub modified_at: PrimitiveDateTime,
}

/// What is kept of a payment instrument beside its token, by kind of instrument
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaymentInstrumentMetadata {
    Card(CardMetadata),
}

/// A card's details from the payment processor
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CardMetadata {
    pub expiry_month: Option<Secret<String>>,
    pub expiry_year: Option<Secret<String>>,
    pub card_issuer: Option<String>,
    pub last_four_digits: Option<String>,
    pub card_network: Option<CardNetwork>,
    pub card_type: Option<String>,
    pub card_isin: Option<String>,
}

/// A merchant-initiated transaction of a card
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct LastTransactionDetails {
    /// When it was made
    pub transaction_at: PrimitiveDateTime,
    /// Whether it was charged
    pub is_success: bool,
    /// Its failure's standardised error code: none for a charge, or when GSM has no mapping for the
    /// failure
    pub standardised_error_code: Option<StandardisedCode>,
}

impl From<diesel_models::revenue_recovery_payment_processor_token::LastTransactionDetails>
    for LastTransactionDetails
{
    fn from(
        stored: diesel_models::revenue_recovery_payment_processor_token::LastTransactionDetails,
    ) -> Self {
        Self {
            transaction_at: stored.transaction_at,
            is_success: stored.is_success,
            standardised_error_code: stored.standardised_error_code,
        }
    }
}

impl From<LastTransactionDetails>
    for diesel_models::revenue_recovery_payment_processor_token::LastTransactionDetails
{
    fn from(transaction: LastTransactionDetails) -> Self {
        Self {
            transaction_at: transaction.transaction_at,
            is_success: transaction.is_success,
            standardised_error_code: transaction.standardised_error_code,
        }
    }
}

impl LastTransactionDetails {
    /// A charge made at `charged_at`
    pub fn charged(charged_at: PrimitiveDateTime) -> Self {
        Self {
            transaction_at: charged_at,
            is_success: true,
            standardised_error_code: None,
        }
    }

    /// A failure made at `failed_at`, with its standardised error code
    pub fn failed(
        standardised_error_code: Option<StandardisedCode>,
        failed_at: PrimitiveDateTime,
    ) -> Self {
        Self {
            transaction_at: failed_at,
            is_success: false,
            standardised_error_code,
        }
    }

    /// The failure of `attempt`, a failed attempt
    pub fn for_failed_attempt(attempt: &PaymentAttempt) -> Self {
        Self::failed(
            attempt
                .error
                .as_ref()
                .and_then(|error| error.standardised_code),
            attempt.created_at,
        )
    }

    /// The transaction a recorded attempt made at `attempted_at` leaves on its card: a charge for a
    /// charge or partial charge, a failure for a terminal failure. Any other status is still in
    /// progress and carries no error code yet, so it fails with `AttemptNotTerminal`.
    pub fn for_recorded_attempt(
        attempt_status: AttemptStatus,
        attempted_at: PrimitiveDateTime,
        standardised_error_code: Option<StandardisedCode>,
    ) -> Result<Self, AttemptNotTerminal> {
        match attempt_status {
            AttemptStatus::Charged | AttemptStatus::PartialCharged => {
                Ok(Self::charged(attempted_at))
            }
            status if status.is_payment_terminal_failure() => {
                Ok(Self::failed(standardised_error_code, attempted_at))
            }
            _ => Err(AttemptNotTerminal { attempt_status }),
        }
    }

    /// The transaction with a time later than now recorded as now
    pub fn made_no_later_than_now(transaction: Self) -> Self {
        Self {
            transaction_at: transaction.transaction_at.min(date_time::now()),
            ..transaction
        }
    }

    /// The later of a card's stored transaction and a new one; a tie goes to the new one
    pub fn later_of(stored: Option<&Self>, transaction: Self) -> Self {
        stored
            .copied()
            .filter(|stored| transaction.transaction_at < stored.transaction_at)
            .unwrap_or(transaction)
    }
}

/// What an update to a stored card changes: the card's fields as the update leaves them
#[derive(Clone, Debug)]
pub struct RevenueRecoveryPaymentProcessorTokenUpdate {
    /// The card's details under its instrument type
    pub payment_instrument_metadata: Option<PaymentInstrumentMetadata>,
    /// The card's last merchant-initiated transaction
    pub last_transaction_details: Option<LastTransactionDetails>,
    /// When the card was changed
    pub modified_at: PrimitiveDateTime,
}

impl RevenueRecoveryPaymentProcessorTokenUpdate {
    /// The update a transaction on `stored`'s card makes: its last transaction becomes the later of
    /// its stored one and `transaction`, a tie going to `transaction`, and a transaction later than
    /// now is recorded as now. The card's details are kept as they are.
    pub fn transaction_recorded(
        stored: &RevenueRecoveryPaymentProcessorToken,
        transaction: Option<LastTransactionDetails>,
    ) -> Self {
        let last_transaction_details = transaction
            .map(LastTransactionDetails::made_no_later_than_now)
            .map(|transaction| {
                LastTransactionDetails::later_of(
                    stored.last_transaction_details.as_ref(),
                    transaction,
                )
            })
            .or(stored.last_transaction_details);
        Self {
            payment_instrument_metadata: stored.payment_instrument_metadata.clone(),
            last_transaction_details,
            modified_at: date_time::now(),
        }
    }
}

impl TryFrom<RevenueRecoveryPaymentProcessorTokenUpdate>
    for diesel_models::revenue_recovery_payment_processor_token::RevenueRecoveryPaymentProcessorTokenUpdateInternal
{
    type Error = error_stack::Report<ParsingError>;

    fn try_from(update: RevenueRecoveryPaymentProcessorTokenUpdate) -> Result<Self, Self::Error> {
        let payment_instrument_metadata = update
            .payment_instrument_metadata
            .map(serde_json::to_value)
            .transpose()
            .map_err(|error| {
                error_stack::report!(ParsingError::EncodeError("json"))
                    .attach_printable(error.to_string())
            })?
            .map(Secret::new);
        Ok(Self {
            payment_instrument_metadata,
            last_transaction_details: update.last_transaction_details.map(Into::into),
            modified_at: update.modified_at,
        })
    }
}

/// A recorded attempt whose status is neither a charge nor a terminal failure, so it leaves no
/// transaction on its card
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AttemptNotTerminal {
    pub attempt_status: AttemptStatus,
}

impl std::fmt::Display for AttemptNotTerminal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "attempt status {:?} is neither a charge nor a terminal failure",
            self.attempt_status
        )
    }
}

impl std::error::Error for AttemptNotTerminal {}
