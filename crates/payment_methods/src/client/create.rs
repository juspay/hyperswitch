//! Create payment method flow types and dummy models.
use api_models::{payment_methods::BankRedirectDetail, payments};
use cards::CardNumber;
use common_utils::{
    id_type, pii,
    request::{Method, RequestContent},
    types::MinorUnit,
};
use hyperswitch_domain_models::payment_method_data::{
    BankDebitData, BankRedirectData, PaymentMethodData,
};
use hyperswitch_interfaces::micro_service::{MicroserviceClientError, MicroserviceClientErrorKind};
use hyperswitch_masking::Secret;
use serde::{Deserialize, Serialize};
use time::PrimitiveDateTime;

use crate::types::{BankDebitDetail, PaymentMethodResponseData};

/// V1-facing create flow type.
#[derive(Debug)]
pub struct CreatePaymentMethod;

#[derive(Debug)]
pub struct CreatePaymentMethodV1Request {
    pub merchant_id: id_type::MerchantId,
    pub payment_method: common_enums::PaymentMethod,
    pub payment_method_type: Option<common_enums::PaymentMethodType>,
    pub metadata: Option<pii::SecretSerdeValue>,
    pub customer_id: id_type::GlobalCustomerId, // Payment method data will be saved when customer acceptance is given, hence customer id will always be present
    /// The payment method data for the normal create flow. `None` for the external vault proxy
    /// flow, where `proxy_card_data` is set instead.
    pub payment_method_data: Option<PaymentMethodData>,
    pub billing: Option<hyperswitch_domain_models::address::Address>,
    pub network_tokenization: Option<common_types::payment_methods::NetworkTokenization>,
    pub storage_type: Option<common_enums::StorageType>,
    pub modular_service_prefix: String,
    /// When set, overrides `payment_method_data` and creates a ProxyCard payment method.
    pub proxy_card_data: Option<hyperswitch_domain_models::payment_method_data::ExternalVaultCard>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModularPMCreateRequest {
    pub payment_method_type: common_enums::PaymentMethod,
    pub payment_method_subtype: Option<common_enums::PaymentMethodType>,
    pub metadata: Option<pii::SecretSerdeValue>,
    pub customer_id: id_type::GlobalCustomerId,
    pub payment_method_data: PaymentMethodCreateData,
    pub billing: Option<payments::Address>,
    pub network_tokenization: Option<common_types::payment_methods::NetworkTokenization>,
    pub storage_type: Option<common_enums::StorageType>,
}

//This struct will be deprecated when we fully migrate to Modular PMs
//cannot reuse CardDetail since CardDetail under v2 does not have card_issuing_country code.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CardDetail {
    pub card_number: CardNumber,
    pub card_exp_month: Secret<String>,
    pub card_exp_year: Secret<String>,
    pub card_holder_name: Option<Secret<String>>,
    pub nick_name: Option<Secret<String>>,
    pub card_issuing_country: Option<String>,
    pub card_network: Option<common_enums::CardNetwork>,
    pub card_issuer: Option<String>,
    pub card_type: Option<common_enums::CardType>,
    pub card_subtype: Option<String>,
    pub card_segment_type: Option<common_enums::CardSegmentType>,
    pub funding_source: Option<common_enums::FundingSource>,
    pub card_cvc: Option<Secret<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WalletPaymentMethodData {
    ApplePay(Box<api_models::payment_methods::PaymentMethodDataWalletInfoRequest>),
    ApplePayDecrypted(Box<api_models::payment_methods::ApplePayDecryptedInfo>),
    GooglePay(Box<api_models::payment_methods::PaymentMethodDataWalletInfoRequest>),
    GooglePayDecrypted(Box<api_models::payment_methods::GooglePayDecryptedInfo>),
    PayPal(Box<payments::PaypalRedirection>),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaymentMethodCreateData {
    Card(CardDetail),
    ProxyCard(ProxyCardDetail),
    BankDebit(BankDebitDetail),
    Wallet(WalletPaymentMethodData),
    BankRedirect(BankRedirectDetail),
}

/// Tokenized card data for external vault proxy PM creation
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProxyCardDetail {
    pub card_number: Secret<String>,
    pub card_exp_month: Secret<String>,
    pub card_exp_year: Secret<String>,
    pub bin_number: Option<String>,
    pub last_four: Option<String>,
    pub card_issuer: Option<String>,
    pub card_network: Option<common_enums::CardNetwork>,
    pub card_type: Option<common_enums::CardType>,
    pub card_issuing_country: Option<String>,
    pub nick_name: Option<Secret<String>>,
    pub card_holder_name: Option<Secret<String>>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ModularPaymentMethodResponse {
    //payment method id
    pub id: String,
    pub merchant_id: id_type::MerchantId,
    pub customer_id: Option<id_type::CustomerId>,
    pub payment_method_type: Option<common_enums::PaymentMethod>,
    pub payment_method_subtype: Option<common_enums::PaymentMethodType>,
    pub recurring_enabled: Option<bool>,
    #[serde(with = "common_utils::custom_serde::iso8601::option")]
    pub created: Option<PrimitiveDateTime>,
    #[serde(with = "common_utils::custom_serde::iso8601::option")]
    pub last_used_at: Option<PrimitiveDateTime>,
    pub payment_method_data: Option<PaymentMethodResponseData>,
    pub connector_tokens: Option<Vec<ConnectorTokenDetails>>,
    pub network_token: Option<api_models::payment_methods::NetworkTokenResponse>,
    pub storage_type: Option<common_enums::StorageType>,
    pub billing: Option<hyperswitch_domain_models::address::Address>,
    pub status: Option<common_enums::PaymentMethodStatus>,
}

#[derive(Clone, Debug)]
pub struct CreatePaymentMethodResponse {
    //payment method id
    pub payment_method_id: String,
    pub merchant_id: id_type::MerchantId,
    pub customer_id: Option<id_type::CustomerId>,
    pub payment_method: Option<common_enums::PaymentMethod>,
    pub payment_method_type: Option<common_enums::PaymentMethodType>,
    pub recurring_enabled: Option<bool>,
    pub created: Option<PrimitiveDateTime>,
    pub last_used_at: Option<PrimitiveDateTime>,
    pub payment_method_data: Option<PaymentMethodResponseData>,
    pub connector_tokens: Option<Vec<ConnectorTokenDetails>>,
    pub network_token: Option<api_models::payment_methods::NetworkTokenResponse>,
    pub billing: Option<hyperswitch_domain_models::address::Address>,
    pub storage_type: Option<common_enums::StorageType>,
    pub status: Option<common_enums::PaymentMethodStatus>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectorTokenDetails {
    pub connector_id: id_type::MerchantConnectorAccountId,
    pub token_type: common_enums::TokenizationType,
    pub status: common_enums::ConnectorTokenStatus,
    pub connector_token_request_reference_id: Option<String>,
    pub original_payment_authorized_amount: Option<MinorUnit>,
    pub original_payment_authorized_currency: Option<common_enums::Currency>,
    pub metadata: Option<pii::SecretSerdeValue>,
    pub connector_customer_id: Option<String>,
    pub token: Secret<String>,
}

impl TryFrom<PaymentMethodData> for PaymentMethodCreateData {
    type Error = MicroserviceClientError;

    fn try_from(value: PaymentMethodData) -> Result<Self, Self::Error> {
        match value {
            PaymentMethodData::Card(card) => {
                let card_detail = CardDetail {
                    card_number: card.card_number,
                    card_exp_month: card.card_exp_month,
                    card_exp_year: card.card_exp_year,
                    card_holder_name: card.card_holder_name,
                    nick_name: card.nick_name,
                    card_issuing_country: card.card_issuing_country,
                    card_network: card.card_network,
                    card_issuer: card.card_issuer,
                    card_type: None,
                    card_subtype: card.card_subtype,
                    card_segment_type: card.card_segment_type,
                    funding_source: card.funding_source,
                    card_cvc: Some(card.card_cvc),
                };
                Ok(Self::Card(card_detail))
            }
            PaymentMethodData::CardWithOptionalCVC(card) => Ok(Self::Card(CardDetail {
                card_number: card.card_number,
                card_exp_month: card.card_exp_month,
                card_exp_year: card.card_exp_year,
                card_holder_name: card.card_holder_name,
                nick_name: card.nick_name,
                card_issuing_country: card.card_issuing_country,
                card_network: card.card_network,
                card_issuer: card.card_issuer,
                card_type: None,
                card_subtype: card.card_subtype,
                card_segment_type: card.card_segment_type,
                funding_source: card.funding_source,
                card_cvc: card.card_cvc,
            })),
            PaymentMethodData::BankDebit(bank_debit) => match bank_debit {
                BankDebitData::AchBankDebit {
                    account_number,
                    routing_number,
                    bank_account_holder_name,
                    bank_type,
                    bank_holder_type,
                    bank_name,
                    ..
                } => {
                    let bank_debit_detail = BankDebitDetail::Ach {
                        account_number,
                        routing_number,
                        bank_account_holder_name,
                        bank_type,
                        bank_holder_type,
                        bank_name,
                    };
                    Ok(Self::BankDebit(bank_debit_detail))
                }
                _ => Err(MicroserviceClientError {
                    operation: "CreatePaymentMethodV1Request to ModularPMCreateRequest".to_string(),
                    kind: MicroserviceClientErrorKind::InvalidRequest(
                        "Only ACH bank debit is supported for modular PM creation".to_string(),
                    ),
                }),
            },
            PaymentMethodData::BankRedirect(bank_redirect) => match bank_redirect {
                BankRedirectData::BancontactCard {
                    card_number: _,
                    card_exp_month: _,
                    card_exp_year: _,
                    card_holder_name: _,
                } => {
                    let bank_redirect_detail = BankRedirectDetail::BancontactCard {};
                    Ok(Self::BankRedirect(bank_redirect_detail))
                }
                _ => Err(MicroserviceClientError {
                    operation: "CreatePaymentMethodV1Request to ModularPMCreateRequest".to_string(),
                    kind: MicroserviceClientErrorKind::InvalidRequest(
                        "Only BancontactCard bank redirect is supported for modular PM creation"
                            .to_string(),
                    ),
                }),
            },
            PaymentMethodData::Wallet(wallet_data) => match wallet_data {
                hyperswitch_domain_models::payment_method_data::WalletData::ApplePay(apple_pay) => {
                    let wallet_info =
                        api_models::payment_methods::PaymentMethodDataWalletInfoRequest {
                            last4: Some(
                                apple_pay
                                    .payment_method
                                    .display_name
                                    .chars()
                                    .rev()
                                    .take(4)
                                    .collect::<Vec<_>>()
                                    .into_iter()
                                    .rev()
                                    .collect(),
                            ),
                            card_network: Some(apple_pay.payment_method.network.clone()),
                            card_type: Some(apple_pay.payment_method.pm_type.clone()),
                            card_exp_month: None,
                            card_exp_year: None,
                            auth_code: None,
                            provider_details: None,
                            email: None,
                        };

                    match apple_pay.payment_data {
                        common_types::payments::ApplePayPaymentData::Decrypted(decrypted_data) => {
                            Ok(Self::Wallet(WalletPaymentMethodData::ApplePayDecrypted(
                                Box::new(api_models::payment_methods::ApplePayDecryptedInfo {
                                    decrypted_data,
                                    wallet_info,
                                }),
                            )))
                        }
                        common_types::payments::ApplePayPaymentData::Encrypted(_) => Ok(
                            Self::Wallet(WalletPaymentMethodData::ApplePay(Box::new(wallet_info))),
                        ),
                    }
                }
                hyperswitch_domain_models::payment_method_data::WalletData::GooglePay(
                    google_pay,
                ) => {
                    let wallet_info =
                        api_models::payment_methods::PaymentMethodDataWalletInfoRequest {
                            last4: Some(google_pay.info.card_details.clone()),
                            card_network: Some(google_pay.info.card_network.clone()),
                            card_type: Some(google_pay.pm_type.clone()),
                            card_exp_month: None,
                            card_exp_year: None,
                            auth_code: None,
                            provider_details: None,
                            email: None,
                        };

                    match google_pay.tokenization_data {
                        common_types::payments::GpayTokenizationData::Decrypted(decrypted_data) => {
                            Ok(Self::Wallet(WalletPaymentMethodData::GooglePayDecrypted(
                                Box::new(api_models::payment_methods::GooglePayDecryptedInfo {
                                    decrypted_data,
                                    wallet_info,
                                }),
                            )))
                        }
                        common_types::payments::GpayTokenizationData::Encrypted(_) => Ok(
                            Self::Wallet(WalletPaymentMethodData::GooglePay(Box::new(wallet_info))),
                        ),
                    }
                }
                hyperswitch_domain_models::payment_method_data::WalletData::PaypalRedirect(
                    paypal,
                ) => Ok(Self::Wallet(WalletPaymentMethodData::PayPal(Box::new(
                    payments::PaypalRedirection {
                        email: paypal.email,
                        payer_id: paypal.payer_id,
                    },
                )))),
                _ => Err(MicroserviceClientError {
                    operation: "PaymentMethodCreateData::try_from".to_string(),
                    kind: MicroserviceClientErrorKind::InvalidRequest(
                        "Unsupported wallet type for modular PM creation".to_string(),
                    ),
                }),
            },
            _ => Err(MicroserviceClientError {
                operation: "CreatePaymentMethodV1Request to ModularPMCreateRequest".to_string(),
                kind: MicroserviceClientErrorKind::InvalidRequest(
                    "Unsupported payment method type for modular PM creation".to_string(),
                ),
            }),
        }
    }
}

impl From<hyperswitch_domain_models::payment_method_data::ExternalVaultCard>
    for PaymentMethodCreateData
{
    fn from(vault_card: hyperswitch_domain_models::payment_method_data::ExternalVaultCard) -> Self {
        Self::ProxyCard(ProxyCardDetail {
            card_number: vault_card.card_number,
            card_exp_month: vault_card.card_exp_month,
            card_exp_year: vault_card.card_exp_year,
            bin_number: vault_card.bin_number,
            last_four: vault_card.last_four,
            card_issuer: vault_card.card_issuer,
            card_network: vault_card.card_network,
            card_type: None,
            card_issuing_country: vault_card.card_issuing_country,
            nick_name: vault_card.nick_name,
            card_holder_name: vault_card.card_holder_name,
        })
    }
}

impl TryFrom<&CreatePaymentMethodV1Request> for ModularPMCreateRequest {
    type Error = MicroserviceClientError;

    fn try_from(request: &CreatePaymentMethodV1Request) -> Result<Self, Self::Error> {
        let payment_method_data = if let Some(proxy_card) = request.proxy_card_data.clone() {
            PaymentMethodCreateData::from(proxy_card)
        } else {
            let payment_method_data =
                request
                    .payment_method_data
                    .clone()
                    .ok_or_else(|| MicroserviceClientError {
                        operation: "CreatePaymentMethodV1Request to ModularPMCreateRequest"
                            .to_string(),
                        kind: MicroserviceClientErrorKind::InvalidRequest(
                            "payment_method_data is required when proxy_card_data is not provided"
                                .to_string(),
                        ),
                    })?;
            PaymentMethodCreateData::try_from(payment_method_data)?
        };
        Ok(Self {
            payment_method_type: request.payment_method,
            payment_method_subtype: request.payment_method_type,
            metadata: request.metadata.clone(),
            customer_id: request.customer_id.clone(),
            payment_method_data,
            billing: request
                .billing
                .as_ref()
                .map(|billing| billing.clone().into()),
            network_tokenization: request.network_tokenization.clone(),
            storage_type: request.storage_type,
        })
    }
}

impl TryFrom<ModularPaymentMethodResponse> for CreatePaymentMethodResponse {
    type Error = MicroserviceClientError;

    fn try_from(response: ModularPaymentMethodResponse) -> Result<Self, Self::Error> {
        Ok(Self {
            payment_method_id: response.id,
            merchant_id: response.merchant_id,
            customer_id: response.customer_id,
            payment_method: response.payment_method_type,
            payment_method_type: response.payment_method_subtype,
            recurring_enabled: response.recurring_enabled,
            created: response.created,
            last_used_at: response.last_used_at,
            payment_method_data: response.payment_method_data,
            connector_tokens: response.connector_tokens,
            network_token: response.network_token,
            billing: response.billing,
            storage_type: response.storage_type,
            status: response.status,
        })
    }
}

impl CreatePaymentMethod {
    fn build_body(&self, request: ModularPMCreateRequest) -> Option<RequestContent> {
        Some(RequestContent::Json(Box::new(request)))
    }

    fn build_path_params(
        &self,
        request: &CreatePaymentMethodV1Request,
    ) -> Vec<(&'static str, String)> {
        vec![("prefix", request.modular_service_prefix.clone())]
    }
}

hyperswitch_interfaces::impl_microservice_flow!(
    CreatePaymentMethod,
    method = Method::Post,
    path = "/{prefix}/payment-methods",
    v1_request = CreatePaymentMethodV1Request,
    v2_request = ModularPMCreateRequest,
    v2_response = ModularPaymentMethodResponse,
    v1_response = CreatePaymentMethodResponse,
    client = crate::client::PaymentMethodClient<'_>,
    body = CreatePaymentMethod::build_body,
    path_params = CreatePaymentMethod::build_path_params
);
