//! What can happen to a customer's tokens, and how each event changes them.

use std::collections::HashMap;

use api_models::{
    payments::AdditionalCardInfo, revenue_recovery_data_backfill::AccountUpdateHistoryRecord,
};
use common_utils::{date_time, id_type};
use hyperswitch_domain_models::mandates;
use time::{PrimitiveDateTime, Time};

use super::{
    retry_window, LastTransactionDetails, PaymentProcessorTokenDetails, PaymentProcessorTokenStatus,
};

/// What happened to a customer's token. The token layer decides what is stored where.
pub enum TokenEvent {
    /// A billing connector reported a transaction on the token
    TransactionReported(ReportedTransaction),
    /// A charge on the token: a retry, a sync, or a charge the merchant reported. A payment whose
    /// token is not known changes no token.
    Charged {
        payment_processor_token: Option<String>,
        merchant_transaction: Option<LastTransactionDetails>,
    },
    /// A failed retry on the token. A payment whose token is not known changes no token.
    Declined {
        payment_processor_token: Option<String>,
        error_code: Option<String>,
        is_hard_decline: Option<bool>,
        transaction: LastTransactionDetails,
    },
    /// The decider picked the token for the next retry, so every other token's schedule is cleared
    RetryScheduled {
        payment_processor_token: String,
        scheduled_at: PrimitiveDateTime,
        decision_threshold: Option<f64>,
    },
    /// A hard declined token an execute task picked loses its schedule
    ScheduleCleared { payment_processor_token: String },
    /// The account updater replaced the token with a new one. `replaced_token` is the token as read
    /// before the payment.
    TokenReplaced {
        replaced_token: PaymentProcessorTokenStatus,
        new_token_details: PaymentProcessorTokenDetails,
        attempt_id: id_type::GlobalAttemptId,
        new_card_info: Box<AdditionalCardInfo>,
    },
    /// The account updater renewed the token's expiry. `token` is the token as read before the
    /// payment.
    ExpiryUpdated {
        card: PaymentProcessorTokenStatus,
        updated_mandate_details: mandates::UpdatedMandateDetails,
    },
}

/// A transaction a billing connector reported on a token
pub struct ReportedTransaction {
    pub card_details: PaymentProcessorTokenDetails,
    pub attempt_id: id_type::GlobalAttemptId,
    pub attempted_at: PrimitiveDateTime,
    pub error_code: Option<String>,
    pub is_hard_decline: bool,
    pub merchant_transaction: Option<LastTransactionDetails>,
}

impl ReportedTransaction {
    /// The token as this transaction alone leaves it: one retry in the hour it was made
    pub(super) fn to_token(&self) -> PaymentProcessorTokenStatus {
        let attempted_hour = PrimitiveDateTime::new(
            self.attempted_at.date(),
            Time::from_hms(self.attempted_at.hour(), 0, 0).unwrap_or(Time::MIDNIGHT),
        );
        PaymentProcessorTokenStatus {
            error_code: self.error_code.clone(),
            inserted_by_attempt_id: Some(self.attempt_id.clone()),
            daily_retry_history: HashMap::from([(attempted_hour, 1)]),
            scheduled_at: None,
            is_hard_decline: Some(self.is_hard_decline),
            modified_at: Some(self.attempted_at),
            payment_processor_token_details: self.card_details.clone(),
            is_active: Some(true), // Tokens created from recovery attempts are active by default
            account_update_history: None, // No prior account update history exists for freshly ingested tokens
            decision_threshold: None,
            last_transaction_details: None,
        }
    }
}

