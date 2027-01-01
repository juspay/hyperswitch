#[cfg(feature = "v1")]
use common_utils::{errors::ValidationError, fp_utils::when};
use common_utils::{
    events::{ApiEventMetric, ApiEventsType},
    id_type,
    types::{MinorUnit, Url},
};
use hyperswitch_masking::Secret;
use serde::{Deserialize, Serialize};
use time::PrimitiveDateTime;
use utoipa::ToSchema;

#[cfg(feature = "v1")]
use crate::consts;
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

/// Fetches the network token and a one-time cryptogram for one payment on an instruction's agentic mandate
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AgenticCredentialRequest {
    /// The customer who approved the instruction
    #[schema(value_type = String, max_length = 64, example = "0a_cus_01926c58bc6e77c09e809964e72af8c8")]
    pub customer_id: id_type::GlobalCustomerId,

    /// The instruction the customer approved
    pub instruction_id: String,

    /// The instruction's agentic mandate this payment pays
    pub agentic_mandate_id: String,

    /// The payment's amount in minor units
    #[schema(value_type = i64, example = 2500)]
    pub amount: MinorUnit,

    /// The payment's currency
    #[schema(value_type = Currency)]
    pub currency: enums::Currency,

    /// The store the payment is made at
    pub store_details: StoreDetails,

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

/// The store a payment is made at
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct StoreDetails {
    /// The store's name
    pub name: String,

    /// The store's website
    #[schema(value_type = String, example = "https://www.example.com")]
    pub url: Url,

    /// The store's country
    #[schema(value_type = Option<CountryAlpha2>, example = "US")]
    pub country: Option<enums::CountryAlpha2>,

    /// Four-digit code assigned based on business type
    #[schema(value_type = Option<MerchantCategoryCode>, example = "5411")]
    pub category_code: Option<enums::MerchantCategoryCode>,
}

/// Sets up an instruction: the purchases the customer approves once with their passkey. The customer's global id goes in the `X-Customer-Id` header
#[cfg(feature = "v1")]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AgenticInstructionCreateRequest {
    /// The customer's card enrolled for agentic payments
    #[schema(example = "12345_pm_01926c58bc6e77c09e809964e72af8c8")]
    pub payment_method_id: String,

    /// How the agent can pay. It applies to every agentic mandate
    #[schema(value_type = AgenticPurchaseType)]
    pub purchase_type: enums::AgenticPurchaseType,

    /// What the customer asked the agent for, in their own words. The approval page shows it
    #[schema(value_type = String, example = "Buy running socks from Store A")]
    pub consumer_prompt: Secret<String>,

    /// Where the customer is sent after the approval page
    #[schema(value_type = String, example = "https://www.example.com/approved")]
    pub return_url: Url,

    /// The purchases the customer approves, 1 to 10, all in one currency. Each becomes an agentic mandate
    pub agentic_mandates: Vec<AgenticMandateRequest>,
}

#[cfg(feature = "v1")]
impl AgenticInstructionCreateRequest {
    /// Checks the agentic mandates before the instruction is set up
    pub fn validate(&self) -> Result<(), error_stack::Report<ValidationError>> {
        let no_agentic_mandates = ValidationError::InvalidValue {
            message:
                "agentic_invalid_instruction: an instruction needs at least one agentic mandate"
                    .to_string(),
        };
        let too_many_agentic_mandates = ValidationError::InvalidValue {
            message: format!(
                "agentic_invalid_instruction: an instruction has at most {} agentic mandates",
                consts::MAX_MANDATES_PER_AGENTIC_INSTRUCTION
            ),
        };
        let empty_order_reference_id = ValidationError::InvalidValue {
            message: "agentic_invalid_instruction: an order_reference_id can't be empty"
                .to_string(),
        };
        let currency_mismatch = ValidationError::InvalidValue {
            message: "agentic_invalid_instruction: every agentic mandate needs the same currency"
                .to_string(),
        };
        let amount_not_positive = ValidationError::InvalidValue {
            message: "agentic_invalid_instruction: every agentic mandate's amount must be above 0"
                .to_string(),
        };
        let duplicate_order_reference_id = ValidationError::InvalidValue {
            message: "agentic_invalid_instruction: every order_reference_id must be different"
                .to_string(),
        };

        let currency = self
            .agentic_mandates
            .first()
            .map(|mandate| mandate.currency)
            .ok_or(no_agentic_mandates)?;
        when(
            self.agentic_mandates.len() > consts::MAX_MANDATES_PER_AGENTIC_INSTRUCTION,
            || Err(too_many_agentic_mandates),
        )?;
        let mut order_reference_ids: Vec<&str> = Vec::with_capacity(self.agentic_mandates.len());
        for mandate in &self.agentic_mandates {
            let order_reference_id = mandate.order_reference_id.as_deref();
            when(order_reference_id.is_some_and(str::is_empty), || {
                Err(empty_order_reference_id.clone())
            })?;
            when(mandate.currency != currency, || {
                Err(currency_mismatch.clone())
            })?;
            when(mandate.amount <= MinorUnit::zero(), || {
                Err(amount_not_positive.clone())
            })?;
            when(
                order_reference_id.is_some_and(|id| order_reference_ids.contains(&id)),
                || Err(duplicate_order_reference_id.clone()),
            )?;
            order_reference_ids.extend(order_reference_id);
        }
        Ok(())
    }
}

