//! What is stored about a token.

use std::collections::HashMap;

use api_models::revenue_recovery_data_backfill::AccountUpdateHistoryRecord;
use common_enums::enums::CardNetwork;
use common_utils::{date_time, id_type};
pub use hyperswitch_domain_models::revenue_recovery::payment_processor_token::LastTransactionDetails;
use hyperswitch_domain_models::revenue_recovery::payment_processor_token::{
    CardMetadata, PaymentInstrumentMetadata,
};
use hyperswitch_masking::Secret;
use router_env::logger;
use serde::{Deserialize, Deserializer, Serialize};
use time::{Date, PrimitiveDateTime, Time};

/// Payment processor token details including card information
#[derive(Debug, Clone, Serialize, Deserialize, Eq, PartialEq)]
pub struct PaymentProcessorTokenDetails {
    pub payment_processor_token: String,
    pub expiry_month: Option<Secret<String>>,
    pub expiry_year: Option<Secret<String>>,
    pub card_issuer: Option<String>,
    pub last_four_digits: Option<String>,
    pub card_network: Option<CardNetwork>,
    pub card_type: Option<String>,
    pub card_isin: Option<String>,
}

/// Represents the status and retry history of a payment processor token
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaymentProcessorTokenStatus {
    /// Payment processor token details including card information and token ID
    pub payment_processor_token_details: PaymentProcessorTokenDetails,
    /// Payment intent ID that originally inserted this token
    pub inserted_by_attempt_id: Option<id_type::GlobalAttemptId>,
    /// Error code associated with the token failure
    pub error_code: Option<String>,
    /// Daily retry count history for the last 30 days (date -> retry_count)
    #[serde(deserialize_with = "parse_datetime_key")]
    pub daily_retry_history: HashMap<PrimitiveDateTime, i32>,
    /// Scheduled time for the next retry attempt
    pub scheduled_at: Option<PrimitiveDateTime>,
    /// Indicates if the token is a hard decline (no retries allowed)
    pub is_hard_decline: Option<bool>,
    /// Timestamp of the last modification to this token status
    pub modified_at: Option<PrimitiveDateTime>,
    /// Indicates if the token is active or not
    pub is_active: Option<bool>,
    /// Update history of the token
    pub account_update_history: Option<Vec<AccountUpdateHistoryRecord>>,
    /// Previous Decision threshold for selecting the best slot
    pub decision_threshold: Option<f64>,
    /// The token's last merchant-initiated transaction
    #[serde(default, deserialize_with = "deserialize_or_none")]
    pub last_transaction_details: Option<LastTransactionDetails>,
}

/// The transaction with a time later than now recorded as now
pub(super) fn made_no_later_than_now(
    transaction: LastTransactionDetails,
) -> LastTransactionDetails {
    LastTransactionDetails {
        transaction_at: transaction.transaction_at.min(date_time::now()),
        ..transaction
    }
}

impl PaymentProcessorTokenStatus {
    /// Writes a merchant-initiated transaction, if any, to the token as its last one, unless the token
    /// holds a later one. A time later than now is recorded as now.
    pub(super) fn record_merchant_transaction(
        &mut self,
        transaction: Option<LastTransactionDetails>,
    ) {
        let Some(transaction) = transaction.map(made_no_later_than_now) else {
            return;
        };
        if self
            .last_transaction_details
            .is_none_or(|stored| transaction.transaction_at >= stored.transaction_at)
        {
            self.last_transaction_details = Some(transaction);
        }
    }
}

/// Reads a field of a token's record as none when it does not parse, so the token keeps the rest of
/// its record.
fn deserialize_or_none<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value)
        .map_err(|error| {
            logger::warn!(
                ?error,
                field_type = std::any::type_name::<T>(),
                "card record field does not parse; reading none"
            )
        })
        .ok()
        .flatten())
}

impl PaymentProcessorTokenDetails {
    /// The token's details from the instrument metadata the token table stores; no metadata gives
    /// no card details
    pub fn from_instrument_metadata(
        payment_processor_token: String,
        payment_instrument_metadata: Option<PaymentInstrumentMetadata>,
    ) -> Self {
        let card = payment_instrument_metadata.map(|metadata| match metadata {
            PaymentInstrumentMetadata::Card(card) => card,
        });
        Self {
            payment_processor_token,
            expiry_month: card.as_ref().and_then(|card| card.expiry_month.clone()),
            expiry_year: card.as_ref().and_then(|card| card.expiry_year.clone()),
            card_issuer: card.as_ref().and_then(|card| card.card_issuer.clone()),
            last_four_digits: card.as_ref().and_then(|card| card.last_four_digits.clone()),
            card_network: card.as_ref().and_then(|card| card.card_network.clone()),
            card_type: card.as_ref().and_then(|card| card.card_type.clone()),
            card_isin: card.and_then(|card| card.card_isin),
        }
    }
}

/// The token's card details as the token table stores them
impl From<&PaymentProcessorTokenDetails> for CardMetadata {
    fn from(details: &PaymentProcessorTokenDetails) -> Self {
        Self {
            expiry_month: details.expiry_month.clone(),
            expiry_year: details.expiry_year.clone(),
            card_issuer: details.card_issuer.clone(),
            last_four_digits: details.last_four_digits.clone(),
            card_network: details.card_network.clone(),
            card_type: details.card_type.clone(),
            card_isin: details.card_isin.clone(),
        }
    }
}

impl From<&PaymentProcessorTokenDetails> for api_models::payments::AdditionalCardInfo {
    fn from(data: &PaymentProcessorTokenDetails) -> Self {
        Self {
            card_exp_month: data.expiry_month.clone(),
            card_exp_year: data.expiry_year.clone(),
            card_issuer: data.card_issuer.clone(),
            card_network: data.card_network.clone(),
            card_type: data.card_type.clone(),
            card_subtype: None,
            card_segment_type: None,
            funding_source: None,
            last4: data.last_four_digits.clone(),
            card_isin: data.card_isin.clone(),
            card_issuing_country: None,
            card_issuing_country_code: None,
            bank_code: None,
            card_extended_bin: None,
            card_holder_name: None,
            payment_checks: None,
            authentication_data: None,
            is_regulated: None,
            signature_network: None,
            auth_code: None,
        }
    }
}

/// Reads a retry history whose hours are written as `2026-12-16 10:00:00.0` (or, from old
/// records, as a bare date)
pub(super) fn parse_datetime_key<'de, D>(
    deserializer: D,
) -> Result<HashMap<PrimitiveDateTime, i32>, D::Error>
where
    D: Deserializer<'de>,
{
    let raw: HashMap<String, i32> = HashMap::deserialize(deserializer)?;
    let mut parsed = HashMap::new();

    // Full datetime
    let full_dt_format = time::macros::format_description!(
        "[year]-[month]-[day] [hour]:[minute]:[second].[subsecond]"
    );
    // Date only
    let date_only_format = time::macros::format_description!("[year]-[month]-[day]");

    for (k, v) in raw {
        let dt = PrimitiveDateTime::parse(&k, &full_dt_format)
            .or_else(|_| {
                Date::parse(&k, &date_only_format)
                    .map(|date| PrimitiveDateTime::new(date, Time::MIDNIGHT))
            })
            .map_err(|_| serde::de::Error::custom(format!("Invalid date key: {}", k)))?;

        parsed.insert(dt, v);
    }

    Ok(parsed)
}
