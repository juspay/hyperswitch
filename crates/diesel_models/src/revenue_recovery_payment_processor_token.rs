use common_utils::id_type;
use diesel::{
    AsChangeset, AsExpression, FromSqlRow, Identifiable, Insertable, Queryable, Selectable,
};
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
    /// The card's last merchant-initiated transaction
    pub last_transaction_details: Option<LastTransactionDetails>,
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
    pub last_transaction_details: Option<LastTransactionDetails>,
    pub created_at: PrimitiveDateTime,
    pub modified_at: PrimitiveDateTime,
}

/// The card's fields an update sets: `Some` writes the column, `None` leaves it as it is
#[derive(Clone, Debug, AsChangeset)]
#[diesel(table_name = revenue_recovery_payment_processor_token)]
pub struct RevenueRecoveryPaymentProcessorTokenUpdateInternal {
    /// The card's details under its instrument type
    pub payment_instrument_metadata: Option<Secret<serde_json::Value>>,
    /// The card's last merchant-initiated transaction
    pub last_transaction_details: Option<LastTransactionDetails>,
    /// When the card was changed
    pub modified_at: PrimitiveDateTime,
}

/// A card's merchant-initiated transaction, stored as JSONB
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    AsExpression,
    FromSqlRow,
)]
#[diesel(sql_type = diesel::sql_types::Jsonb)]
pub struct LastTransactionDetails {
    /// When it was made
    pub transaction_at: PrimitiveDateTime,
    /// Whether it was charged
    pub is_success: bool,
    /// Its failure's standardised error code: none for a charge, or when GSM has no mapping for the
    /// failure
    pub standardised_error_code: Option<common_enums::StandardisedCode>,
}

common_utils::impl_to_sql_from_sql_json!(LastTransactionDetails);
