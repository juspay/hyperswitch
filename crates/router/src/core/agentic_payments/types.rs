use api_models::agentic_payments::AgenticCredentialResponse;
use common_enums::enums;
use common_utils::{
    id_type, pii,
    types::{StringMajorUnit, Url},
};
use hyperswitch_masking::Secret;
use serde::{Deserialize, Serialize};
use time::{OffsetDateTime, PrimitiveDateTime};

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

impl From<CredentialResponse> for AgenticCredentialResponse {
    fn from(response: CredentialResponse) -> Self {
        Self {
            token_number: response.token_number,
            token_exp_month: response.token_exp_month,
            token_exp_year: response.token_exp_year,
            cryptogram: response.cryptogram,
            cryptogram_type: response.cryptogram_type,
            cryptogram_expires_at: response
                .cryptogram_expires_at
                .and_then(|expires_at| OffsetDateTime::from_unix_timestamp(expires_at).ok())
                .map(|expires_at| PrimitiveDateTime::new(expires_at.date(), expires_at.time())),
            transaction_reference_id: response.transaction_reference_id,
        }
    }
}

/// A refused request
#[derive(Debug, Default, Deserialize)]
pub struct ErrorResponse {
    pub error_message: Option<String>,
    pub user_message: Option<String>,
}
