use std::fmt::Debug;

use api_models::enums as api_enums;
use cards::{CardNumber, NetworkToken};
#[cfg(feature = "v2")]
use common_types::primitive_wrappers;
#[cfg(feature = "v2")]
use common_utils::generate_id;
use common_utils::id_type;
#[cfg(feature = "v2")]
use hyperswitch_domain_models::payment_method_data::NetworkTokenDetails;
use hyperswitch_masking::Secret;
use router_env::logger;
use serde::{Deserialize, Serialize};

use crate::{
    consts,
    types::{api, domain},
};
#[cfg(feature = "v2")]
use crate::{routes::app::SessionState, types::storage};

pub trait VaultingInterface {
    fn get_vaulting_request_url() -> &'static str;

    fn get_vaulting_flow_name() -> &'static str;

    fn supports_jws_response() -> bool {
        false
    }
}

#[cfg(feature = "v1")]
#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct VaultFingerprintRequest {
    pub data: String,
    pub key: hyperswitch_domain_models::vault::V1VaultEntityId,
}

#[cfg(feature = "v1")]
#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct GenericVaultRetrieveRequest {
    pub entity_id: id_type::CustomerId,
    pub vault_id: domain::VaultId,
}

#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct VaultFingerprintRequestNew {
    pub data: String,
    pub key: String,
}

#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct VaultFingerprintResponse {
    pub fingerprint_id: String,
}

/// A batched request to the fingerprint API: `batch_data` in place of `data` and `key`.
#[cfg(feature = "v2")]
#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct VaultBatchFingerprintRequest {
    pub batch_data: Vec<VaultBatchFingerprintEntry>,
}

/// `label` is opaque to the vault and keys the entry's fingerprint in the response.
#[cfg(feature = "v2")]
#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct VaultBatchFingerprintEntry {
    pub label: String,
    pub data: Secret<String>,
    pub key: Secret<String>,
}

#[cfg(feature = "v2")]
#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct VaultBatchFingerprintResponse {
    pub fingerprints: std::collections::HashMap<String, String>,
}

#[cfg(feature = "v1")]
#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct AddVaultRequest<D> {
    pub entity_id: hyperswitch_domain_models::vault::V1VaultEntityId,
    pub vault_id: domain::VaultId,
    pub data: D,
    pub ttl: i64,
}

#[cfg(feature = "v1")]
#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct AddCompatVaultRequest<D> {
    pub entity_id: id_type::CustomerId,
    pub vault_id: domain::VaultId,
    pub data: D,
    pub ttl: i64,
}

#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct AddVaultRequestNew<D> {
    pub entity_id: id_type::MerchantId,
    pub vault_id: domain::VaultId,
    pub data: D,
    pub ttl: i64,
}

#[cfg(feature = "v2")]
#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct AddVaultRequest<D> {
    pub entity_id: id_type::GlobalCustomerId,
    pub vault_id: domain::VaultId,
    pub data: D,
    pub ttl: i64,
}

#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct AddVaultResponse {
    #[cfg(feature = "v2")]
    pub entity_id: Option<String>,
    #[cfg(feature = "v1")]
    pub entity_id: Option<id_type::CustomerId>,
    #[cfg(feature = "v2")]
    pub vault_id: domain::VaultId,
    #[cfg(feature = "v1")]
    pub vault_id: hyperswitch_domain_models::router_response_types::VaultIdType,
    pub fingerprint_id: Option<String>,
}

#[cfg(feature = "v1")]
#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct InternalAddVaultResponse {
    pub entity_id: Option<hyperswitch_domain_models::vault::V1VaultEntityId>,
    pub vault_id: domain::VaultId,
    pub fingerprint_id: Option<String>,
}

#[cfg(feature = "v1")]
#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct InternalAddVaultResponseNew {
    pub entity_id: Option<id_type::MerchantId>,
    pub vault_id: domain::VaultId,
    pub fingerprint_id: Option<String>,
}

#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct AddVault;

#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct GetVaultFingerprint;

#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct VaultRetrieve;

#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct VaultDelete;

impl VaultingInterface for AddVault {
    fn get_vaulting_request_url() -> &'static str {
        consts::V2_ADD_VAULT_REQUEST_URL
    }

    fn get_vaulting_flow_name() -> &'static str {
        consts::V2_VAULT_ADD_FLOW_TYPE
    }
}

