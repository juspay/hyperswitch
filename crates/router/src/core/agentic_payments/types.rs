use common_enums::enums;
use common_utils::{
    id_type, pii,
    types::{StringMajorUnit, Url},
};
use hyperswitch_masking::Secret;
use serde::{Deserialize, Serialize};

/// The flow a card is added under
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CardAddFlow {
    AgenticEnrollment,
}

/// Starts a session where the customer adds a card and creates a passkey
#[derive(Debug, Clone, Serialize)]
pub struct CardAddRequest {
    pub flow: CardAddFlow,
    pub customer_id: id_type::GlobalCustomerId,
    pub customer_email: pii::Email,
    pub return_url: String,
}

/// The add-card session
#[derive(Debug, Deserialize)]
pub struct CardAddResponse {
    pub session_id: String,
    pub auth_url: Url,
    pub expires_in: i64,
}

/// Reads where a session stands
#[derive(Debug, Clone)]
pub struct SessionStatusRequest {
    pub session_id: String,
}

/// The status of an add-card or instruction approval session
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SessionStatus {
    ActionRequired,
    Enrolled,
    Approved,
    Cancelled,
    Failed,
    #[serde(other)]
    Unknown,
}

/// Where a session stands, with the saved card once there is one
#[derive(Debug, Deserialize)]
pub struct SessionStatusResponse {
    pub status: SessionStatus,
    pub card_reference: Option<Secret<String>>,
    pub card_details: Option<CardDetails>,
    pub error_message: Option<String>,
}

/// The saved card's display details
#[derive(Debug, Default, Deserialize)]
pub struct CardDetails {
    pub card_isin: Option<String>,
    pub card_last_four: Option<String>,
    pub card_exp_month: Option<Secret<String>>,
    pub card_exp_year: Option<Secret<String>>,
    pub name_on_card: Option<Secret<String>>,
    pub card_brand: Option<String>,
    pub card_type: Option<String>,
}

/// The merchant a payment is made at
#[derive(Debug, Clone, Serialize)]
pub struct Merchant {
    pub name: String,
    pub url: Url,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub country: Option<enums::CountryAlpha2>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category_code: Option<enums::MerchantCategoryCode>,
}

/// An item paid for
#[derive(Debug, Clone, Serialize)]
pub struct Item {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item_id: Option<String>,
    pub name: String,
    pub quantity: u16,
    pub unit_price: StringMajorUnit,
}

/// The purchase type an instruction is set up with
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PurchaseType {
    Hitl,
}

/// A purchase the customer approves
#[derive(Debug, Clone, Serialize)]
pub struct Purchase {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub amount: StringMajorUnit,
    pub currency: enums::Currency,
    pub merchant: Merchant,
    /// When the mandate ends, in Unix seconds
    #[serde(skip_serializing_if = "Option::is_none")]
    pub valid_until: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<Item>>,
}

/// Sets up an instruction for the customer to approve with their passkey
#[derive(Debug, Clone, Serialize)]
pub struct InstructionSetupRequest {
    pub customer_id: id_type::GlobalCustomerId,
    pub card_reference: Secret<String>,
    pub purchase_type: PurchaseType,
    pub return_url: String,
    pub consumer_prompt: Secret<String>,
    pub purchases: Vec<Purchase>,
}

/// A mandate of a new instruction
#[derive(Debug, Deserialize)]
pub struct InstructionMandate {
    pub mandate_id: String,
    /// The id of the purchase the mandate is for, returned only when the setup sent one
    pub purchase_id: Option<String>,
    /// When the mandate ends, in Unix seconds
    pub valid_until: Option<i64>,
}

/// The new instruction and the session where the customer approves it
#[derive(Debug, Deserialize)]
pub struct InstructionSetupResponse {
    pub session_id: String,
    pub auth_url: Url,
    pub expires_in: i64,
    pub instruction_id: String,
    /// One per purchase, in the order of the purchases
    pub mandates: Vec<InstructionMandate>,
}

/// Reads where an approved instruction stands
#[derive(Debug, Clone)]
pub struct InstructionStatusRequest {
    pub instruction_id: String,
    pub customer_id: id_type::GlobalCustomerId,
}

/// The status of an approved instruction
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum InstructionStatus {
    Active,
    Completed,
    Cancelled,
    Expired,
    #[serde(other)]
    Unknown,
}

/// Where an approved instruction stands
#[derive(Debug, Deserialize)]
pub struct InstructionStatusResponse {
    pub status: InstructionStatus,
}

/// Cancels an approved instruction
#[derive(Debug, Clone, Serialize)]
pub struct InstructionCancelRequest {
    pub customer_id: id_type::GlobalCustomerId,
    pub instruction_id: String,
}

/// The status of a cancelled instruction
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum InstructionCancelStatus {
    Cancelled,
    #[serde(other)]
    Unknown,
}

/// The cancelled instruction
#[derive(Debug, Deserialize)]
pub struct InstructionCancelResponse {
    pub status: InstructionCancelStatus,
}

/// Fetches the credential for one payment on a mandate
#[derive(Debug, Clone, Serialize)]
pub struct CredentialRequest {
    pub instruction_id: String,
    pub customer_id: id_type::GlobalCustomerId,
    pub mandate_id: String,
    pub amount: StringMajorUnit,
    pub currency: enums::Currency,
    pub merchant: Merchant,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<Item>>,
}

/// The credential for one payment on a mandate
#[derive(Debug, Deserialize)]
pub struct CredentialResponse {
    pub transaction_reference_id: String,
    pub token_number: Secret<String>,
    pub token_exp_month: Secret<String>,
    pub token_exp_year: Secret<String>,
    pub cryptogram: Secret<String>,
    pub cryptogram_type: String,
    pub cryptogram_expires_at: Option<i64>,
}

/// A refused request
#[derive(Debug, Default, Deserialize)]
pub struct ErrorResponse {
    pub error_message: Option<String>,
    pub user_message: Option<String>,
}
