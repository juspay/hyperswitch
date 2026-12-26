use common_utils::{
    events::{ApiEventMetric, ApiEventsType},
    id_type,
    types::{MinorUnit, Url},
};
use hyperswitch_masking::Secret;
use serde::{Deserialize, Serialize};
use time::PrimitiveDateTime;
use utoipa::ToSchema;

use crate::{enums, payments::OrderDetailsWithAmount};

/// The agentic card enrollment of a payment method session
#[cfg(feature = "v2")]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AgenticEnrollmentResponse {
    /// The enrollment's status
    #[schema(value_type = AgenticEnrollmentStatus)]
    pub status: enums::AgenticEnrollmentStatus,

    /// Time when the add-card page in `next_action` expires. Returned only while the status is `action_required`
    #[schema(value_type = Option<PrimitiveDateTime>, example = "2023-01-18T11:04:09.922Z")]
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    pub expires_at: Option<PrimitiveDateTime>,

    /// The saved card's payment method id
    #[schema(value_type = Option<String>)]
    pub payment_method_id: Option<id_type::GlobalPaymentMethodId>,
}

/// Fetches the network token and a one-time cryptogram for one payment on an instruction's mandate
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AgenticCredentialRequest {
    /// The customer who approved the instruction
    #[schema(value_type = String, max_length = 64, example = "0a_cus_01926c58bc6e77c09e809964e72af8c8")]
    pub customer_id: id_type::GlobalCustomerId,

    /// The instruction the customer approved
    pub instruction_id: String,

    /// The instruction's mandate this payment pays
    pub mandate_id: String,

    /// The payment's amount in minor units
    #[schema(value_type = i64, example = 2500)]
    pub amount: MinorUnit,

    /// The payment's currency
    #[schema(value_type = Currency)]
    pub currency: enums::Currency,

    /// The merchant the payment is made at
    pub merchant_data: MerchantData,

    /// The items paid for
    pub order_details: Option<Vec<OrderDetailsWithAmount>>,
}

/// The network token and one-time cryptogram for one payment
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AgenticCredentialResponse {
    /// The network token
    #[schema(value_type = String)]
    pub token_number: Secret<String>,

    /// The network token's expiry month
    #[schema(value_type = String)]
    pub token_exp_month: Secret<String>,

    /// The network token's expiry year
    #[schema(value_type = String)]
    pub token_exp_year: Secret<String>,

    /// The one-time cryptogram, sent as the card's CVV
    #[schema(value_type = String)]
    pub cryptogram: Secret<String>,

    /// The cryptogram's type
    #[schema(example = "DYNAMIC_CARD_SECURITY_CODE")]
    pub cryptogram_type: String,

    /// Time when the cryptogram expires
    #[schema(value_type = Option<PrimitiveDateTime>, example = "2023-01-18T11:04:09.922Z")]
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    pub cryptogram_expires_at: Option<PrimitiveDateTime>,

    /// The credential's id, to report the payment's outcome with
    pub transaction_reference_id: String,
}

/// The merchant a payment is made at
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct MerchantData {
    /// The merchant's name
    pub name: String,

    /// The merchant's website
    #[schema(value_type = String, example = "https://www.example.com")]
    pub url: Url,

    /// The merchant's country
    #[schema(value_type = Option<CountryAlpha2>, example = "US")]
    pub country: Option<enums::CountryAlpha2>,

    /// Four-digit code assigned based on business type
    #[schema(value_type = Option<MerchantCategoryCode>, example = "5411")]
    pub category_code: Option<enums::MerchantCategoryCode>,
}

common_utils::impl_api_event_type!(
    Miscellaneous,
    (AgenticCredentialRequest, AgenticCredentialResponse)
);
