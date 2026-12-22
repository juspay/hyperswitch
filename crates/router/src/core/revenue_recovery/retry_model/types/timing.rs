use api_models::enums::RevenueRecoveryAlgorithmType;
use hyperswitch_domain_models::payments::PaymentIntent;

use super::ladder::StaticLadderProgress;
use crate::types::storage::revenue_recovery as pcr_storage_types;

/// When a retry runs, as the algorithm decides it. Which card it is made with is decided apart
/// from this, by the card selection.
pub(crate) enum RetryTiming {
    /// One time for the invoice, from the cascading ladder or the retry model, with the ladder
    /// position to carry back if a retry is scheduled at it, the A/B arm to record on that retry,
    /// and the arm to keep on the invoice.
    At {
        retry_time: time::PrimitiveDateTime,
        next_static_ladder_progress: Option<StaticLadderProgress>,
        retry_algorithm: Option<common_enums::RevenueRecoveryABAlgorithm>,
        assigned_ab_algorithm: Option<common_enums::RevenueRecoveryABAlgorithm>,
    },
    /// The decider's time, asked of each card the selection admits.
    Decider,
    /// The algorithm does not retry invoices.
    NoRetries,
    /// The cascading ladder has no slot left for this invoice.
    LadderExhausted,
}

/// What the retry time of an invoice is worked out from, whoever triggers the retry.
pub(crate) struct RetryTimingParams<'a> {
    pub payment_intent: &'a PaymentIntent,
    pub retry_algorithm_type: RevenueRecoveryAlgorithmType,
    pub retry_count: u32,
    pub prev_attempt_error_code: Option<common_enums::StandardisedCode>,
    /// The failed attempt this decision is for.
    pub prev_attempt_id: &'a common_utils::id_type::GlobalAttemptId,
    pub static_ladder_progress: &'a StaticLadderProgress,
    pub remaining_grace_days: u32,
    pub remaining_budget: u32,
    // Needed only to resolve the A/B gate
    pub provider_merchant_id: hyperswitch_domain_models::platform::ProviderMerchantId,
    // Needed only to assign an implementation to an invoice that arrives without one
    pub merchant_context: pcr_storage_types::RecoveryMerchantContext<'a>,
}