/// Adds a token to the customer's tokens, or merges it into the stored token with the same payment
/// processor token: its retry history is added to the stored one, and its error code and decline
/// replace the stored ones only when its attempt is later than the stored token's last one.
pub(super) fn upsert_token(
    cards: &mut HashMap<String, PaymentProcessorTokenStatus>,
    token_data: PaymentProcessorTokenStatus,
    last_transaction: Option<LastTransactionDetails>,
) {
    let token_id = token_data
        .payment_processor_token_details
        .payment_processor_token
        .clone();

    let error_code = token_data.error_code.clone();

    let last_external_attempt_at = token_data.modified_at;

    let now_utc = date_time::now().assume_utc();
    let reference_time = PrimitiveDateTime::new(
        now_utc.date(),
        Time::from_hms(now_utc.hour(), 0, 0).unwrap_or(Time::MIDNIGHT),
    );

    cards
        .get_mut(&token_id)
        .map(|existing_token| {
            retry_window::normalize_retry_window(existing_token, reference_time);

            for (date, &value) in &token_data.daily_retry_history {
                existing_token
                    .daily_retry_history
                    .entry(*date)
                    .and_modify(|v| *v += value)
                    .or_insert(value);
            }
            existing_token.account_update_history = token_data.account_update_history.clone();
            // Keep the stored network when the incoming data does not carry one, as the retry
            // config and gsm lookups read it back from here.
            let card_network = token_data
                .payment_processor_token_details
                .card_network
                .clone()
                .or_else(|| {
                    existing_token
                        .payment_processor_token_details
                        .card_network
                        .clone()
                });
            // The same for the issuer and funding type, which the retry stats are keyed on.
            let card_issuer = token_data
                .payment_processor_token_details
                .card_issuer
                .clone()
                .or_else(|| {
                    existing_token
                        .payment_processor_token_details
                        .card_issuer
                        .clone()
                });
            let card_type = token_data
                .payment_processor_token_details
                .card_type
                .clone()
                .or_else(|| {
                    existing_token
                        .payment_processor_token_details
                        .card_type
                        .clone()
                });
            existing_token.payment_processor_token_details =
                token_data.payment_processor_token_details.clone();
            existing_token.payment_processor_token_details.card_network = card_network;
            existing_token.payment_processor_token_details.card_issuer = card_issuer;
            existing_token.payment_processor_token_details.card_type = card_type;

            existing_token.record_merchant_transaction(last_transaction);

            existing_token
                .modified_at
                .zip(last_external_attempt_at)
                .and_then(|(existing_token_modified_at, last_external_attempt_at)| {
                    (last_external_attempt_at > existing_token_modified_at)
                        .then_some(last_external_attempt_at)
                })
                .or_else(|| {
                    existing_token
                        .modified_at
                        .is_none()
                        .then_some(last_external_attempt_at)
                        .flatten()
                })
                .map(|last_external_attempt_at| {
                    existing_token.modified_at = Some(last_external_attempt_at);
                    existing_token.error_code = error_code;
                    existing_token.is_hard_decline = token_data.is_hard_decline;
                    token_data
                        .is_active
                        .map(|is_active| existing_token.is_active = Some(is_active));
                });
        })
        .or_else(|| {
            let mut new_token = PaymentProcessorTokenStatus {
                last_transaction_details: None,
                ..token_data
            };
            new_token.record_merchant_transaction(last_transaction);
            cards.insert(token_id.clone(), new_token);
            None
        });
}

/// The token after a transaction on it: its error code, decline and last transaction set, its
/// schedule cleared, and a retry added to this hour's count, or its history cleared when the
/// transaction left no error code
pub(super) fn token_after_transaction(
    card: &PaymentProcessorTokenStatus,
    error_code: Option<String>,
    is_hard_decline: Option<bool>,
    last_transaction: Option<LastTransactionDetails>,
) -> PaymentProcessorTokenStatus {
    let has_error_code = error_code.is_some();
    let mut token = PaymentProcessorTokenStatus {
        error_code,
        scheduled_at: None,
        is_hard_decline,
        modified_at: Some(date_time::now()),
        ..card.clone()
    };
    token.record_merchant_transaction(last_transaction);
    token.daily_retry_history =
        retry_history_after_transaction(&token.daily_retry_history, has_error_code);

    token
}

/// The retry history after a transaction on its token: kept to the retry window ending this hour,
/// then a retry added to this hour's count, or cleared when the transaction left no error code
pub(super) fn retry_history_after_transaction(
    retry_history: &HashMap<PrimitiveDateTime, i32>,
    has_error_code: bool,
) -> HashMap<PrimitiveDateTime, i32> {
    let now_utc = date_time::now().assume_utc();
    let reference_time = PrimitiveDateTime::new(
        now_utc.date(),
        Time::from_hms(now_utc.hour(), 0, 0).unwrap_or(Time::MIDNIGHT),
    );
    let mut retry_history = retry_window::normalize_retry_history(retry_history, reference_time);

    if has_error_code {
        let current_count = retry_history
            .get(&reference_time)
            .copied()
            .unwrap_or(retry_window::INITIAL_RETRY_COUNT);
        retry_history.insert(reference_time, current_count + 1);
    } else {
        retry_history.clear();
    }

    retry_history
}