impl VaultingInterface for GetVaultFingerprint {
    fn get_vaulting_request_url() -> &'static str {
        consts::V2_VAULT_FINGERPRINT_REQUEST_URL
    }

    fn get_vaulting_flow_name() -> &'static str {
        consts::V2_VAULT_GET_FINGERPRINT_FLOW_TYPE
    }

    // Fingerprint responses can omit encryption, but must still be signed.
    fn supports_jws_response() -> bool {
        true
    }
}

impl VaultingInterface for VaultRetrieve {
    fn get_vaulting_request_url() -> &'static str {
        consts::V2_VAULT_RETRIEVE_REQUEST_URL
    }

    fn get_vaulting_flow_name() -> &'static str {
        consts::V2_VAULT_RETRIEVE_FLOW_TYPE
    }
}

impl VaultingInterface for VaultDelete {
    fn get_vaulting_request_url() -> &'static str {
        consts::V2_VAULT_DELETE_REQUEST_URL
    }

    fn get_vaulting_flow_name() -> &'static str {
        consts::V2_VAULT_DELETE_FLOW_TYPE
    }
}

#[derive(Debug)]
pub struct EntityCreate;

impl VaultingInterface for EntityCreate {
    fn get_vaulting_request_url() -> &'static str {
        consts::LOCKER_ENTITY_CREATE_REQUEST_URL
    }

    fn get_vaulting_flow_name() -> &'static str {
        consts::LOCKER_ENTITY_CREATE_FLOW_TYPE
    }
}

#[derive(Debug, serde::Serialize)]
pub struct EntityCreateRequest {
    pub entity_id: id_type::MerchantId,
}

#[derive(Debug, serde::Deserialize)]
pub struct EntityCreateResponse {
    pub entity_id: String,
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub created_at: time::PrimitiveDateTime,
}

#[cfg(feature = "v2")]
pub struct SavedPMLPaymentsInfo {
    pub payment_intent: storage::PaymentIntent,
    pub profile: domain::Profile,
    pub collect_cvv_during_payment: Option<primitive_wrappers::ShouldCollectCvvDuringPayment>,
    pub off_session_payment_flag: bool,
    pub is_connector_agnostic_mit_enabled: bool,
}

#[cfg(feature = "v1")]
#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct VaultRetrieveRequest {
    pub entity_id: hyperswitch_domain_models::vault::V1VaultEntityId,
    pub vault_id: domain::VaultId,
}

#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct VaultRetrieveRequestNew {
    pub entity_id: id_type::MerchantId,
    pub vault_id: domain::VaultId,
}

#[cfg(feature = "v2")]
#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct VaultRetrieveRequest {
    pub entity_id: id_type::GlobalCustomerId,
    pub vault_id: domain::VaultId,
}

#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct VaultRetrieveResponse {
    pub data: hyperswitch_domain_models::vault::PaymentMethodVaultingData,
}

#[cfg(feature = "v2")]
#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct VaultDeleteRequest {
    pub entity_id: id_type::GlobalCustomerId,
    pub vault_id: domain::VaultId,
}

#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct VaultDeleteRequestNew {
    pub entity_id: id_type::MerchantId,
    pub vault_id: domain::VaultId,
}

#[cfg(feature = "v2")]
#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct VaultDeleteResponse {
    pub entity_id: id_type::GlobalCustomerId,
    pub vault_id: domain::VaultId,
}

#[cfg(feature = "v1")]
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardData {
    pub card_number: CardNumber,
    pub exp_month: Secret<String>,
    pub exp_year: Secret<String>,
    pub card_security_code: Option<Secret<String>>,
}

#[cfg(feature = "v2")]
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardData {
    pub card_number: CardNumber,
    pub exp_month: Secret<String>,
    pub exp_year: Secret<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub card_security_code: Option<Secret<String>>,
}

#[cfg(feature = "v1")]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderData {
    pub consent_id: String,
    pub customer_id: id_type::CustomerId,
}

