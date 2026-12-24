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

/// Sets up an instruction: the purchases the customer approves once with their passkey
#[cfg(feature = "v1")]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AgenticInstructionCreateRequest {
    /// The customer's global id, from creating the customer
    #[schema(value_type = String, max_length = 64, example = "0a_cus_01926c58bc6e77c09e809964e72af8c8")]
    pub customer_id: id_type::GlobalCustomerId,

    /// The customer's card enrolled for agentic payments
    #[schema(example = "12345_pm_01926c58bc6e77c09e809964e72af8c8")]
    pub payment_method_id: String,

    /// How the agent can pay. It applies to every mandate
    #[schema(value_type = AgenticPurchaseType)]
    pub purchase_type: enums::AgenticPurchaseType,

    /// What the customer asked the agent for, in their own words. The approval page shows it
    #[schema(value_type = String, example = "Buy running socks from Store A")]
    pub consumer_prompt: Secret<String>,

    /// Where the customer is sent after the approval page
    #[schema(value_type = String, example = "https://www.example.com/approved")]
    pub return_url: Url,

    /// The purchases the customer approves, 1 to 10, all in one currency. Each becomes a mandate
    pub mandates: Vec<AgenticMandateRequest>,
}

/// A purchase the customer approves: what one mandate allows
#[cfg(feature = "v1")]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AgenticMandateRequest {
    /// The store the mandate is paid at. Its profile gives the store's name, website (`return_url`), country (`merchant_business_country`) and category code
    #[schema(value_type = String, example = "pro_abcdefghijklmnop")]
    pub profile_id: id_type::ProfileId,

    /// The most one payment on the mandate can charge, in minor units
    #[schema(value_type = i64, example = 2500)]
    pub amount: MinorUnit,

    /// The mandate's currency, the same for every mandate of the instruction
    #[schema(value_type = Currency)]
    pub currency: enums::Currency,

    /// The merchant's id for the mandate/purchase, returned next to its `mandate_id`.
    #[schema(example = "cart-1001-store-a")]
    pub reference_id: String,

    /// The items bought. Their `quantity × amount` must add up to the mandate's `amount`
    pub order_details: Option<Vec<OrderDetailsWithAmount>>,

    /// When the mandate ends. From 15 minutes to 7 days ahead, 1 hour by default
    #[schema(value_type = Option<PrimitiveDateTime>, example = "2023-01-18T11:04:09.922Z")]
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    pub effective_until: Option<PrimitiveDateTime>,
}

/// The instruction, its mandates and the page where the customer approves it
#[cfg(feature = "v1")]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AgenticInstructionCreateResponse {
    /// The instruction. Send it with every payment on it and with a cancel
    pub instruction_id: String,

    /// How the agent can pay
    #[schema(value_type = AgenticPurchaseType)]
    pub purchase_type: enums::AgenticPurchaseType,

    /// The mandates, in the order of the request
    pub mandates: Vec<AgenticMandateResponse>,

    /// The page where the customer approves the instruction
    pub customer_action: AgenticCustomerAction,
}

/// A mandate, next to the merchant's reference for it
#[cfg(feature = "v1")]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AgenticMandateResponse {
    /// The mandate. Send it, with the `instruction_id`, in the payment that pays this purchase
    pub mandate_id: String,

    /// The merchant's id for the mandate
    #[schema(example = "cart-1001-store-a")]
    pub reference_id: String,
}

/// The page where the customer approves an instruction
#[cfg(feature = "v1")]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AgenticCustomerAction {
    /// The approval session. Read it with `GET /agentic-instructions/sessions/{session_id}` when the customer doesn't come back
    #[schema(example = "ais_7d2a91c0e4f84b6a9e1c")]
    pub session_id: String,

    /// The page to open for the customer. When they finish, they are sent to the `return_url`
    #[schema(value_type = String)]
    pub auth_url: Url,

    /// Time when `auth_url` stops working
    #[schema(value_type = PrimitiveDateTime, example = "2023-01-18T11:04:09.922Z")]
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub expires_at: PrimitiveDateTime,
}

/// Where an instruction's approval session stands
#[cfg(feature = "v1")]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AgenticInstructionSessionResponse {
    /// The approval session
    #[schema(example = "ais_7d2a91c0e4f84b6a9e1c")]
    pub session_id: String,

    /// The session's status
    #[schema(value_type = AgenticInstructionSessionStatus)]
    pub status: enums::AgenticInstructionSessionStatus,

    /// The instruction the session approves
    pub instruction_id: String,

    /// Why the session failed. Returned only while the status is `failed`
    pub error_message: Option<String>,
}

/// Cancels an instruction right away, so none of its mandates can be paid afterwards
#[cfg(feature = "v1")]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AgenticInstructionCancelRequest {
    /// The global id of the customer the instruction belongs to
    #[schema(value_type = String, max_length = 64, example = "0a_cus_01926c58bc6e77c09e809964e72af8c8")]
    pub customer_id: id_type::GlobalCustomerId,

    /// The instruction to cancel
    pub instruction_id: String,
}

/// The cancelled instruction
#[cfg(feature = "v1")]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AgenticInstructionCancelResponse {
    /// The cancelled instruction, as returned when it was set up. None of its mandates can be paid any more
    pub instruction_id: String,

    /// The instruction's status: `revoked` once cancelled, else `requires_customer_action`
    #[schema(value_type = AgenticInstructionSessionStatus)]
    pub status: enums::AgenticInstructionSessionStatus,
}

common_utils::impl_api_event_type!(
    Miscellaneous,
    (AgenticCredentialRequest, AgenticCredentialResponse)
);

#[cfg(feature = "v1")]
common_utils::impl_api_event_type!(
    Miscellaneous,
    (
        AgenticInstructionCreateRequest,
        AgenticInstructionCreateResponse,
        AgenticInstructionSessionResponse,
        AgenticInstructionCancelRequest,
        AgenticInstructionCancelResponse
    )
);