/// The token with its next retry at `scheduled_at`, or with none. A threshold of `None` keeps the
/// stored one.
pub(super) fn token_with_schedule(
    card: &PaymentProcessorTokenStatus,
    scheduled_at: Option<PrimitiveDateTime>,
    decision_threshold: Option<f64>,
) -> PaymentProcessorTokenStatus {
    PaymentProcessorTokenStatus {
        payment_processor_token_details: card.payment_processor_token_details.clone(),
        inserted_by_attempt_id: card.inserted_by_attempt_id.clone(),
        error_code: card.error_code.clone(),
        daily_retry_history: card.daily_retry_history.clone(),
        scheduled_at,
        is_hard_decline: card.is_hard_decline,
        modified_at: Some(date_time::now()),
        is_active: card.is_active,
        account_update_history: card.account_update_history.clone(),
        decision_threshold: decision_threshold.or(card.decision_threshold),
        last_transaction_details: card.last_transaction_details,
    }
}

/// The replaced token, no longer active
pub(super) fn deactivated_token(
    replaced_token: &PaymentProcessorTokenStatus,
) -> PaymentProcessorTokenStatus {
    let mut updated_token = replaced_token.clone();
    updated_token.is_active = Some(false);
    updated_token.modified_at = Some(date_time::now());
    // The upsert adds the retry history to the stored one, which already holds it
    updated_token.daily_retry_history = HashMap::new();
    updated_token
}

/// The new token that replaced `replaced_token`, with the replacement in its account update history
pub(super) fn replacing_token(
    replaced_token: &PaymentProcessorTokenStatus,
    new_token_details: PaymentProcessorTokenDetails,
    attempt_id: id_type::GlobalAttemptId,
    new_card_info: Box<AdditionalCardInfo>,
) -> PaymentProcessorTokenStatus {
    let new_token = new_token_details.payment_processor_token.clone();
    PaymentProcessorTokenStatus {
        payment_processor_token_details: new_token_details,
        inserted_by_attempt_id: Some(attempt_id),
        error_code: None,
        daily_retry_history: HashMap::new(),
        scheduled_at: None,
        is_hard_decline: Some(false),
        modified_at: Some(date_time::now()),
        is_active: Some(true),
        account_update_history: Some(vec![AccountUpdateHistoryRecord {
            old_token: replaced_token
                .payment_processor_token_details
                .payment_processor_token
                .clone(),
            new_token,
            updated_at: date_time::now(),
            old_token_info: Some(AdditionalCardInfo::from(
                &replaced_token.payment_processor_token_details,
            )),
            new_token_info: Some(*new_card_info),
        }]),
        decision_threshold: None,
        last_transaction_details: None,
    }
}

/// The token with its renewed expiry, and the renewal in its account update history
pub(super) fn token_with_updated_expiry(
    scheduled_token: &PaymentProcessorTokenStatus,
    updated_mandate_details: &mandates::UpdatedMandateDetails,
) -> PaymentProcessorTokenStatus {
    let mut updated_token = scheduled_token.clone();
    updated_token.payment_processor_token_details.expiry_month =
        updated_mandate_details.card_exp_month.clone();
    updated_token.payment_processor_token_details.expiry_year =
        updated_mandate_details.card_exp_year.clone();
    if updated_mandate_details.card_network.is_some() {
        updated_token.payment_processor_token_details.card_network =
            updated_mandate_details.card_network.clone();
    }
    updated_token.payment_processor_token_details.card_isin =
        updated_mandate_details.card_isin.clone();
    updated_token.modified_at = Some(date_time::now());
    // The upsert adds the retry history to the stored one, which already holds it
    updated_token.daily_retry_history = HashMap::new();
    updated_token
        .account_update_history
        .get_or_insert_with(Vec::new)
        .push(AccountUpdateHistoryRecord {
            old_token: scheduled_token
                .payment_processor_token_details
                .payment_processor_token
                .clone(),
            new_token: updated_token
                .payment_processor_token_details
                .payment_processor_token
                .clone(),
            updated_at: date_time::now(),
            old_token_info: Some(AdditionalCardInfo::from(
                &scheduled_token.payment_processor_token_details,
            )),
            new_token_info: Some(AdditionalCardInfo::from(
                &updated_token.payment_processor_token_details,
            )),
        });
    updated_token
}