#[cfg(feature = "v2")]
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderData {
    pub consent_id: String,
    pub customer_id: id_type::GlobalCustomerId,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiPayload {
    pub service: String,
    pub card_data: Secret<String>, //encrypted card data
    pub order_data: OrderData,
    pub should_send_token: bool,
    pub key_id: Secret<String>,
    #[serde(rename = "skipAUP", skip_serializing_if = "Option::is_none")]
    pub skip_aup: Option<bool>,
    /// Sent only when the merchant has one, so the request is unchanged for other merchants.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sub_merchant_id: Option<String>,
}

#[derive(Debug, Deserialize, Eq, PartialEq)]
pub struct CardNetworkTokenResponse {
    pub payload: Secret<String>, //encrypted payload
}

#[cfg(feature = "v2")]
#[derive(Debug, Serialize)]
pub struct NTEligibilityRequest {
    pub check_tokenize_support: bool,
}

#[cfg(feature = "v2")]
#[derive(Debug, serde::Deserialize, serde::Serialize, Clone)]
pub struct NTEligibilityResponse {
    /// country associated with the card
    pub country: Option<String>,
    /// extended card type
    pub extended_card_type: Option<String>,
    /// card brand (like VISA, MASTERCARD etc)
    pub brand: Option<String>,
    /// bank code as per juspay
    pub juspay_bank_code: Option<String>,
    /// object type
    pub object: Option<String>,
    /// card bin length
    pub id: String,
    /// card sub type
    pub card_sub_type: Option<String>,
    /// indicates whether the (merchant + card_bin) is enabled tokenization
    #[serde(default)]
    pub tokenize_support: bool,

    /// card type (like CREDIT, DEBIT etc)
    #[serde(rename = "type")]
    pub card_type: Option<String>,
    /// bank associated with the card
    pub bank: Option<String>,
}
#[cfg(feature = "v1")]
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardNetworkTokenResponsePayload {
    pub card_brand: api_enums::CardNetwork,
    pub card_fingerprint: Option<Secret<String>>,
    pub card_reference: String,
    pub correlation_id: String,
    pub customer_id: String,
    pub par: String,
    pub token: CardNumber,
    pub token_expiry_month: Secret<String>,
    pub token_expiry_year: Secret<String>,
    pub token_isin: String,
    pub token_last_four: String,
    pub token_status: String,
    pub account_updater_status: Option<CardAccountUpdaterStatus>,
}

#[cfg(feature = "v2")]
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerateNetworkTokenResponsePayload {
    pub card_brand: api_enums::CardNetwork,
    pub card_fingerprint: Option<Secret<String>>,
    pub card_reference: String,
    pub correlation_id: String,
    pub customer_id: String,
    pub par: String,
    pub token: NetworkToken,
    pub token_expiry_month: Secret<String>,
    pub token_expiry_year: Secret<String>,
    pub token_isin: String,
    pub token_last_four: String,
    pub token_status: String,
    pub account_updater_status: Option<CardAccountUpdaterStatus>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CardAccountUpdaterStatus {
    NotAttempted,
    NoUpdate,
    Failed,
    Updated,
}

#[cfg(feature = "v1")]
#[derive(Debug, Serialize)]
pub struct GetCardToken {
    pub card_reference: String,
    pub customer_id: id_type::CustomerId,
}

#[cfg(feature = "v2")]
#[derive(Debug, Serialize)]
pub struct GetCardToken {
    pub card_reference: String,
    pub customer_id: id_type::GlobalCustomerId,
}

#[cfg(feature = "v1")]
#[derive(Debug, Deserialize)]
pub struct AuthenticationDetails {
    pub cryptogram: Secret<String>,
    pub token: NetworkToken,
}

#[cfg(feature = "v2")]
#[derive(Debug, Deserialize)]
pub struct AuthenticationDetails {
    pub cryptogram: Secret<String>,
    pub token: NetworkToken,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct TokenDetails {
    pub exp_month: Secret<String>,
    pub exp_year: Secret<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct TokenCardDetails {
    pub par: Secret<String>,
}

#[derive(Debug, Deserialize)]
pub struct TokenResponse {
    pub authentication_details: AuthenticationDetails,
    pub network: api_enums::CardNetwork,
    pub token_details: TokenDetails,
    pub eci: Option<String>,
    pub card_type: Option<String>,
    pub issuer: Option<String>,
    pub nickname: Option<Secret<String>>,
    pub card_details: Option<TokenCardDetails>,
}

#[cfg(feature = "v1")]
#[derive(Debug, Serialize, Deserialize)]
pub struct DeleteCardToken {
    pub card_reference: String, //network token requestor ref id
    pub customer_id: id_type::CustomerId,
}

#[cfg(feature = "v2")]
#[derive(Debug, Serialize, Deserialize)]
pub struct DeleteCardToken {
    pub card_reference: String, //network token requestor ref id
    pub customer_id: id_type::GlobalCustomerId,
}

#[derive(Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "UPPERCASE")]
pub enum DeleteNetworkTokenStatus {
    Success,
}

#[derive(Debug, Deserialize, Eq, PartialEq)]
pub struct NetworkTokenErrorInfo {
    pub code: String,
    pub user_message: Option<String>,
    pub developer_message: Option<String>,
    pub request_id: Option<String>,
}

#[derive(Debug, Deserialize, Eq, PartialEq)]
pub struct NetworkTokenErrorResponse {
    pub error: Option<bool>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub user_message: Option<String>,
    pub error_info: NetworkTokenErrorInfo,
}

#[derive(Debug, Deserialize, Eq, PartialEq)]
pub struct DeleteNetworkTokenResponse {
    pub status: DeleteNetworkTokenStatus,
}

#[cfg(feature = "v1")]
#[derive(Debug, Serialize, Deserialize)]
pub struct CheckTokenStatus {
    pub card_reference: String,
    pub customer_id: id_type::CustomerId,
}

#[cfg(feature = "v2")]
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckTokenStatus {
    pub card_reference: String,
    pub customer_id: id_type::GlobalCustomerId,
}

#[derive(Debug, Deserialize, Clone)]
#[serde(rename_all = "UPPERCASE")]
pub enum TokenStatus {
    Active,
    Inactive,
    Suspended,
    Expired,
    Deleted,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckTokenStatusResponsePayload {
    pub token_status: TokenStatus,
    pub token_expiry_month: Option<Secret<String>>,
    pub token_expiry_year: Option<Secret<String>>,
    pub card_last_four: Option<String>,
    pub card_expiry_month: Option<Secret<String>>,
    pub card_expiry_year: Option<Secret<String>>,
    pub token_last_four: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CheckTokenStatusResponse {
    pub payload: CheckTokenStatusResponsePayload,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct NetworkTokenRequestorData {
    pub card_reference: String,
    pub customer_id: String,
    pub expiry_year: Secret<String>,
    pub expiry_month: Secret<String>,
}

impl NetworkTokenRequestorData {
    pub fn is_update_required(
        &self,
        data_stored_in_vault: api::payment_methods::CardDetailFromLocker,
    ) -> bool {
        //if the expiry year and month in the vault are not the same as the ones in the requestor data,
        //then we need to update the vault data with the updated expiry year and month.
        !((data_stored_in_vault.expiry_year.unwrap_or_default() == self.expiry_year)
            && (data_stored_in_vault.expiry_month.unwrap_or_default() == self.expiry_month))
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct NetworkTokenMetaDataUpdateBody {
    pub token: NetworkTokenRequestorData,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct PanMetadataUpdateBody {
    pub card: NetworkTokenRequestorData,
}

/// Write mode for vault operations
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum WriteMode {
    Insert,
    Upsert,
}
#[derive(Debug, Clone, Serialize)]
pub struct AddVaultQueryParam {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<WriteMode>,
}

#[derive(Debug, Clone, Serialize)]
pub enum VaultQueryParam {
    Add(AddVaultQueryParam),
}

impl VaultQueryParam {
    pub fn to_query_value(&self) -> Option<serde_json::Value> {
        match self {
            Self::Add(params) => match serde_json::to_value(params) {
                Ok(value) => Some(value),
                Err(error) => {
                    logger::error!(
                        error = ?error,
                        params = ?params,
                        "Failed to serialize VaultQueryParam::Add to JSON value"
                    );
                    None
                }
            },
        }
    }
}

impl From<WriteMode> for VaultQueryParam {
    fn from(mode: WriteMode) -> Self {
        Self::Add(AddVaultQueryParam { mode: Some(mode) })
    }
}

/// Determines when a payment method is written to durable storage relative to the payment.
#[derive(
    Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, strum::Display, strum::EnumString,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum PaymentMethodIntegrationType {
    /// Vault the card at session confirm, before the payment is attempted.
    VaultThenPay,
    /// Vault the card only once the payment has been acknowledged.
    PayThenVault,
}

#[cfg(feature = "v2")]
pub struct PaymentMethodUpdateHandler<'a> {
    pub platform: &'a hyperswitch_domain_models::platform::Platform,
    pub profile: &'a hyperswitch_domain_models::business_profile::Profile,
    pub request: hyperswitch_domain_models::payment_methods::PaymentMethodUpdate,
    pub payment_method: hyperswitch_domain_models::payment_methods::PaymentMethod,
    pub insert_promoted_record: bool,
    pub state: &'a SessionState,
}
