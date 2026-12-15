use common_utils::id_type;
use diesel::{Identifiable, Insertable, Queryable, Selectable};
use hyperswitch_masking::Secret;
use time::PrimitiveDateTime;

use crate::schema_v2::revenue_recovery_payment_processor_token;

/// A card that a payment processor customer has in revenue recovery
#[derive(
    Clone, Debug, Queryable, Identifiable, Selectable, serde::Serialize, serde::Deserialize,
)]
#[diesel(
    table_name = revenue_recovery_payment_processor_token,
    check_for_backend(diesel::pg::Pg),
    primary_key(merchant_id, payment_processor_customer_id, payment_processor_token)
)]
pub struct RevenueRecoveryPaymentProcessorToken {
    pub merchant_id: id_type::MerchantId,
    /// The customer's id at the payment processor, such as Stripe's `cus_...`
    pub payment_processor_customer_id: String,
    /// The payment processor's token for the card, such as Stripe's `pm_...`
    pub payment_processor_token: String,
    /// The card's details under its instrument type, such as `{"card": {"last_four_digits": "4242", ...}}`
    pub payment_instrument_metadata: Option<Secret<serde_json::Value>>,
    /// The card's last merchant-initiated transaction: `transaction_at`, `is_success` and `standardised_error_code`
    pub last_transaction_details: Option<serde_json::Value>,
    pub is_default: Option<bool>,
    pub created_at: PrimitiveDateTime,
    pub modified_at: PrimitiveDateTime,
}

/// A card to save: inserted when new, otherwise overwriting the stored card but for `is_default`
/// and `created_at`
#[derive(Clone, Debug, Insertable, serde::Serialize, serde::Deserialize)]
#[diesel(table_name = revenue_recovery_payment_processor_token)]
pub struct RevenueRecoveryPaymentProcessorTokenNew {
    pub merchant_id: id_type::MerchantId,
    pub payment_processor_customer_id: String,
    pub payment_processor_token: String,
    pub payment_instrument_metadata: Option<Secret<serde_json::Value>>,
    pub last_transaction_details: Option<serde_json::Value>,
    pub created_at: PrimitiveDateTime,
    pub modified_at: PrimitiveDateTime,
}