/// A purchase the customer approves: what one agentic mandate allows
#[cfg(feature = "v1")]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AgenticMandateRequest {
    /// The store the agentic mandate is paid at. Its profile gives the store's name, website (`return_url`), country (`merchant_business_country`) and category code
    #[schema(value_type = String, example = "pro_abcdefghijklmnop")]
    pub profile_id: id_type::ProfileId,

    /// The most one payment on the agentic mandate can charge, in minor units
    #[schema(value_type = i64, example = 2500)]
    pub amount: MinorUnit,

    /// The agentic mandate's currency, the same for every agentic mandate of the instruction
    #[schema(value_type = Currency)]
    pub currency: enums::Currency,

    /// The merchant's reference for the order this agentic mandate pays, returned next to its `agentic_mandate_id`. Up to 50 characters, different for each agentic mandate
    #[schema(example = "cart-1001-store-a")]
    pub order_reference_id: Option<String>,

    /// The items bought. Their `quantity × amount` must add up to the agentic mandate's `amount`
    pub order_details: Option<Vec<OrderDetailsWithAmount>>,

    /// When the agentic mandate ends. From 15 minutes to 7 days ahead, 1 hour by default
    #[schema(value_type = Option<PrimitiveDateTime>, example = "2023-01-18T11:04:09.922Z")]
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    pub effective_until: Option<PrimitiveDateTime>,
}

/// The instruction, its agentic mandates and the page where the customer approves it
#[cfg(feature = "v1")]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AgenticInstructionCreateResponse {
    /// The instruction. Send it with every payment on it and with a cancel
    pub instruction_id: String,

    /// How the agent can pay
    #[schema(value_type = AgenticPurchaseType)]
    pub purchase_type: enums::AgenticPurchaseType,

    /// The agentic mandates, in the order of the request
    pub agentic_mandates: Vec<AgenticMandateResponse>,

    /// The page where the customer approves the instruction
    pub customer_action: AgenticCustomerAction,
}

/// An agentic mandate, next to the merchant's order reference for it
#[cfg(feature = "v1")]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AgenticMandateResponse {
    /// The agentic mandate. Send it, with the `instruction_id`, in the payment that pays this purchase
    pub agentic_mandate_id: String,

    /// The merchant's order reference for the agentic mandate. Returned only when it was sent
    #[schema(example = "cart-1001-store-a")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order_reference_id: Option<String>,

    /// When the agentic mandate ends
    #[schema(value_type = Option<PrimitiveDateTime>, example = "2023-01-18T11:04:09.922Z")]
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    pub effective_until: Option<PrimitiveDateTime>,
}

/// The page where the customer approves an instruction
#[cfg(feature = "v1")]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AgenticCustomerAction {
    /// The approval session. Read it with `GET /v1/agentic-instructions/sessions/{session_id}` when the customer doesn't come back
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

/// Cancels an instruction right away, so none of its agentic mandates can be paid afterwards. The global id of the customer the instruction belongs to goes in the `X-Customer-Id` header
#[cfg(feature = "v1")]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AgenticInstructionCancelRequest {
    /// The instruction to cancel
    pub instruction_id: String,
}

/// The cancelled instruction
#[cfg(feature = "v1")]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AgenticInstructionCancelResponse {
    /// The cancelled instruction, as returned when it was set up. None of its agentic mandates can be paid any more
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
