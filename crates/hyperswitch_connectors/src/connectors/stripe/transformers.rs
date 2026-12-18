use std::{collections::HashMap, fmt::Debug, ops::Deref};

use api_models::{self, enums as api_enums, payments, sender::SenderDetails};
use common_enums::{enums, AttemptStatus, PaymentChargeType, StripeChargeType};
use common_types::{
    payments::{AcceptanceType, PhoneDetails, SplitPaymentsRequest},
    primitive_wrappers,
};
use common_utils::{
    collect_missing_value_keys,
    errors::CustomResult,
    ext_traits::{ByteSliceExt, Encode, OptionExt as _},
    pii::{self, Email},
    request::{Method, RequestContent},
    types::MinorUnit,
};
use error_stack::ResultExt;
use hyperswitch_domain_models::{
    mandates,
    payment_method_data::{
        self, BankRedirectData, Card, CardRedirectData, CardWithOptionalCVC, GiftCardData,
        GooglePayWalletData, PayLaterData, PaymentMethodData, VoucherData, WalletData,
    },
    router_data::{
        AdditionalPaymentMethodConnectorResponse, ConnectorAuthType, ConnectorResponseData,
        ExtendedAuthorizationResponseData, PaymentMethodToken, RouterData,
    },
    router_flow_types::{Execute, RSync},
    router_request_types::{
        AuthenticationData, BrowserInformation, ChargeRefundsOptions, DestinationChargeRefund,
        DirectChargeRefund, PaymentsAuthorizeData, PaymentsCancelData, PaymentsCaptureData,
        PaymentsIncrementalAuthorizationData, ResponseId, SplitRefundsRequest,
    },
    router_response_types::{
        ConnectorCustomerResponseData, MandateReference, PaymentsResponseData,
        PreprocessingResponseId, RedirectForm, RefundsResponseData,
    },
    types::{
        ConnectorCustomerRouterData, PaymentsAuthorizeRouterData, PaymentsCancelRouterData,
        PaymentsUpdateMetadataRouterData, RefundsRouterData, SetupMandateRouterData,
        TokenizationRouterData,
    },
};
use hyperswitch_interfaces::{consts, errors::ConnectorError};
use hyperswitch_masking::{ExposeInterface, Mask, Maskable, PeekInterface, Secret};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::PrimitiveDateTime;
use url::Url;

use crate::{
    constants::headers::STRIPE_COMPATIBLE_CONNECT_ACCOUNT,
    utils::{
        convert_uppercase, deserialize_zero_minor_amount_as_none, missing_field_err, ApplePay,
        PaymentMethodTokenizationRequestData, RouterData as OtherRouterData,
    },
};

#[cfg(feature = "payouts")]
pub mod connect;
#[cfg(feature = "payouts")]
pub use self::connect::*;
use crate::{
    types::{
        RefundsResponseRouterData, ResponseRouterData, SubmitEvidenceRouterData,
        UploadFileRouterData,
    },
    utils::{
        get_unimplemented_payment_method_error_message, is_payment_failure, is_refund_failure,
        PaymentMethodPredicates, PaymentsAuthorizeRequestData, SplitPaymentData,
    },
};
pub mod auth_headers {
    pub const STRIPE_API_VERSION: &str = "stripe-version";
    pub const STRIPE_VERSION: &str = "2022-11-15";
    /// Preview API version that adds the Account Funding Transaction (AFT) fields.
    pub const STRIPE_AFT_VERSION: &str = "2026-06-24.preview";
}

/// Tokenization method sent to Stripe for decrypted wallet tokens
const APPLE_PAY_TOKENIZATION_METHOD: &str = "apple_pay";
const GOOGLE_PAY_TOKENIZATION_METHOD: &str = "android_pay";
const GOOGLE_PAY_DPAN_TOKENIZATION_METHOD: &str = "google_pay_dpan";
const GOOGLE_PAY_ECOMMERCE_TOKENIZATION_METHOD: &str = "google_pay_ecommerce_token";
const STRIPE_ECI_LENGTH: usize = 2;

/// Apple Pay / Google Pay tokens may carry a single-digit ECI ("6"); Stripe expects it
/// zero-padded to `STRIPE_ECI_LENGTH`.
fn get_stripe_wallet_eci(eci: Option<&String>) -> Option<String> {
    eci.filter(|eci| !eci.is_empty()).map(|eci| {
        if eci.len() < STRIPE_ECI_LENGTH {
            format!("{eci:0>width$}", width = STRIPE_ECI_LENGTH)
        } else {
            eci.clone()
        }
    })
}

trait GetRequestIncrementalAuthorization {
    fn get_request_incremental_authorization(&self) -> Option<bool>;
}

impl GetRequestIncrementalAuthorization for PaymentsAuthorizeData {
    fn get_request_incremental_authorization(&self) -> Option<bool> {
        Some(self.request_incremental_authorization)
    }
}

impl GetRequestIncrementalAuthorization for PaymentsCaptureData {
    fn get_request_incremental_authorization(&self) -> Option<bool> {
        None
    }
}

impl GetRequestIncrementalAuthorization for PaymentsCancelData {
    fn get_request_incremental_authorization(&self) -> Option<bool> {
        None
    }
}

pub struct StripeAuthType {
    pub(super) api_key: Secret<String>,
}

impl TryFrom<&ConnectorAuthType> for StripeAuthType {
    type Error = error_stack::Report<ConnectorError>;
    fn try_from(item: &ConnectorAuthType) -> Result<Self, Self::Error> {
        if let ConnectorAuthType::HeaderKey { api_key } = item {
            Ok(Self {
                api_key: api_key.to_owned(),
            })
        } else {
            Err(ConnectorError::FailedToObtainAuthType.into())
        }
    }
}

#[derive(Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum StripeCaptureMethod {
    Manual,
    #[default]
    Automatic,
}

impl From<Option<enums::CaptureMethod>> for StripeCaptureMethod {
    fn from(item: Option<enums::CaptureMethod>) -> Self {
        match item {
            Some(p) => match p {
                enums::CaptureMethod::ManualMultiple => Self::Manual,
                enums::CaptureMethod::Manual => Self::Manual,
                enums::CaptureMethod::Automatic | enums::CaptureMethod::SequentialAutomatic => {
                    Self::Automatic
                }
                enums::CaptureMethod::Scheduled => Self::Manual,
            },
            None => Self::Automatic,
        }
    }
}

#[derive(Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Auth3ds {
    #[default]
    Automatic,
    Any,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StripeCardNetwork {
    CartesBancaires,
    Mastercard,
    Visa,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
#[serde(
    rename_all = "snake_case",
    tag = "mandate_data[customer_acceptance][type]"
)]
pub enum StripeMandateType {
    Online {
        #[serde(rename = "mandate_data[customer_acceptance][online][ip_address]")]
        ip_address: Secret<String, pii::IpAddress>,
        #[serde(rename = "mandate_data[customer_acceptance][online][user_agent]")]
        user_agent: String,
    },
    Offline,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct StripeMandateRequest {
    #[serde(flatten)]
    mandate_type: StripeMandateType,
}

impl StripeMandateType {
    /// Online mandate details, when the customer acceptance carries both the ip address and the
    /// user agent
    fn from_online_customer_acceptance(
        customer_acceptance: &common_types::payments::CustomerAcceptance,
    ) -> Option<Self> {
        customer_acceptance
            .get_ip_address()
            .map(Secret::new)
            .zip(customer_acceptance.get_user_agent())
            .map(|(ip_address, user_agent)| Self::Online {
                ip_address,
                user_agent,
            })
    }
}

impl TryFrom<&common_types::payments::CustomerAcceptance> for StripeMandateRequest {
    type Error = error_stack::Report<ConnectorError>;
    fn try_from(
        customer_acceptance: &common_types::payments::CustomerAcceptance,
    ) -> Result<Self, Self::Error> {
        let mandate_type = match customer_acceptance.acceptance_type {
            AcceptanceType::Online => {
                let user_agent = customer_acceptance.get_user_agent().ok_or(
                    ConnectorError::MissingRequiredField {
                        field_name: "online".into(),
                    },
                )?;
                let ip_address = customer_acceptance.get_ip_address().ok_or(
                    ConnectorError::MissingRequiredField {
                        field_name: "ip_address".into(),
                    },
                )?;
                StripeMandateType::Online {
                    ip_address: Secret::new(ip_address),
                    user_agent,
                }
            }
            AcceptanceType::Offline => StripeMandateType::Offline,
        };
        Ok(Self { mandate_type })
    }
}

impl StripeMandateRequest {
    /// Mandate request only when the customer acceptance has everything Stripe needs; an
    /// incomplete online acceptance is skipped instead of failing
    fn from_complete_customer_acceptance(
        customer_acceptance: &common_types::payments::CustomerAcceptance,
    ) -> Option<Self> {
        let mandate_type = match customer_acceptance.acceptance_type {
            AcceptanceType::Online => {
                StripeMandateType::from_online_customer_acceptance(customer_acceptance)
            }
            AcceptanceType::Offline => Some(StripeMandateType::Offline),
        };
        mandate_type.map(|mandate_type| Self { mandate_type })
    }
}

/// Whether the payment saves Klarna for off-session (recurring) charges. Stripe charges Klarna
/// off-session only against a mandate, which it creates only from the `mandate_data` sent when
/// Klarna is set up
fn is_off_session_mandate_required(
    payment_method_type: Option<StripePaymentMethodType>,
    setup_future_usage: Option<enums::FutureUsage>,
) -> bool {
    payment_method_type == Some(StripePaymentMethodType::Klarna)
        && setup_future_usage == Some(enums::FutureUsage::OffSession)
}

/// Mandate details of an off-session Klarna setup, built from the customer acceptance when it is
/// complete, so Stripe creates the mandate its recurring charges need. Without a complete
/// acceptance no mandate is sent and the payment goes ahead
fn get_off_session_mandate_details(
    payment_method_type: Option<StripePaymentMethodType>,
    setup_future_usage: Option<enums::FutureUsage>,
    customer_acceptance: Option<&common_types::payments::CustomerAcceptance>,
) -> Option<StripeMandateRequest> {
    is_off_session_mandate_required(payment_method_type, setup_future_usage)
        .then_some(customer_acceptance)
        .flatten()
        .and_then(StripeMandateRequest::from_complete_customer_acceptance)
}

#[derive(Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExpandableObjects {
    LatestCharge,
    Customer,
    LatestAttempt,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct StripeBrowserInformation {
    #[serde(rename = "payment_method_data[ip]")]
    pub ip_address: Option<Secret<String, pii::IpAddress>>,
    #[serde(rename = "payment_method_data[user_agent]")]
    pub user_agent: Option<String>,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct StripeLineItemsData {
    #[serde(
        rename = "payment_details[customer_reference]",
        skip_serializing_if = "Option::is_none"
    )]
    pub customer_reference: Option<String>,
    #[serde(
        rename = "payment_details[order_reference]",
        skip_serializing_if = "Option::is_none"
    )]
    pub order_reference: Option<String>,

    #[serde(
        rename = "amount_details[shipping][from_postal_code]",
        skip_serializing_if = "Option::is_none"
    )]
    pub shipping_from_postal_code: Option<Secret<String>>,
    #[serde(
        rename = "amount_details[shipping][to_postal_code]",
        skip_serializing_if = "Option::is_none"
    )]
    pub shipping_to_postal_code: Option<Secret<String>>,
    #[serde(
        rename = "amount_details[shipping][amount]",
        skip_serializing_if = "Option::is_none"
    )]
    pub shipping_amount: Option<MinorUnit>,

    #[serde(
        rename = "amount_details[tax][total_tax_amount]",
        skip_serializing_if = "Option::is_none"
    )]
    pub order_tax_amount: Option<MinorUnit>,
    #[serde(
        rename = "amount_details[discount_amount]",
        skip_serializing_if = "Option::is_none"
    )]
    pub discount_amount: Option<MinorUnit>,

    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub line_items: Option<HashMap<String, String>>,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct PaymentIntentRequest {
    pub amount: MinorUnit, //amount in cents, hence passed as integer
    pub currency: String,
    pub statement_descriptor_suffix: Option<String>,
    pub statement_descriptor: Option<String>,
    #[serde(flatten)]
    pub meta_data: HashMap<String, String>,
    pub return_url: Secret<String>,
    pub confirm: bool,
    pub payment_method: Option<Secret<String>>,
    pub customer: Option<Secret<String>>,
    #[serde(flatten)]
    pub setup_mandate_details: Option<StripeMandateRequest>,
    pub description: Option<String>,
    #[serde(flatten)]
    pub shipping: Option<StripeShippingAddress>,
    #[serde(flatten)]
    pub billing: StripeBillingAddress,
    #[serde(flatten)]
    pub payment_data: Option<StripePaymentMethodData>,
    pub capture_method: StripeCaptureMethod,
    #[serde(flatten)]
    pub payment_method_options: Option<StripePaymentMethodOptions>, // For mandate txns using network_txns_id, needs to be validated
    pub setup_future_usage: Option<enums::FutureUsage>,
    pub off_session: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_on_requires_action: Option<bool>,
    #[serde(rename = "payment_method_types[0]")]
    pub payment_method_types: Option<StripePaymentMethodType>,
    #[serde(rename = "expand[0]")]
    pub expand: Option<ExpandableObjects>,
    #[serde(flatten)]
    pub browser_info: Option<StripeBrowserInformation>,
    #[serde(flatten)]
    pub charges: Option<IntentCharges>,
    #[serde(rename = "payment_method_options[card][moto]")]
    pub moto: Option<bool>,
    /// The Stripe account ID that these funds are intended for
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on_behalf_of: Option<String>,
    /// Line items for L2/L3 data
    #[serde(flatten)]
    pub line_items: Option<StripeLineItemsData>,
    /// Present only on Account Funding Transactions (AFT).
    #[serde(flatten)]
    pub account_funding: Option<StripeAccountFundingData>,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StripeMoneyServicesTransactionType {
    AccountFunding,
}

/// Account Funding Transaction (AFT) fields, accepted only on
/// [`auth_headers::STRIPE_AFT_VERSION`]. The sender is the cardholder being charged and the
/// beneficiary is whoever owns the funds afterwards.
#[serde_with::skip_serializing_none]
#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct StripeAccountFundingData {
    #[serde(rename = "payment_details[money_services][transaction_type]")]
    pub transaction_type: StripeMoneyServicesTransactionType,
    #[serde(
        rename = "payment_details[money_services][account_funding][sender_details][given_name]"
    )]
    pub sender_given_name: Secret<String>,
    #[serde(rename = "payment_details[money_services][account_funding][sender_details][surname]")]
    pub sender_surname: Secret<String>,
    #[serde(rename = "payment_details[money_services][account_funding][sender_details][email]")]
    pub sender_email: Option<Email>,
    #[serde(rename = "payment_details[money_services][account_funding][sender_details][phone]")]
    pub sender_phone: Option<Secret<String>>,
    #[serde(
        rename = "payment_details[money_services][account_funding][sender_details][address][line1]"
    )]
    pub sender_address_line1: Option<Secret<String>>,
    #[serde(
        rename = "payment_details[money_services][account_funding][sender_details][address][line2]"
    )]
    pub sender_address_line2: Option<Secret<String>>,
    #[serde(
        rename = "payment_details[money_services][account_funding][sender_details][address][city]"
    )]
    pub sender_address_city: Option<Secret<String>>,
    #[serde(
        rename = "payment_details[money_services][account_funding][sender_details][address][state]"
    )]
    pub sender_address_state: Option<Secret<String>>,
    #[serde(
        rename = "payment_details[money_services][account_funding][sender_details][address][postal_code]"
    )]
    pub sender_address_postal_code: Option<Secret<String>>,
    #[serde(
        rename = "payment_details[money_services][account_funding][sender_details][address][country]"
    )]
    pub sender_address_country: Option<enums::CountryAlpha2>,
    #[serde(
        rename = "payment_details[money_services][account_funding][sender_details][date_of_birth][day]"
    )]
    pub sender_date_of_birth_day: Option<Secret<u8>>,
    #[serde(
        rename = "payment_details[money_services][account_funding][sender_details][date_of_birth][month]"
    )]
    pub sender_date_of_birth_month: Option<Secret<u8>>,
    #[serde(
        rename = "payment_details[money_services][account_funding][sender_details][date_of_birth][year]"
    )]
    pub sender_date_of_birth_year: Option<Secret<i32>>,
    #[serde(rename = "payment_details[money_services][beneficiary_details][given_name]")]
    pub beneficiary_given_name: Secret<String>,
    #[serde(rename = "payment_details[money_services][beneficiary_details][surname]")]
    pub beneficiary_surname: Secret<String>,
    #[serde(rename = "payment_details[money_services][beneficiary_details][email]")]
    pub beneficiary_email: Option<Email>,
    #[serde(rename = "payment_details[money_services][beneficiary_details][phone]")]
    pub beneficiary_phone: Option<Secret<String>>,
    #[serde(rename = "payment_details[money_services][beneficiary_details][address][line1]")]
    pub beneficiary_address_line1: Option<Secret<String>>,
    #[serde(rename = "payment_details[money_services][beneficiary_details][address][line2]")]
    pub beneficiary_address_line2: Option<Secret<String>>,
    #[serde(rename = "payment_details[money_services][beneficiary_details][address][city]")]
    pub beneficiary_address_city: Option<Secret<String>>,
    #[serde(rename = "payment_details[money_services][beneficiary_details][address][state]")]
    pub beneficiary_address_state: Option<Secret<String>>,
    #[serde(rename = "payment_details[money_services][beneficiary_details][address][postal_code]")]
    pub beneficiary_address_postal_code: Option<Secret<String>>,
    #[serde(rename = "payment_details[money_services][beneficiary_details][address][country]")]
    pub beneficiary_address_country: Option<enums::CountryAlpha2>,
    #[serde(rename = "payment_details[money_services][beneficiary_details][date_of_birth][day]")]
    pub beneficiary_date_of_birth_day: Option<Secret<u8>>,
    #[serde(rename = "payment_details[money_services][beneficiary_details][date_of_birth][month]")]
    pub beneficiary_date_of_birth_month: Option<Secret<u8>>,
    #[serde(rename = "payment_details[money_services][beneficiary_details][date_of_birth][year]")]
    pub beneficiary_date_of_birth_year: Option<Secret<i32>>,
    #[serde(rename = "payment_details[money_services][beneficiary_details][account_reference]")]
    pub beneficiary_account_reference: Option<Secret<String>>,
    /// Sits under the card options, not next to the other AFT fields.
    #[serde(
        rename = "payment_method_options[card][payment_details][money_services][account_funding][digital_asset_category]"
    )]
    pub digital_asset_category: Option<payments::StripeDigitalAssetCategory>,
}

#[derive(Debug, Eq, PartialEq, Serialize, Clone)]
pub struct IntentCharges {
    pub application_fee_amount: Option<MinorUnit>,
    #[serde(
        rename = "transfer_data[destination]",
        skip_serializing_if = "Option::is_none"
    )]
    pub destination_account_id: Option<String>,
}

// Field rename is required only in case of serialization as it is passed in the request to the connector.
// Deserialization is happening only in case of webhooks, where fields name should be used as defined in the struct.
// Whenever adding new fields, Please ensure it doesn't break the webhook flow
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct StripeMetadata {
    // merchant_reference_id
    #[serde(rename(serialize = "metadata[order_id]"))]
    pub order_id: Option<String>,
    // to check whether the order_id is refund_id or payment_id
    // before deployment, order id is set to payment_id in refunds but now it is set as refund_id
    // it is set as string instead of bool because stripe pass it as string even if we set it as bool
    #[serde(rename(serialize = "metadata[is_refund_id_as_reference]"))]
    pub is_refund_id_as_reference: Option<String>,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct SetupIntentRequest {
    pub confirm: bool,
    pub usage: Option<enums::FutureUsage>,
    pub customer: Option<Secret<String>>,
    pub off_session: Option<bool>,
    pub return_url: Option<Secret<String>>,
    /// Payment method created by the tokenization call
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payment_method: Option<Secret<String>>,
    #[serde(flatten)]
    pub payment_data: Option<StripePaymentMethodData>,
    pub payment_method_options: Option<StripePaymentMethodOptions>, // For mandate txns using network_txns_id, needs to be validated
    #[serde(flatten)]
    pub meta_data: Option<HashMap<String, String>>,
    #[serde(rename = "payment_method_types[0]")]
    pub payment_method_types: Option<StripePaymentMethodType>,
    #[serde(rename = "expand[0]")]
    pub expand: Option<ExpandableObjects>,
    #[serde(flatten)]
    pub browser_info: Option<StripeBrowserInformation>,
    #[serde(rename = "payment_method_options[card][moto]")]
    pub moto: Option<bool>,
    /// The Stripe account ID that these funds are intended for
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on_behalf_of: Option<String>,
    /// Not sent for a tokenized payment method, which already holds its billing details
    #[serde(flatten)]
    pub billing: Option<StripeBillingAddress>,
    /// Customer acceptance, so Stripe creates the mandate along with the SetupIntent
    #[serde(flatten)]
    pub setup_mandate_details: Option<StripeMandateRequest>,
    /// Currency of the future Klarna payments; Stripe requires it when it cannot be inferred
    /// from the billing country
    #[serde(rename = "payment_method_options[klarna][currency]")]
    pub klarna_currency: Option<enums::Currency>,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
#[serde(untagged)]
pub enum StripePaymentMethodAuthType {
    External3ds(StripeExternalThreeDsData),
    Request3ds {
        #[serde(rename = "payment_method_options[card][request_three_d_secure]")]
        payment_method_auth_type: Auth3ds,
    },
}

impl From<enums::AuthenticationType> for StripePaymentMethodAuthType {
    fn from(auth_type: enums::AuthenticationType) -> Self {
        Self::Request3ds {
            payment_method_auth_type: match auth_type {
                enums::AuthenticationType::ThreeDs => Auth3ds::Any,
                enums::AuthenticationType::NoThreeDs => Auth3ds::Automatic,
            },
        }
    }
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct StripeCardData {
    #[serde(rename = "payment_method_data[type]")]
    pub payment_method_data_type: StripePaymentMethodType,
    #[serde(rename = "payment_method_data[card][number]")]
    pub payment_method_data_card_number: cards::CardNumber,
    #[serde(rename = "payment_method_data[card][exp_month]")]
    pub payment_method_data_card_exp_month: Secret<String>,
    #[serde(rename = "payment_method_data[card][exp_year]")]
    pub payment_method_data_card_exp_year: Secret<String>,
    #[serde(rename = "payment_method_data[card][cvc]")]
    pub payment_method_data_card_cvc: Option<Secret<String>>,
    #[serde(flatten)]
    pub payment_method_auth_type: Option<StripePaymentMethodAuthType>,
    #[serde(rename = "payment_method_options[card][network]")]
    pub payment_method_data_card_preferred_network: Option<StripeCardNetwork>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "payment_method_options[card][request_incremental_authorization]")]
    pub request_incremental_authorization: Option<StripeRequestIncrementalAuthorization>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "payment_method_options[card][request_extended_authorization]")]
    request_extended_authorization: Option<StripeRequestExtendedAuthorization>,
    #[serde(rename = "payment_method_options[card][request_overcapture]")]
    pub request_overcapture: Option<StripeRequestOvercaptureBool>,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StripeRequestIncrementalAuthorization {
    IfAvailable,
    Never,
}

#[derive(Debug, Eq, PartialEq, Serialize, Deserialize, Clone)]
#[serde(rename_all = "snake_case")]
pub enum StripeRequestExtendedAuthorization {
    IfAvailable,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StripeRequestOvercaptureBool {
    IfAvailable,
}
/// Reference: https://docs.stripe.com/payments/3d-secure/authentication-flow#external-three-ds
#[derive(Debug, Default, Eq, PartialEq, Serialize)]
pub struct StripeExternalThreeDsData {
    /// The 3DS version used for authentication (e.g., "1.0.2", "2.1.0", "2.2.0")
    #[serde(
        skip_serializing_if = "Option::is_none",
        rename = "payment_method_options[card][three_d_secure][version]"
    )]
    pub three_ds_version: Option<String>,

    #[serde(
        skip_serializing_if = "Option::is_none",
        rename = "payment_method_options[card][three_d_secure][electronic_commerce_indicator]"
    )]
    pub electronic_commerce_indicator: Option<String>,

    #[serde(rename = "payment_method_options[card][three_d_secure][cryptogram]")]
    pub cryptogram: Secret<String>,
    /// The transaction ID (XID for 3DS1 or dsTransID for 3DS2)
    #[serde(
        skip_serializing_if = "Option::is_none",
        rename = "payment_method_options[card][three_d_secure][transaction_id]"
    )]
    pub transaction_id: Option<String>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        rename = "payment_method_options[card][three_d_secure][ares_trans_status]"
    )]
    pub ares_trans_status: Option<common_enums::TransactionStatus>,

    #[serde(
        skip_serializing_if = "Option::is_none",
        rename = "payment_method_options[card][three_d_secure][exemption_indicator]"
    )]
    pub exemption_indicator: Option<StripeThreeDsExemptionIndicator>,
    /// Set error_on_requires_action to true when you confirm the PaymentIntent to prevent Stripe from performing a 3DS request during a soft decline.
    pub error_on_requires_action: bool,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StripeThreeDsExemptionIndicator {
    LowRisk,
}
#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct StripePayLaterData {
    #[serde(rename = "payment_method_data[type]")]
    pub payment_method_data_type: StripePaymentMethodType,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct TokenRequest {
    #[serde(flatten)]
    pub token_data: StripePaymentMethodData,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ip: Option<Secret<String, pii::IpAddress>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_agent: Option<String>,
}

#[derive(Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct StripeTokenResponse {
    pub id: Secret<String>,
    pub object: Option<String>,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct CustomerRequest {
    pub description: Option<String>,
    pub email: Option<Email>,
    pub phone: Option<Secret<String>>,
    pub name: Option<Secret<String>>,
    pub source: Option<Secret<String>>,
}

#[derive(Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct StripeCustomerResponse {
    pub id: String,
    pub description: Option<String>,
    pub email: Option<Email>,
    pub phone: Option<Secret<String>>,
    pub name: Option<Secret<String>>,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct ChargesRequest {
    pub amount: MinorUnit,
    pub currency: String,
    pub customer: Secret<String>,
    pub source: Secret<String>,
    #[serde(flatten)]
    pub meta_data: Option<HashMap<String, String>>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
pub struct ChargesResponse {
    pub id: String,
    pub amount: MinorUnit,
    pub amount_captured: MinorUnit,
    pub currency: Option<String>,
    pub status: StripePaymentStatus,
    pub source: StripeSourceResponse,
    pub failure_code: Option<String>,
    pub failure_message: Option<String>,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
#[serde(untagged)]
pub enum StripeBankName {
    Eps {
        #[serde(rename = "payment_method_data[eps][bank]")]
        bank_name: Option<StripeBankNames>,
    },
    Ideal {
        #[serde(rename = "payment_method_data[ideal][bank]")]
        ideal_bank_name: Option<StripeBankNames>,
    },
    Przelewy24 {
        #[serde(rename = "payment_method_data[p24][bank]")]
        bank_name: Option<StripeBankNames>,
    },
}

#[derive(Debug, Eq, PartialEq, Serialize)]
#[serde(untagged)]
pub enum StripeBankRedirectData {
    StripeGiropay(Box<StripeGiropay>),
    StripeIdeal(Box<StripeIdeal>),
    StripeBancontactCard(Box<StripeBancontactCard>),
    StripePrezelewy24(Box<StripePrezelewy24>),
    StripeEps(Box<StripeEps>),
    StripeBlik(Box<StripeBlik>),
    StripeOnlineBankingFpx(Box<StripeOnlineBankingFpx>),
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct StripeGiropay {
    #[serde(rename = "payment_method_data[type]")]
    pub payment_method_data_type: StripePaymentMethodType,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct StripeIdeal {
    #[serde(rename = "payment_method_data[type]")]
    pub payment_method_data_type: StripePaymentMethodType,
    #[serde(rename = "payment_method_data[ideal][bank]")]
    ideal_bank_name: Option<StripeBankNames>,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct StripeBancontactCard {
    #[serde(rename = "payment_method_data[type]")]
    pub payment_method_data_type: StripePaymentMethodType,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct StripePrezelewy24 {
    #[serde(rename = "payment_method_data[type]")]
    pub payment_method_data_type: StripePaymentMethodType,
    #[serde(rename = "payment_method_data[p24][bank]")]
    bank_name: Option<StripeBankNames>,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct StripeEps {
    #[serde(rename = "payment_method_data[type]")]
    pub payment_method_data_type: StripePaymentMethodType,
    #[serde(rename = "payment_method_data[eps][bank]")]
    bank_name: Option<StripeBankNames>,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct StripeBlik {
    #[serde(rename = "payment_method_data[type]")]
    pub payment_method_data_type: StripePaymentMethodType,
    #[serde(rename = "payment_method_options[blik][code]")]
    pub code: Secret<String>,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct StripeOnlineBankingFpx {
    #[serde(rename = "payment_method_data[type]")]
    pub payment_method_data_type: StripePaymentMethodType,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct AchTransferData {
    #[serde(rename = "payment_method_data[type]")]
    pub payment_method_data_type: StripePaymentMethodType,
    #[serde(rename = "payment_method_options[customer_balance][bank_transfer][type]")]
    pub bank_transfer_type: StripeCreditTransferTypes,
    #[serde(rename = "payment_method_types[0]")]
    pub payment_method_type: StripePaymentMethodType,
    #[serde(rename = "payment_method_options[customer_balance][funding_type]")]
    pub balance_funding_type: BankTransferType,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct MultibancoTransferData {
    #[serde(rename = "payment_method_data[type]")]
    pub payment_method_data_type: StripeCreditTransferTypes,
    #[serde(rename = "payment_method_types[0]")]
    pub payment_method_type: StripeCreditTransferTypes,
    #[serde(rename = "payment_method_data[billing_details][email]")]
    pub email: Email,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct BacsBankTransferData {
    #[serde(rename = "payment_method_data[type]")]
    pub payment_method_data_type: StripePaymentMethodType,
    #[serde(rename = "payment_method_options[customer_balance][bank_transfer][type]")]
    pub bank_transfer_type: BankTransferType,
    #[serde(rename = "payment_method_options[customer_balance][funding_type]")]
    pub balance_funding_type: BankTransferType,
    #[serde(rename = "payment_method_types[0]")]
    pub payment_method_type: StripePaymentMethodType,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct SepaBankTransferData {
    #[serde(rename = "payment_method_data[type]")]
    pub payment_method_data_type: StripePaymentMethodType,
    #[serde(rename = "payment_method_options[customer_balance][bank_transfer][type]")]
    pub bank_transfer_type: BankTransferType,
    #[serde(rename = "payment_method_options[customer_balance][funding_type]")]
    pub balance_funding_type: BankTransferType,
    #[serde(rename = "payment_method_types[0]")]
    pub payment_method_type: StripePaymentMethodType,
    #[serde(
        rename = "payment_method_options[customer_balance][bank_transfer][eu_bank_transfer][country]"
    )]
    pub country: enums::CountryAlpha2,
}

// Remove untagged when Deserialize is added
#[derive(Debug, Eq, PartialEq, Serialize)]
#[serde(untagged)]
pub enum StripePaymentMethodData {
    CardToken(StripeCardToken),
    NtidCardToken(StripeNtidCardToken),
    KlarnaToken(StripeKlarnaToken),
    Card(StripeCardData),
    PayLater(StripePayLaterData),
    Wallet(StripeWallet),
    BankRedirect(StripeBankRedirectData),
    BankDebit(StripeBankDebitData),
    BankTransfer(StripeBankTransferData),
}

impl StripePaymentMethodData {
    fn get_stripe_ntid_card_token_data(
        payment_method_data: &payment_method_data::CardDetailsForNetworkTransactionId,
        billing_address: StripeBillingAddressCardToken,
    ) -> Result<Self, error_stack::Report<ConnectorError>> {
        Ok(Self::NtidCardToken(StripeNtidCardToken {
            payment_method_type: Some(StripePaymentMethodType::Card),
            token_card_number: payment_method_data.card_number.clone(),
            token_card_exp_month: payment_method_data.card_exp_month.clone(),
            token_card_exp_year: payment_method_data.card_exp_year.clone(),
            billing: billing_address,
        }))
    }
}

#[derive(Debug, Clone, Default, Eq, PartialEq, Serialize)]
pub struct StripeBillingAddressCardToken {
    #[serde(rename = "billing_details[name]")]
    pub name: Option<Secret<String>>,
    #[serde(rename = "billing_details[email]")]
    pub email: Option<Email>,
    #[serde(rename = "billing_details[phone]")]
    pub phone: Option<Secret<String>>,
    #[serde(rename = "billing_details[address][line1]")]
    pub address_line1: Option<Secret<String>>,
    #[serde(rename = "billing_details[address][line2]")]
    pub address_line2: Option<Secret<String>>,
    #[serde(rename = "billing_details[address][state]")]
    pub state: Option<Secret<String>>,
    #[serde(rename = "billing_details[address][city]")]
    pub city: Option<String>,
    #[serde(rename = "billing_details[address][postal_code]")]
    pub zip_code: Option<Secret<String>>,
    #[serde(rename = "billing_details[address][country]")]
    pub country: Option<api_enums::CountryAlpha2>,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct StripeNtidCardToken {
    #[serde(rename = "type")]
    pub payment_method_type: Option<StripePaymentMethodType>,
    #[serde(rename = "card[number]")]
    pub token_card_number: cards::CardNumber,
    #[serde(rename = "card[exp_month]")]
    pub token_card_exp_month: Secret<String>,
    #[serde(rename = "card[exp_year]")]
    pub token_card_exp_year: Secret<String>,
    #[serde(flatten)]
    pub billing: StripeBillingAddressCardToken,
}

/// Creates a Klarna payment method (`POST /v1/payment_methods`) for Stripe Connect split payments
#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct StripeKlarnaToken {
    #[serde(rename = "type")]
    pub payment_method_type: StripePaymentMethodType,
    #[serde(flatten)]
    pub billing: StripeBillingAddressCardToken,
}

// Struct to call the Stripe tokens API to create a PSP token for the card details provided
#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct StripeCardToken {
    #[serde(rename = "type")]
    pub payment_method_type: Option<StripePaymentMethodType>,
    #[serde(rename = "card[number]")]
    pub token_card_number: cards::CardNumber,
    #[serde(rename = "card[exp_month]")]
    pub token_card_exp_month: Secret<String>,
    #[serde(rename = "card[exp_year]")]
    pub token_card_exp_year: Secret<String>,
    #[serde(rename = "card[cvc]", skip_serializing_if = "Option::is_none")]
    pub token_card_cvc: Option<Secret<String>>,
    #[serde(flatten)]
    pub billing: StripeBillingAddressCardToken,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "payment_method_data[type]")]
pub enum BankDebitData {
    #[serde(rename = "us_bank_account")]
    Ach {
        #[serde(rename = "payment_method_data[us_bank_account][account_holder_type]")]
        account_holder_type: String,
        #[serde(rename = "payment_method_data[us_bank_account][account_number]")]
        account_number: Secret<String>,
        #[serde(rename = "payment_method_data[us_bank_account][routing_number]")]
        routing_number: Secret<String>,
    },
    #[serde(rename = "sepa_debit")]
    Sepa {
        #[serde(rename = "payment_method_data[sepa_debit][iban]")]
        iban: Secret<String>,
    },
    #[serde(rename = "au_becs_debit")]
    Becs {
        #[serde(rename = "payment_method_data[au_becs_debit][account_number]")]
        account_number: Secret<String>,
        #[serde(rename = "payment_method_data[au_becs_debit][bsb_number]")]
        bsb_number: Secret<String>,
    },
    #[serde(rename = "bacs_debit")]
    Bacs {
        #[serde(rename = "payment_method_data[bacs_debit][account_number]")]
        account_number: Secret<String>,
        #[serde(rename = "payment_method_data[bacs_debit][sort_code]")]
        sort_code: Secret<String>,
    },
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct StripeBankDebitData {
    #[serde(flatten)]
    pub bank_specific_data: Option<BankDebitData>,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct BankTransferData {
    pub email: Email,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
#[serde(untagged)]
pub enum StripeBankTransferData {
    AchBankTransfer(Box<AchTransferData>),
    SepaBankTransfer(Box<SepaBankTransferData>),
    BacsBankTransfers(Box<BacsBankTransferData>),
    MultibancoBankTransfers(Box<MultibancoTransferData>),
}

#[derive(Debug, Eq, PartialEq, Serialize)]
#[serde(untagged)]
pub enum StripeWallet {
    ApplepayToken(StripeApplePay),
    GooglepayToken(GooglePayToken),
    ApplepayPayment(ApplepayPayment),
    AmazonpayPayment(AmazonpayPayment),
    WechatpayPayment(WechatpayPayment),
    AlipayPayment(AlipayPayment),
    Cashapp(CashappPayment),
    RevolutPay(RevolutpayPayment),
    ApplePayPredecryptToken(Box<StripeApplePayPredecrypt>),
    GooglePayPredecryptToken(Box<StripeGooglePayPredecrypt>),
    WalletNetworkTokenPayment(Box<StripeWalletNetworkTokenPayment>),
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct StripeApplePayPredecrypt {
    #[serde(rename = "card[number]")]
    number: cards::CardNumber,
    #[serde(rename = "card[exp_year]")]
    exp_year: Secret<String>,
    #[serde(rename = "card[exp_month]")]
    exp_month: Secret<String>,
    #[serde(rename = "card[cryptogram]")]
    cryptogram: Secret<String>,
    #[serde(rename = "card[eci]")]
    eci: Option<String>,
    #[serde(rename = "card[tokenization_method]")]
    tokenization_method: String,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct StripeGooglePayPredecrypt {
    #[serde(rename = "card[number]")]
    number: cards::CardNumber,
    #[serde(rename = "card[exp_year]")]
    exp_year: Secret<String>,
    #[serde(rename = "card[exp_month]")]
    exp_month: Secret<String>,
    #[serde(rename = "card[cryptogram]")]
    cryptogram: Secret<String>,
    #[serde(rename = "card[eci]")]
    eci: Option<String>,
    #[serde(rename = "card[tokenization_method]")]
    tokenization_method: String,
}

/// Pre-decrypted wallet (Apple Pay / Google Pay) token sent as a network token directly in the
/// payment intent, used when the payment is not made via a single-use token
#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct StripeWalletNetworkTokenPayment {
    #[serde(rename = "payment_method_data[type]")]
    payment_method_data_type: StripePaymentMethodType,
    #[serde(rename = "payment_method_data[card][exp_month]")]
    exp_month: Secret<String>,
    #[serde(rename = "payment_method_data[card][exp_year]")]
    exp_year: Secret<String>,
    #[serde(rename = "payment_method_data[card][last4]")]
    last4: String,
    #[serde(rename = "payment_method_data[card][network_token][number]")]
    network_token_number: cards::CardNumber,
    #[serde(rename = "payment_method_data[card][network_token][exp_month]")]
    network_token_exp_month: Secret<String>,
    #[serde(rename = "payment_method_data[card][network_token][exp_year]")]
    network_token_exp_year: Secret<String>,
    #[serde(rename = "payment_method_data[card][network_token][tokenization_method]")]
    tokenization_method: String,
    #[serde(rename = "payment_method_options[card][network_token][cryptogram]")]
    cryptogram: Secret<String>,
    #[serde(rename = "payment_method_options[card][network_token][electronic_commerce_indicator]")]
    eci: Option<String>,
}

impl From<&common_types::payments::ApplePayPredecryptData> for StripeWalletNetworkTokenPayment {
    fn from(decrypt_data: &common_types::payments::ApplePayPredecryptData) -> Self {
        let expiry_year_4_digit = decrypt_data.get_four_digit_expiry_year();
        Self {
            payment_method_data_type: StripePaymentMethodType::Card,
            exp_month: decrypt_data.application_expiration_month.clone(),
            exp_year: expiry_year_4_digit.clone(),
            last4: decrypt_data.application_primary_account_number.get_last4(),
            network_token_number: decrypt_data.application_primary_account_number.clone(),
            network_token_exp_month: decrypt_data.application_expiration_month.clone(),
            network_token_exp_year: expiry_year_4_digit,
            tokenization_method: APPLE_PAY_TOKENIZATION_METHOD.to_string(),
            cryptogram: decrypt_data.payment_data.online_payment_cryptogram.clone(),
            eci: get_stripe_wallet_eci(decrypt_data.payment_data.eci_indicator.as_ref()),
        }
    }
}

impl StripeWalletNetworkTokenPayment {
    /// Returns `None` when the decrypted Google Pay token has no cryptogram (PAN_ONLY), such
    /// tokens are sent as a regular card
    fn try_from_google_pay_predecrypt_data(
        decrypt_data: &common_types::payments::GPayPredecryptData,
        tokenization_method: &str,
    ) -> Result<Option<Self>, error_stack::Report<ConnectorError>> {
        decrypt_data
            .cryptogram
            .clone()
            .map(|cryptogram| {
                decrypt_data
                    .get_four_digit_expiry_year()
                    .change_context(ConnectorError::InvalidDataFormat {
                        field_name: "expiry_year_4_digit".into(),
                    })
                    .attach_printable(
                        "Failed to get four digit expiry year from decrypted Google Pay token",
                    )
                    .map(|expiry_year_4_digit| Self {
                        payment_method_data_type: StripePaymentMethodType::Card,
                        exp_month: decrypt_data.card_exp_month.clone(),
                        exp_year: expiry_year_4_digit.clone(),
                        last4: decrypt_data.application_primary_account_number.get_last4(),
                        network_token_number: decrypt_data
                            .application_primary_account_number
                            .clone(),
                        network_token_exp_month: decrypt_data.card_exp_month.clone(),
                        network_token_exp_year: expiry_year_4_digit,
                        tokenization_method: tokenization_method.to_string(),
                        cryptogram,
                        eci: get_stripe_wallet_eci(decrypt_data.eci_indicator.as_ref()),
                    })
            })
            .transpose()
    }
}

/// Returns the pre-decrypted wallet (Apple Pay / Google Pay) token as a network token payment method data, used when
/// the payment is not made via a single-use token. Returns `None` if the payment method token is not a pre-decrypted
/// wallet token, or if it is a Google Pay token without cryptogram (sent as a regular card).
///
/// Only an AFT tells Stripe that Google Pay did not authenticate the cardholder; every other
/// payment keeps sending a device token.
fn get_wallet_network_token_payment_data(
    payment_method_data: &PaymentMethodData,
    payment_method_token: Option<&PaymentMethodToken>,
    is_account_funded_transaction: bool,
) -> Result<Option<StripePaymentMethodData>, error_stack::Report<ConnectorError>> {
    let network_token_payment = match (payment_method_data, payment_method_token) {
        (
            PaymentMethodData::Wallet(WalletData::ApplePay(_)),
            Some(PaymentMethodToken::ApplePayDecrypt(decrypt_data)),
        ) => Some(StripeWalletNetworkTokenPayment::from(decrypt_data.as_ref())),
        (
            PaymentMethodData::Wallet(WalletData::GooglePay(google_pay_data)),
            Some(PaymentMethodToken::GooglePayDecrypt(decrypt_data)),
        ) => {
            let is_unauthenticated = google_pay_data
                .info
                .assurance_details
                .as_ref()
                .is_some_and(|details| !details.card_holder_authenticated);
            StripeWalletNetworkTokenPayment::try_from_google_pay_predecrypt_data(
                decrypt_data,
                if is_account_funded_transaction && is_unauthenticated {
                    GOOGLE_PAY_ECOMMERCE_TOKENIZATION_METHOD
                } else {
                    GOOGLE_PAY_DPAN_TOKENIZATION_METHOD
                },
            )?
        }
        _ => None,
    };
    Ok(network_token_payment.map(|network_token_payment| {
        StripePaymentMethodData::Wallet(StripeWallet::WalletNetworkTokenPayment(Box::new(
            network_token_payment,
        )))
    }))
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct StripeApplePay {
    pub pk_token: Secret<String>,
    pub pk_token_instrument_name: String,
    pub pk_token_payment_network: String,
    pub pk_token_transaction_id: Secret<String>,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct GooglePayToken {
    #[serde(rename = "payment_method_data[type]")]
    pub payment_type: StripePaymentMethodType,
    #[serde(rename = "payment_method_data[card][token]")]
    pub token: Secret<String>,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct ApplepayPayment {
    #[serde(rename = "payment_method_data[card][token]")]
    pub token: Secret<String>,
    #[serde(rename = "payment_method_data[type]")]
    pub payment_method_types: StripePaymentMethodType,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct AmazonpayPayment {
    #[serde(rename = "payment_method_data[type]")]
    pub payment_method_types: StripePaymentMethodType,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct RevolutpayPayment {
    #[serde(rename = "payment_method_data[type]")]
    pub payment_method_types: StripePaymentMethodType,
}
#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct AlipayPayment {
    #[serde(rename = "payment_method_data[type]")]
    pub payment_method_data_type: StripePaymentMethodType,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct CashappPayment {
    #[serde(rename = "payment_method_data[type]")]
    pub payment_method_data_type: StripePaymentMethodType,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct WechatpayPayment {
    #[serde(rename = "payment_method_data[type]")]
    pub payment_method_data_type: StripePaymentMethodType,
    #[serde(rename = "payment_method_options[wechat_pay][client]")]
    pub client: WechatClient,
}

#[derive(Debug, Eq, PartialEq, Serialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum WechatClient {
    Web,
}

// All supported payment_method_types in stripe
// This enum goes in payment_method_types[] field in stripe request body
// https://stripe.com/docs/api/payment_intents/create#create_payment_intent-payment_method_types
#[derive(Eq, PartialEq, Serialize, Clone, Debug, Copy)]
#[serde(rename_all = "snake_case")]
pub enum StripePaymentMethodType {
    Affirm,
    AfterpayClearpay,
    Alipay,
    #[serde(rename = "amazon_pay")]
    AmazonPay,
    #[serde(rename = "au_becs_debit")]
    Becs,
    #[serde(rename = "bacs_debit")]
    Bacs,
    Bancontact,
    Blik,
    Card,
    CustomerBalance,
    Eps,
    Giropay,
    Ideal,
    Klarna,
    #[serde(rename = "p24")]
    Przelewy24,
    #[serde(rename = "sepa_debit")]
    Sepa,
    Sofort,
    #[serde(rename = "us_bank_account")]
    Ach,
    #[serde(rename = "wechat_pay")]
    Wechatpay,
    #[serde(rename = "cashapp")]
    Cashapp,
    RevolutPay,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[allow(dead_code)]
pub enum StripeCreditTransferTypes {
    #[serde(rename = "us_bank_transfer")]
    AchCreditTransfer,
    Multibanco,
    Blik,
}

impl TryFrom<enums::PaymentMethodType> for StripePaymentMethodType {
    type Error = error_stack::Report<ConnectorError>;
    fn try_from(value: enums::PaymentMethodType) -> Result<Self, Self::Error> {
        match value {
            enums::PaymentMethodType::Credit => Ok(Self::Card),
            enums::PaymentMethodType::Debit => Ok(Self::Card),
            #[cfg(feature = "v2")]
            enums::PaymentMethodType::Card => Ok(Self::Card),
            enums::PaymentMethodType::Klarna => Ok(Self::Klarna),
            enums::PaymentMethodType::Affirm => Ok(Self::Affirm),
            enums::PaymentMethodType::AfterpayClearpay => Ok(Self::AfterpayClearpay),
            enums::PaymentMethodType::Eps => Ok(Self::Eps),
            enums::PaymentMethodType::Giropay => Ok(Self::Giropay),
            enums::PaymentMethodType::Ideal => Ok(Self::Ideal),
            enums::PaymentMethodType::Sofort => Ok(Self::Sofort),
            enums::PaymentMethodType::AmazonPay => Ok(Self::AmazonPay),
            enums::PaymentMethodType::ApplePay => Ok(Self::Card),
            enums::PaymentMethodType::Ach => Ok(Self::Ach),
            enums::PaymentMethodType::Sepa => Ok(Self::Sepa),
            enums::PaymentMethodType::Becs => Ok(Self::Becs),
            enums::PaymentMethodType::Bacs => Ok(Self::Bacs),
            enums::PaymentMethodType::BancontactCard => Ok(Self::Bancontact),
            enums::PaymentMethodType::WeChatPay => Ok(Self::Wechatpay),
            enums::PaymentMethodType::Blik => Ok(Self::Blik),
            enums::PaymentMethodType::AliPay => Ok(Self::Alipay),
            enums::PaymentMethodType::Przelewy24 => Ok(Self::Przelewy24),
            enums::PaymentMethodType::RevolutPay => Ok(Self::RevolutPay),
            // Stripe expects PMT as Card for Recurring Mandates Payments
            enums::PaymentMethodType::GooglePay => Ok(Self::Card),
            enums::PaymentMethodType::Boleto
            | enums::PaymentMethodType::Paysera
            | enums::PaymentMethodType::Skrill
            | enums::PaymentMethodType::Neteller
            | enums::PaymentMethodType::CardRedirect
            | enums::PaymentMethodType::CryptoCurrency
            | enums::PaymentMethodType::Multibanco
            | enums::PaymentMethodType::OnlineBankingFpx
            | enums::PaymentMethodType::Paypal
            | enums::PaymentMethodType::BhnCardNetwork
            | enums::PaymentMethodType::Pix
            | enums::PaymentMethodType::PixKey
            | enums::PaymentMethodType::PixEmv
            | enums::PaymentMethodType::PixQr
            | enums::PaymentMethodType::PixAutomaticoPush
            | enums::PaymentMethodType::PixAutomaticoQr
            | enums::PaymentMethodType::Payshap
            | enums::PaymentMethodType::PayshapProxy
            | enums::PaymentMethodType::UpiCollect
            | enums::PaymentMethodType::UpiIntent
            | enums::PaymentMethodType::Cashapp
            | enums::PaymentMethodType::Bluecode
            | enums::PaymentMethodType::SepaGuarenteedDebit
            | enums::PaymentMethodType::Oxxo
            | enums::PaymentMethodType::Payjustnow => Err(ConnectorError::NotImplemented(
                get_unimplemented_payment_method_error_message("stripe"),
            )
            .into()),
            enums::PaymentMethodType::AliPayHk
            | enums::PaymentMethodType::Atome
            | enums::PaymentMethodType::Bizum
            | enums::PaymentMethodType::Alma
            | enums::PaymentMethodType::ClassicReward
            | enums::PaymentMethodType::Dana
            | enums::PaymentMethodType::DirectCarrierBilling
            | enums::PaymentMethodType::Efecty
            | enums::PaymentMethodType::Eft
            | enums::PaymentMethodType::EftDebitOrder
            | enums::PaymentMethodType::Evoucher
            | enums::PaymentMethodType::GoPay
            | enums::PaymentMethodType::Gcash
            | enums::PaymentMethodType::Interac
            | enums::PaymentMethodType::KakaoPay
            | enums::PaymentMethodType::LocalBankRedirect
            | enums::PaymentMethodType::MbWay
            | enums::PaymentMethodType::MobilePay
            | enums::PaymentMethodType::Momo
            | enums::PaymentMethodType::MomoAtm
            | enums::PaymentMethodType::OnlineBankingThailand
            | enums::PaymentMethodType::OnlineBankingCzechRepublic
            | enums::PaymentMethodType::OnlineBankingFinland
            | enums::PaymentMethodType::OnlineBankingPoland
            | enums::PaymentMethodType::OnlineBankingSlovakia
            | enums::PaymentMethodType::OpenBankingUk
            | enums::PaymentMethodType::OpenBankingPIS
            | enums::PaymentMethodType::PagoEfectivo
            | enums::PaymentMethodType::PayBright
            | enums::PaymentMethodType::Pse
            | enums::PaymentMethodType::RedCompra
            | enums::PaymentMethodType::RedPagos
            | enums::PaymentMethodType::SamsungPay
            | enums::PaymentMethodType::Swish
            | enums::PaymentMethodType::TouchNGo
            | enums::PaymentMethodType::Trustly
            | enums::PaymentMethodType::Twint
            | enums::PaymentMethodType::Vipps
            | enums::PaymentMethodType::Wero
            | enums::PaymentMethodType::Venmo
            | enums::PaymentMethodType::Alfamart
            | enums::PaymentMethodType::BcaBankTransfer
            | enums::PaymentMethodType::BniVa
            | enums::PaymentMethodType::CimbVa
            | enums::PaymentMethodType::BriVa
            | enums::PaymentMethodType::DanamonVa
            | enums::PaymentMethodType::Indomaret
            | enums::PaymentMethodType::MandiriVa
            | enums::PaymentMethodType::PermataBankTransfer
            | enums::PaymentMethodType::PaySafeCard
            | enums::PaymentMethodType::Paze
            | enums::PaymentMethodType::Qris
            | enums::PaymentMethodType::Givex
            | enums::PaymentMethodType::Benefit
            | enums::PaymentMethodType::Knet
            | enums::PaymentMethodType::SevenEleven
            | enums::PaymentMethodType::Lawson
            | enums::PaymentMethodType::MiniStop
            | enums::PaymentMethodType::FamilyMart
            | enums::PaymentMethodType::Seicomart
            | enums::PaymentMethodType::PayEasy
            | enums::PaymentMethodType::LocalBankTransfer
            | enums::PaymentMethodType::InstantBankTransfer
            | enums::PaymentMethodType::InstantBankTransferFinland
            | enums::PaymentMethodType::InstantBankTransferPoland
            | enums::PaymentMethodType::SepaBankTransfer
            | enums::PaymentMethodType::Walley
            | enums::PaymentMethodType::Fps
            | enums::PaymentMethodType::DuitNow
            | enums::PaymentMethodType::PromptPay
            | enums::PaymentMethodType::VietQr
            | enums::PaymentMethodType::IndonesianBankTransfer
            | enums::PaymentMethodType::Flexiti
            | enums::PaymentMethodType::Mifinity
            | enums::PaymentMethodType::Breadpay
            | enums::PaymentMethodType::UpiQr
            | enums::PaymentMethodType::OpenBanking
            | enums::PaymentMethodType::NetworkToken
            | enums::PaymentMethodType::Ted => Err(ConnectorError::NotImplemented(
                get_unimplemented_payment_method_error_message("stripe"),
            )
            .into()),
        }
    }
}

#[derive(Debug, Eq, PartialEq, Serialize, Clone)]
#[serde(rename_all = "snake_case")]
pub enum BankTransferType {
    GbBankTransfer,
    EuBankTransfer,
    #[serde(rename = "bank_transfer")]
    BankTransfers,
}

#[derive(Debug, Eq, PartialEq, Serialize, Clone)]
#[serde(rename_all = "snake_case")]
pub enum StripeBankNames {
    AbnAmro,
    ArzteUndApothekerBank,
    AsnBank,
    AustrianAnadiBankAg,
    BankAustria,
    BankhausCarlSpangler,
    BankhausSchelhammerUndSchatteraAg,
    BawagPskAg,
    BksBankAg,
    BrullKallmusBankAg,
    BtvVierLanderBank,
    Bunq,
    CapitalBankGraweGruppeAg,
    CitiHandlowy,
    Dolomitenbank,
    EasybankAg,
    ErsteBankUndSparkassen,
    Handelsbanken,
    HypoAlpeadriabankInternationalAg,
    HypoNoeLbFurNiederosterreichUWien,
    HypoOberosterreichSalzburgSteiermark,
    HypoTirolBankAg,
    HypoVorarlbergBankAg,
    HypoBankBurgenlandAktiengesellschaft,
    Ing,
    Knab,
    MarchfelderBank,
    OberbankAg,
    RaiffeisenBankengruppeOsterreich,
    SchoellerbankAg,
    SpardaBankWien,
    VolksbankGruppe,
    VolkskreditbankAg,
    VrBankBraunau,
    Moneyou,
    Rabobank,
    Regiobank,
    Revolut,
    SnsBank,
    TriodosBank,
    VanLanschot,
    PlusBank,
    EtransferPocztowy24,
    BankiSpbdzielcze,
    BankNowyBfgSa,
    GetinBank,
    Blik,
    NoblePay,
    #[serde(rename = "ideabank")]
    IdeaBank,
    #[serde(rename = "envelobank")]
    EnveloBank,
    NestPrzelew,
    MbankMtransfer,
    Inteligo,
    PbacZIpko,
    BnpParibas,
    BankPekaoSa,
    VolkswagenBank,
    AliorBank,
    Boz,
}

// This is used only for Disputes
impl From<WebhookEventStatus> for api_models::webhooks::IncomingWebhookEvent {
    fn from(value: WebhookEventStatus) -> Self {
        match value {
            WebhookEventStatus::WarningNeedsResponse | WebhookEventStatus::NeedsResponse => {
                Self::DisputeOpened
            }
            WebhookEventStatus::WarningClosed => Self::DisputeCancelled,
            WebhookEventStatus::WarningUnderReview | WebhookEventStatus::UnderReview => {
                Self::DisputeChallenged
            }
            WebhookEventStatus::Won => Self::DisputeWon,
            WebhookEventStatus::Lost => Self::DisputeLost,
            WebhookEventStatus::ChargeRefunded
            | WebhookEventStatus::Succeeded
            | WebhookEventStatus::RequiresPaymentMethod
            | WebhookEventStatus::RequiresConfirmation
            | WebhookEventStatus::RequiresAction
            | WebhookEventStatus::Processing
            | WebhookEventStatus::RequiresCapture
            | WebhookEventStatus::Canceled
            | WebhookEventStatus::Chargeable
            | WebhookEventStatus::Failed
            | WebhookEventStatus::Unknown => Self::EventNotSupported,
        }
    }
}

impl TryFrom<&enums::BankNames> for StripeBankNames {
    type Error = ConnectorError;
    fn try_from(bank: &enums::BankNames) -> Result<Self, Self::Error> {
        Ok(match bank {
            enums::BankNames::AbnAmro => Self::AbnAmro,
            enums::BankNames::ArzteUndApothekerBank => Self::ArzteUndApothekerBank,
            enums::BankNames::AsnBank => Self::AsnBank,
            enums::BankNames::AustrianAnadiBankAg => Self::AustrianAnadiBankAg,
            enums::BankNames::BankAustria => Self::BankAustria,
            enums::BankNames::BankhausCarlSpangler => Self::BankhausCarlSpangler,
            enums::BankNames::BankhausSchelhammerUndSchatteraAg => {
                Self::BankhausSchelhammerUndSchatteraAg
            }
            enums::BankNames::BawagPskAg => Self::BawagPskAg,
            enums::BankNames::BksBankAg => Self::BksBankAg,
            enums::BankNames::BrullKallmusBankAg => Self::BrullKallmusBankAg,
            enums::BankNames::BtvVierLanderBank => Self::BtvVierLanderBank,
            enums::BankNames::Bunq => Self::Bunq,
            enums::BankNames::CapitalBankGraweGruppeAg => Self::CapitalBankGraweGruppeAg,
            enums::BankNames::Citi => Self::CitiHandlowy,
            enums::BankNames::Dolomitenbank => Self::Dolomitenbank,
            enums::BankNames::EasybankAg => Self::EasybankAg,
            enums::BankNames::ErsteBankUndSparkassen => Self::ErsteBankUndSparkassen,
            enums::BankNames::Handelsbanken => Self::Handelsbanken,
            enums::BankNames::HypoAlpeadriabankInternationalAg => {
                Self::HypoAlpeadriabankInternationalAg
            }

            enums::BankNames::HypoNoeLbFurNiederosterreichUWien => {
                Self::HypoNoeLbFurNiederosterreichUWien
            }
            enums::BankNames::HypoOberosterreichSalzburgSteiermark => {
                Self::HypoOberosterreichSalzburgSteiermark
            }
            enums::BankNames::HypoTirolBankAg => Self::HypoTirolBankAg,
            enums::BankNames::HypoVorarlbergBankAg => Self::HypoVorarlbergBankAg,
            enums::BankNames::HypoBankBurgenlandAktiengesellschaft => {
                Self::HypoBankBurgenlandAktiengesellschaft
            }
            enums::BankNames::Ing => Self::Ing,
            enums::BankNames::Knab => Self::Knab,
            enums::BankNames::MarchfelderBank => Self::MarchfelderBank,
            enums::BankNames::OberbankAg => Self::OberbankAg,
            enums::BankNames::RaiffeisenBankengruppeOsterreich => {
                Self::RaiffeisenBankengruppeOsterreich
            }
            enums::BankNames::Rabobank => Self::Rabobank,
            enums::BankNames::Regiobank => Self::Regiobank,
            enums::BankNames::Revolut => Self::Revolut,
            enums::BankNames::SnsBank => Self::SnsBank,
            enums::BankNames::TriodosBank => Self::TriodosBank,
            enums::BankNames::VanLanschot => Self::VanLanschot,
            enums::BankNames::Moneyou => Self::Moneyou,
            enums::BankNames::SchoellerbankAg => Self::SchoellerbankAg,
            enums::BankNames::SpardaBankWien => Self::SpardaBankWien,
            enums::BankNames::VolksbankGruppe => Self::VolksbankGruppe,
            enums::BankNames::VolkskreditbankAg => Self::VolkskreditbankAg,
            enums::BankNames::VrBankBraunau => Self::VrBankBraunau,
            enums::BankNames::PlusBank => Self::PlusBank,
            enums::BankNames::EtransferPocztowy24 => Self::EtransferPocztowy24,
            enums::BankNames::BankiSpbdzielcze => Self::BankiSpbdzielcze,
            enums::BankNames::BankNowyBfgSa => Self::BankNowyBfgSa,
            enums::BankNames::GetinBank => Self::GetinBank,
            enums::BankNames::Blik => Self::Blik,
            enums::BankNames::NoblePay => Self::NoblePay,
            enums::BankNames::IdeaBank => Self::IdeaBank,
            enums::BankNames::EnveloBank => Self::EnveloBank,
            enums::BankNames::NestPrzelew => Self::NestPrzelew,
            enums::BankNames::MbankMtransfer => Self::MbankMtransfer,
            enums::BankNames::Inteligo => Self::Inteligo,
            enums::BankNames::PbacZIpko => Self::PbacZIpko,
            enums::BankNames::BnpParibas => Self::BnpParibas,
            enums::BankNames::BankPekaoSa => Self::BankPekaoSa,
            enums::BankNames::VolkswagenBank => Self::VolkswagenBank,
            enums::BankNames::AliorBank => Self::AliorBank,
            enums::BankNames::Boz => Self::Boz,

            _ => Err(ConnectorError::NotImplemented(
                get_unimplemented_payment_method_error_message("stripe"),
            ))?,
        })
    }
}

fn validate_and_get_setup_future_usage(
    setup_future_usage: Option<common_enums::FutureUsage>,
    payment_method_type: Option<common_enums::PaymentMethodType>,
) -> Result<Option<common_enums::FutureUsage>, error_stack::Report<ConnectorError>> {
    match payment_method_type {
        Some(common_enums::PaymentMethodType::Affirm)
        | Some(common_enums::PaymentMethodType::AfterpayClearpay) => Ok(None),
        Some(_) | None => Ok(setup_future_usage),
    }
}

fn validate_shipping_address_against_payment_method(
    shipping_address: &Option<StripeShippingAddress>,
    payment_method: Option<&StripePaymentMethodType>,
) -> Result<(), error_stack::Report<ConnectorError>> {
    match payment_method {
        Some(StripePaymentMethodType::AfterpayClearpay) => match shipping_address {
            Some(address) => {
                let missing_fields = collect_missing_value_keys!(
                    ("shipping.address.line1", address.line1),
                    ("shipping.address.country", address.country),
                    ("shipping.address.zip", address.zip)
                );

                if !missing_fields.is_empty() {
                    return Err(ConnectorError::MissingRequiredFields {
                        field_names: missing_fields.into_iter().map(Into::into).collect(),
                    }
                    .into());
                }
                Ok(())
            }
            None => Err(ConnectorError::MissingRequiredField {
                field_name: "shipping.address".into(),
            }
            .into()),
        },
        _ => Ok(()),
    }
}

impl TryFrom<&PayLaterData> for StripePaymentMethodType {
    type Error = ConnectorError;
    fn try_from(pay_later_data: &PayLaterData) -> Result<Self, Self::Error> {
        match pay_later_data {
            PayLaterData::KlarnaRedirect { .. } => Ok(Self::Klarna),
            PayLaterData::AffirmRedirect {} => Ok(Self::Affirm),
            PayLaterData::AfterpayClearpayRedirect { .. } => Ok(Self::AfterpayClearpay),

            PayLaterData::KlarnaSdk { .. }
            | PayLaterData::PayBrightRedirect {}
            | PayLaterData::WalleyRedirect {}
            | PayLaterData::AlmaRedirect {}
            | PayLaterData::FlexitiRedirect { .. }
            | PayLaterData::AtomeRedirect {}
            | PayLaterData::BreadpayRedirect {}
            | PayLaterData::PayjustnowRedirect {} => Err(ConnectorError::NotImplemented(
                get_unimplemented_payment_method_error_message("stripe"),
            )),
        }
    }
}

impl TryFrom<&BankRedirectData> for StripePaymentMethodType {
    type Error = ConnectorError;
    fn try_from(bank_redirect_data: &BankRedirectData) -> Result<Self, Self::Error> {
        match bank_redirect_data {
            BankRedirectData::Giropay { .. } => Ok(Self::Giropay),
            BankRedirectData::Ideal { .. } => Ok(Self::Ideal),
            BankRedirectData::Sofort { .. } => Ok(Self::Sofort),
            BankRedirectData::BancontactCard { .. } => Ok(Self::Bancontact),
            BankRedirectData::Przelewy24 { .. } => Ok(Self::Przelewy24),
            BankRedirectData::Eps { .. } => Ok(Self::Eps),
            BankRedirectData::Blik { .. } => Ok(Self::Blik),
            BankRedirectData::OnlineBankingFpx { .. } => Err(ConnectorError::NotImplemented(
                get_unimplemented_payment_method_error_message("stripe"),
            )),
            BankRedirectData::Bizum {}
            | BankRedirectData::Interac { .. }
            | BankRedirectData::Eft { .. }
            | BankRedirectData::OnlineBankingCzechRepublic { .. }
            | BankRedirectData::OnlineBankingFinland { .. }
            | BankRedirectData::OnlineBankingPoland { .. }
            | BankRedirectData::OnlineBankingSlovakia { .. }
            | BankRedirectData::OnlineBankingThailand { .. }
            | BankRedirectData::OpenBankingUk { .. }
            | BankRedirectData::Trustly { .. }
            | BankRedirectData::LocalBankRedirect {}
            | BankRedirectData::OpenBanking { .. } => Err(ConnectorError::NotImplemented(
                get_unimplemented_payment_method_error_message("stripe"),
            )),
        }
    }
}

fn get_stripe_payment_method_type_from_wallet_data(
    wallet_data: &WalletData,
) -> Result<Option<StripePaymentMethodType>, ConnectorError> {
    match wallet_data {
        WalletData::AliPayRedirect(_) => Ok(Some(StripePaymentMethodType::Alipay)),
        WalletData::ApplePay(_) => Ok(None),
        WalletData::GooglePay(_) => Ok(Some(StripePaymentMethodType::Card)),
        WalletData::WeChatPayQr(_) => Ok(Some(StripePaymentMethodType::Wechatpay)),
        WalletData::CashappQr(_) => Ok(Some(StripePaymentMethodType::Cashapp)),
        WalletData::AmazonPayRedirect(_) => Ok(Some(StripePaymentMethodType::AmazonPay)),
        WalletData::RevolutPay(_) => Ok(Some(StripePaymentMethodType::RevolutPay)),
        WalletData::MobilePayRedirect(_) => Err(ConnectorError::NotImplemented(
            get_unimplemented_payment_method_error_message("stripe"),
        )),
        WalletData::PaypalRedirect(_)
        | WalletData::AliPayQr(_)
        | WalletData::BluecodeRedirect {}
        | WalletData::Paysera(_)
        | WalletData::Skrill(_)
        | WalletData::Neteller(_)
        | WalletData::AmazonPay(_)
        | WalletData::AliPayHkRedirect(_)
        | WalletData::MomoRedirect(_)
        | WalletData::KakaoPayRedirect(_)
        | WalletData::GoPayRedirect(_)
        | WalletData::GcashRedirect(_)
        | WalletData::ApplePayRedirect(_)
        | WalletData::ApplePayThirdPartySdk(_)
        | WalletData::DanaRedirect {}
        | WalletData::GooglePayRedirect(_)
        | WalletData::GooglePayThirdPartySdk(_)
        | WalletData::MbWayRedirect(_)
        | WalletData::PaypalSdk(_)
        | WalletData::Paze(_)
        | WalletData::SamsungPay(_)
        | WalletData::TwintRedirect {}
        | WalletData::VippsRedirect {}
        | WalletData::WeroRedirect {}
        | WalletData::TouchNGoRedirect(_)
        | WalletData::SwishQr(_)
        | WalletData::WeChatPayRedirect(_)
        | WalletData::Mifinity(_) => Err(ConnectorError::NotImplemented(
            get_unimplemented_payment_method_error_message("stripe"),
        )),
    }
}

impl TryFrom<&payment_method_data::BankDebitData> for StripePaymentMethodType {
    type Error = ConnectorError;
    fn try_from(bank_debit_data: &payment_method_data::BankDebitData) -> Result<Self, Self::Error> {
        match bank_debit_data {
            payment_method_data::BankDebitData::AchBankDebit { .. } => Ok(Self::Ach),
            payment_method_data::BankDebitData::SepaBankDebit { .. } => Ok(Self::Sepa),
            payment_method_data::BankDebitData::BecsBankDebit { .. } => Ok(Self::Becs),
            payment_method_data::BankDebitData::BacsBankDebit { .. } => Ok(Self::Bacs),
            payment_method_data::BankDebitData::SepaGuarenteedBankDebit { .. }
            | payment_method_data::BankDebitData::EftDebitOrder { .. } => {
                Err(ConnectorError::NotImplemented(
                    get_unimplemented_payment_method_error_message("stripe"),
                ))
            }
        }
    }
}

fn get_bank_debit_data(
    bank_debit_data: &payment_method_data::BankDebitData,
) -> (Option<StripePaymentMethodType>, Option<BankDebitData>) {
    match bank_debit_data {
        payment_method_data::BankDebitData::AchBankDebit {
            account_number,
            routing_number,
            ..
        } => {
            let ach_data = BankDebitData::Ach {
                account_holder_type: "individual".to_string(),
                account_number: account_number.to_owned(),
                routing_number: routing_number.to_owned(),
            };
            (Some(StripePaymentMethodType::Ach), Some(ach_data))
        }
        payment_method_data::BankDebitData::SepaBankDebit { iban, .. } => {
            let sepa_data: BankDebitData = BankDebitData::Sepa {
                iban: iban.to_owned(),
            };
            (Some(StripePaymentMethodType::Sepa), Some(sepa_data))
        }
        payment_method_data::BankDebitData::BecsBankDebit {
            account_number,
            bsb_number,
            ..
        } => {
            let becs_data = BankDebitData::Becs {
                account_number: account_number.to_owned(),
                bsb_number: bsb_number.to_owned(),
            };
            (Some(StripePaymentMethodType::Becs), Some(becs_data))
        }
        payment_method_data::BankDebitData::BacsBankDebit {
            account_number,
            sort_code,
            ..
        } => {
            let bacs_data = BankDebitData::Bacs {
                account_number: account_number.to_owned(),
                sort_code: Secret::new(sort_code.clone().expose().replace('-', "")),
            };
            (Some(StripePaymentMethodType::Bacs), Some(bacs_data))
        }
        _ => (None, None),
    }
}

pub struct PaymentRequestDetails {
    pub auth_type: enums::AuthenticationType,
    pub payment_method_token: Option<PaymentMethodToken>,
    pub is_customer_initiated_mandate_payment: Option<bool>,
    pub billing_address: StripeBillingAddress,
    pub request_incremental_authorization: bool,
    pub request_extended_authorization:
        Option<primitive_wrappers::RequestExtendedAuthorizationBool>,
    pub request_overcapture: Option<StripeRequestOvercaptureBool>,
}

fn create_stripe_card_payment_method(
    card_details: StripeCardDetails,
    payment_request_details: PaymentRequestDetails,
    authentication: Option<AuthenticationData>,
) -> Result<
    (
        StripePaymentMethodData,
        Option<StripePaymentMethodType>,
        StripeBillingAddress,
    ),
    error_stack::Report<ConnectorError>,
> {
    Ok((
        StripePaymentMethodData::try_from((
            card_details,
            payment_request_details.auth_type,
            authentication,
            payment_request_details.request_incremental_authorization,
            payment_request_details.request_extended_authorization,
            payment_request_details.request_overcapture,
        ))?,
        Some(StripePaymentMethodType::Card),
        payment_request_details.billing_address,
    ))
}

fn create_stripe_payment_method(
    payment_method_data: &PaymentMethodData,
    payment_request_details: PaymentRequestDetails,
    authentication: Option<AuthenticationData>,
) -> Result<
    (
        StripePaymentMethodData,
        Option<StripePaymentMethodType>,
        StripeBillingAddress,
    ),
    error_stack::Report<ConnectorError>,
> {
    match payment_method_data {
        PaymentMethodData::Card(card) => create_stripe_card_payment_method(
            StripeCardDetails::from(card),
            payment_request_details,
            authentication,
        ),
        PaymentMethodData::CardWithOptionalCVC(card) => create_stripe_card_payment_method(
            StripeCardDetails::from(card),
            payment_request_details,
            authentication,
        ),
        PaymentMethodData::PayLater(pay_later_data) => {
            let stripe_pm_type = StripePaymentMethodType::try_from(pay_later_data)?;

            Ok((
                StripePaymentMethodData::PayLater(StripePayLaterData {
                    payment_method_data_type: stripe_pm_type,
                }),
                Some(stripe_pm_type),
                payment_request_details.billing_address,
            ))
        }
        PaymentMethodData::BankRedirect(bank_redirect_data) => {
            let billing_address =
                if payment_request_details.is_customer_initiated_mandate_payment == Some(true) {
                    mandatory_parameters_for_sepa_bank_debit_mandates(
                        &Some(payment_request_details.billing_address.to_owned()),
                        payment_request_details.is_customer_initiated_mandate_payment,
                    )?
                } else {
                    payment_request_details.billing_address
                };
            let pm_type = StripePaymentMethodType::try_from(bank_redirect_data)?;
            let bank_redirect_data = StripePaymentMethodData::try_from(bank_redirect_data)?;

            Ok((bank_redirect_data, Some(pm_type), billing_address))
        }
        PaymentMethodData::Wallet(wallet_data) => {
            let pm_type = get_stripe_payment_method_type_from_wallet_data(wallet_data)?;
            let wallet_specific_data = StripePaymentMethodData::try_from((
                wallet_data,
                payment_request_details.payment_method_token,
                payment_request_details.auth_type,
            ))?;
            Ok((
                wallet_specific_data,
                pm_type,
                payment_request_details.billing_address,
            ))
        }
        PaymentMethodData::BankDebit(bank_debit_data) => {
            let (pm_type, bank_debit_data) = get_bank_debit_data(bank_debit_data);

            let pm_data = StripePaymentMethodData::BankDebit(StripeBankDebitData {
                bank_specific_data: bank_debit_data,
            });

            Ok((pm_data, pm_type, payment_request_details.billing_address))
        }
        PaymentMethodData::BankTransfer(bank_transfer_data) => match bank_transfer_data.deref() {
            payment_method_data::BankTransferData::AchBankTransfer {} => Ok((
                StripePaymentMethodData::BankTransfer(StripeBankTransferData::AchBankTransfer(
                    Box::new(AchTransferData {
                        payment_method_data_type: StripePaymentMethodType::CustomerBalance,
                        bank_transfer_type: StripeCreditTransferTypes::AchCreditTransfer,
                        payment_method_type: StripePaymentMethodType::CustomerBalance,
                        balance_funding_type: BankTransferType::BankTransfers,
                    }),
                )),
                None,
                payment_request_details.billing_address,
            )),
            payment_method_data::BankTransferData::MultibancoBankTransfer {} => Ok((
                StripePaymentMethodData::BankTransfer(
                    StripeBankTransferData::MultibancoBankTransfers(Box::new(
                        MultibancoTransferData {
                            payment_method_data_type: StripeCreditTransferTypes::Multibanco,
                            payment_method_type: StripeCreditTransferTypes::Multibanco,
                            email: payment_request_details.billing_address.email.ok_or(
                                ConnectorError::MissingRequiredField {
                                    field_name: "billing_address.email".into(),
                                },
                            )?,
                        },
                    )),
                ),
                None,
                StripeBillingAddress::default(),
            )),
            payment_method_data::BankTransferData::SepaBankTransfer {} => Ok((
                StripePaymentMethodData::BankTransfer(StripeBankTransferData::SepaBankTransfer(
                    Box::new(SepaBankTransferData {
                        payment_method_data_type: StripePaymentMethodType::CustomerBalance,
                        bank_transfer_type: BankTransferType::EuBankTransfer,
                        balance_funding_type: BankTransferType::BankTransfers,
                        payment_method_type: StripePaymentMethodType::CustomerBalance,
                        country: payment_request_details.billing_address.country.ok_or(
                            ConnectorError::MissingRequiredField {
                                field_name: "billing_address.country".into(),
                            },
                        )?,
                    }),
                )),
                Some(StripePaymentMethodType::CustomerBalance),
                payment_request_details.billing_address,
            )),
            payment_method_data::BankTransferData::BacsBankTransfer {} => Ok((
                StripePaymentMethodData::BankTransfer(StripeBankTransferData::BacsBankTransfers(
                    Box::new(BacsBankTransferData {
                        payment_method_data_type: StripePaymentMethodType::CustomerBalance,
                        bank_transfer_type: BankTransferType::GbBankTransfer,
                        balance_funding_type: BankTransferType::BankTransfers,
                        payment_method_type: StripePaymentMethodType::CustomerBalance,
                    }),
                )),
                Some(StripePaymentMethodType::CustomerBalance),
                payment_request_details.billing_address,
            )),
            payment_method_data::BankTransferData::Pix { .. } => Err(
                ConnectorError::NotImplemented(get_unimplemented_payment_method_error_message(
                    "stripe",
                ))
                .into(),
            ),
            payment_method_data::BankTransferData::PixAutomaticoPush { .. }
            | payment_method_data::BankTransferData::PixAutomaticoQr {}
            | payment_method_data::BankTransferData::PixEmv {}
            | payment_method_data::BankTransferData::PixQr {}
            | payment_method_data::BankTransferData::Pse {}
            | payment_method_data::BankTransferData::LocalBankTransfer { .. }
            | payment_method_data::BankTransferData::InstantBankTransfer {}
            | payment_method_data::BankTransferData::InstantBankTransferFinland { .. }
            | payment_method_data::BankTransferData::InstantBankTransferPoland { .. }
            | payment_method_data::BankTransferData::PermataBankTransfer { .. }
            | payment_method_data::BankTransferData::BcaBankTransfer { .. }
            | payment_method_data::BankTransferData::BniVaBankTransfer { .. }
            | payment_method_data::BankTransferData::BriVaBankTransfer { .. }
            | payment_method_data::BankTransferData::CimbVaBankTransfer { .. }
            | payment_method_data::BankTransferData::DanamonVaBankTransfer { .. }
            | payment_method_data::BankTransferData::IndonesianBankTransfer { .. }
            | payment_method_data::BankTransferData::MandiriVaBankTransfer { .. } => Err(
                ConnectorError::NotImplemented(get_unimplemented_payment_method_error_message(
                    "stripe",
                ))
                .into(),
            ),
        },
        PaymentMethodData::Crypto(_) => Err(ConnectorError::NotImplemented(
            get_unimplemented_payment_method_error_message("stripe"),
        )
        .into()),

        PaymentMethodData::GiftCard(giftcard_data) => match giftcard_data.deref() {
            GiftCardData::Givex(_)
            | GiftCardData::PaySafeCard {}
            | GiftCardData::BhnCardNetwork(_) => Err(ConnectorError::NotImplemented(
                get_unimplemented_payment_method_error_message("stripe"),
            )
            .into()),
        },
        PaymentMethodData::CardRedirect(cardredirect_data) => match cardredirect_data {
            CardRedirectData::Knet {}
            | CardRedirectData::Benefit {}
            | CardRedirectData::MomoAtm {}
            | CardRedirectData::CardRedirect {} => Err(ConnectorError::NotImplemented(
                get_unimplemented_payment_method_error_message("stripe"),
            )
            .into()),
        },
        PaymentMethodData::Reward | PaymentMethodData::ExternalVaultProxy(_) => Err(
            ConnectorError::NotImplemented(get_unimplemented_payment_method_error_message(
                "stripe",
            ))
            .into(),
        ),

        PaymentMethodData::Voucher(voucher_data) => match voucher_data {
            VoucherData::Boleto(_) | VoucherData::Oxxo => Err(ConnectorError::NotImplemented(
                get_unimplemented_payment_method_error_message("stripe"),
            )
            .into()),
            VoucherData::Alfamart(_)
            | VoucherData::Efecty
            | VoucherData::PagoEfectivo
            | VoucherData::RedCompra
            | VoucherData::RedPagos
            | VoucherData::Indomaret(_)
            | VoucherData::SevenEleven(_)
            | VoucherData::Lawson(_)
            | VoucherData::MiniStop(_)
            | VoucherData::FamilyMart(_)
            | VoucherData::Seicomart(_)
            | VoucherData::PayEasy(_) => Err(ConnectorError::NotImplemented(
                get_unimplemented_payment_method_error_message("stripe"),
            )
            .into()),
        },

        PaymentMethodData::Upi(_)
        | PaymentMethodData::RealTimePayment(_)
        | PaymentMethodData::MobilePayment(_)
        | PaymentMethodData::MandatePayment
        | PaymentMethodData::OpenBanking(_)
        | PaymentMethodData::CardToken(_)
        | PaymentMethodData::NetworkToken(_)
        | PaymentMethodData::CardDetailsForNetworkTransactionId(_)
        | PaymentMethodData::CardWithNetworkTokenDetails(_)
        | PaymentMethodData::CardWithLimitedDetails(_)
        | PaymentMethodData::DecryptedWalletTokenDetailsForNetworkTransactionId(_)
        | PaymentMethodData::NetworkTokenDetailsForNetworkTransactionId(_) => Err(
            ConnectorError::NotImplemented(get_unimplemented_payment_method_error_message(
                "stripe",
            ))
            .into(),
        ),
    }
}

fn get_stripe_card_network(card_network: common_enums::CardNetwork) -> Option<StripeCardNetwork> {
    match card_network {
        common_enums::CardNetwork::Visa => Some(StripeCardNetwork::Visa),
        common_enums::CardNetwork::Mastercard => Some(StripeCardNetwork::Mastercard),
        common_enums::CardNetwork::CartesBancaires => Some(StripeCardNetwork::CartesBancaires),
        common_enums::CardNetwork::AmericanExpress
        | common_enums::CardNetwork::JCB
        | common_enums::CardNetwork::DinersClub
        | common_enums::CardNetwork::Discover
        | common_enums::CardNetwork::UnionPay
        | common_enums::CardNetwork::Interac
        | common_enums::CardNetwork::RuPay
        | common_enums::CardNetwork::Maestro
        | common_enums::CardNetwork::Star
        | common_enums::CardNetwork::Accel
        | common_enums::CardNetwork::Pulse
        | common_enums::CardNetwork::Nyce
        | common_enums::CardNetwork::Prop
        | common_enums::CardNetwork::PrivateLabel
        | common_enums::CardNetwork::Dinacard
        | common_enums::CardNetwork::AirPlus
        | common_enums::CardNetwork::Aurore
        | common_enums::CardNetwork::EftposAustralia
        | common_enums::CardNetwork::GeCapital
        | common_enums::CardNetwork::Uatp => None,
    }
}

/// Card fields sent to Stripe, built from either `Card` or the CVV-less `CardWithOptionalCVC`.
pub struct StripeCardDetails {
    card_number: cards::CardNumber,
    card_exp_month: Secret<String>,
    card_exp_year: Secret<String>,
    card_cvc: Option<Secret<String>>,
    card_network: Option<common_enums::CardNetwork>,
}

impl From<&Card> for StripeCardDetails {
    fn from(card: &Card) -> Self {
        Self {
            card_number: card.card_number.clone(),
            card_exp_month: card.card_exp_month.clone(),
            card_exp_year: card.card_exp_year.clone(),
            card_cvc: Some(card.card_cvc.clone()),
            card_network: card.card_network.clone(),
        }
    }
}

impl From<(StripeCardDetails, StripeBillingAddressCardToken)> for StripeCardToken {
    fn from((card, billing): (StripeCardDetails, StripeBillingAddressCardToken)) -> Self {
        Self {
            payment_method_type: Some(StripePaymentMethodType::Card),
            token_card_number: card.card_number,
            token_card_exp_month: card.card_exp_month,
            token_card_exp_year: card.card_exp_year,
            token_card_cvc: card.card_cvc,
            billing,
        }
    }
}

impl From<&CardWithOptionalCVC> for StripeCardDetails {
    fn from(card: &CardWithOptionalCVC) -> Self {
        Self {
            card_number: card.card_number.clone(),
            card_exp_month: card.card_exp_month.clone(),
            card_exp_year: card.card_exp_year.clone(),
            card_cvc: card.card_cvc.clone(),
            card_network: card.card_network.clone(),
        }
    }
}

impl
    TryFrom<(
        StripeCardDetails,
        enums::AuthenticationType,
        Option<AuthenticationData>,
        bool,
        Option<primitive_wrappers::RequestExtendedAuthorizationBool>,
        Option<StripeRequestOvercaptureBool>,
    )> for StripePaymentMethodData
{
    type Error = ConnectorError;
    fn try_from(
        (
            card,
            payment_method_auth_type,
            authentication_data,
            request_incremental_authorization,
            request_extended_authorization,
            request_overcapture,
        ): (
            StripeCardDetails,
            enums::AuthenticationType,
            Option<AuthenticationData>,
            bool,
            Option<primitive_wrappers::RequestExtendedAuthorizationBool>,
            Option<StripeRequestOvercaptureBool>,
        ),
    ) -> Result<Self, Self::Error> {
        let payment_method_auth_type = match authentication_data {
            Some(data) => Some(StripePaymentMethodAuthType::External3ds(
                StripeExternalThreeDsData {
                    three_ds_version: data.message_version.map(|version| version.to_string()),
                    electronic_commerce_indicator: data.eci,
                    cryptogram: data.cavv,
                    transaction_id: data.ds_trans_id,
                    ares_trans_status: data.transaction_status,
                    exemption_indicator: data.exemption_indicator.and_then(|risk| match risk {
                        common_enums::ExemptionIndicator::LowRiskProgram
                        | common_enums::ExemptionIndicator::LowValue => {
                            Some(StripeThreeDsExemptionIndicator::LowRisk)
                        }
                        _ => None,
                    }),
                    error_on_requires_action: true,
                },
            )),
            None => Some(payment_method_auth_type.into()),
        };
        Ok(Self::Card(StripeCardData {
            payment_method_data_type: StripePaymentMethodType::Card,
            payment_method_data_card_number: card.card_number,
            payment_method_data_card_exp_month: card.card_exp_month,
            payment_method_data_card_exp_year: card.card_exp_year,
            payment_method_data_card_cvc: card.card_cvc,
            payment_method_auth_type,
            payment_method_data_card_preferred_network: card
                .card_network
                .and_then(get_stripe_card_network),
            request_incremental_authorization: if request_incremental_authorization {
                Some(StripeRequestIncrementalAuthorization::IfAvailable)
            } else {
                None
            },
            request_extended_authorization: if request_extended_authorization
                .map(|request_extended_authorization| request_extended_authorization.is_true())
                .unwrap_or(false)
            {
                Some(StripeRequestExtendedAuthorization::IfAvailable)
            } else {
                None
            },
            request_overcapture,
        }))
    }
}

impl
    TryFrom<(
        &WalletData,
        Option<PaymentMethodToken>,
        enums::AuthenticationType,
    )> for StripePaymentMethodData
{
    type Error = error_stack::Report<ConnectorError>;
    fn try_from(
        (wallet_data, payment_method_token, auth_type): (
            &WalletData,
            Option<PaymentMethodToken>,
            enums::AuthenticationType,
        ),
    ) -> Result<Self, Self::Error> {
        match wallet_data {
            WalletData::ApplePay(applepay_data) => {
                let mut apple_pay_decrypt_data =
                    if let Some(PaymentMethodToken::ApplePayDecrypt(decrypt_data)) =
                        payment_method_token
                    {
                        let expiry_year_4_digit = decrypt_data.get_four_digit_expiry_year();
                        Some(Self::Wallet(StripeWallet::ApplePayPredecryptToken(
                            Box::new(StripeApplePayPredecrypt {
                                number: decrypt_data.clone().application_primary_account_number,
                                exp_year: expiry_year_4_digit,
                                exp_month: decrypt_data.application_expiration_month,
                                eci: get_stripe_wallet_eci(
                                    decrypt_data.payment_data.eci_indicator.as_ref(),
                                ),
                                cryptogram: decrypt_data.payment_data.online_payment_cryptogram,
                                tokenization_method: APPLE_PAY_TOKENIZATION_METHOD.to_string(),
                            }),
                        )))
                    } else if let Some(PaymentMethodToken::Token(applepay_token)) =
                        payment_method_token
                    {
                        Some(Self::Wallet(StripeWallet::ApplepayPayment(
                            ApplepayPayment {
                                token: applepay_token,
                                payment_method_types: StripePaymentMethodType::Card,
                            },
                        )))
                    } else {
                        None
                    };

                if apple_pay_decrypt_data.is_none() {
                    apple_pay_decrypt_data =
                        Some(Self::Wallet(StripeWallet::ApplepayToken(StripeApplePay {
                            pk_token: applepay_data.get_applepay_decoded_payment_data()?,
                            pk_token_instrument_name: applepay_data
                                .payment_method
                                .pm_type
                                .to_owned(),
                            pk_token_payment_network: applepay_data
                                .payment_method
                                .network
                                .to_owned(),
                            pk_token_transaction_id: Secret::new(
                                applepay_data.transaction_identifier.to_owned(),
                            ),
                        })));
                };
                let pmd = apple_pay_decrypt_data.ok_or(ConnectorError::MissingApplePayTokenData)?;
                Ok(pmd)
            }
            WalletData::WeChatPayQr(_) => Ok(Self::Wallet(StripeWallet::WechatpayPayment(
                WechatpayPayment {
                    client: WechatClient::Web,
                    payment_method_data_type: StripePaymentMethodType::Wechatpay,
                },
            ))),
            WalletData::AliPayRedirect(_) => {
                Ok(Self::Wallet(StripeWallet::AlipayPayment(AlipayPayment {
                    payment_method_data_type: StripePaymentMethodType::Alipay,
                })))
            }
            WalletData::CashappQr(_) => Ok(Self::Wallet(StripeWallet::Cashapp(CashappPayment {
                payment_method_data_type: StripePaymentMethodType::Cashapp,
            }))),
            WalletData::AmazonPayRedirect(_) => Ok(Self::Wallet(StripeWallet::AmazonpayPayment(
                AmazonpayPayment {
                    payment_method_types: StripePaymentMethodType::AmazonPay,
                },
            ))),
            WalletData::RevolutPay(_) => {
                Ok(Self::Wallet(StripeWallet::RevolutPay(RevolutpayPayment {
                    payment_method_types: StripePaymentMethodType::RevolutPay,
                })))
            }
            WalletData::GooglePay(gpay_data) => Ok(Self::try_from((
                gpay_data,
                payment_method_token,
                auth_type,
            ))?),
            WalletData::PaypalRedirect(_) | WalletData::MobilePayRedirect(_) => Err(
                ConnectorError::NotImplemented(get_unimplemented_payment_method_error_message(
                    "stripe",
                ))
                .into(),
            ),
            WalletData::AliPayQr(_)
            | WalletData::Paysera(_)
            | WalletData::BluecodeRedirect {}
            | WalletData::Skrill(_)
            | WalletData::Neteller(_)
            | WalletData::AmazonPay(_)
            | WalletData::AliPayHkRedirect(_)
            | WalletData::MomoRedirect(_)
            | WalletData::KakaoPayRedirect(_)
            | WalletData::GoPayRedirect(_)
            | WalletData::GcashRedirect(_)
            | WalletData::ApplePayRedirect(_)
            | WalletData::ApplePayThirdPartySdk(_)
            | WalletData::DanaRedirect {}
            | WalletData::GooglePayRedirect(_)
            | WalletData::GooglePayThirdPartySdk(_)
            | WalletData::MbWayRedirect(_)
            | WalletData::PaypalSdk(_)
            | WalletData::Paze(_)
            | WalletData::SamsungPay(_)
            | WalletData::TwintRedirect {}
            | WalletData::VippsRedirect {}
            | WalletData::WeroRedirect {}
            | WalletData::TouchNGoRedirect(_)
            | WalletData::SwishQr(_)
            | WalletData::WeChatPayRedirect(_)
            | WalletData::Mifinity(_) => Err(ConnectorError::NotImplemented(
                get_unimplemented_payment_method_error_message("stripe"),
            )
            .into()),
        }
    }
}

impl TryFrom<&BankRedirectData> for StripePaymentMethodData {
    type Error = error_stack::Report<ConnectorError>;
    fn try_from(bank_redirect_data: &BankRedirectData) -> Result<Self, Self::Error> {
        let payment_method_data_type = StripePaymentMethodType::try_from(bank_redirect_data)?;
        match bank_redirect_data {
            BankRedirectData::BancontactCard { .. } => Ok(Self::BankRedirect(
                StripeBankRedirectData::StripeBancontactCard(Box::new(StripeBancontactCard {
                    payment_method_data_type,
                })),
            )),
            BankRedirectData::Blik { blik_code } => Ok(Self::BankRedirect(
                StripeBankRedirectData::StripeBlik(Box::new(StripeBlik {
                    payment_method_data_type,
                    code: Secret::new(blik_code.clone().ok_or(
                        ConnectorError::MissingRequiredField {
                            field_name: "blik_code".into(),
                        },
                    )?),
                })),
            )),
            BankRedirectData::Eps { bank_name, .. } => Ok(Self::BankRedirect(
                StripeBankRedirectData::StripeEps(Box::new(StripeEps {
                    payment_method_data_type,
                    bank_name: bank_name
                        .map(|bank_name| StripeBankNames::try_from(&bank_name))
                        .transpose()?,
                })),
            )),
            BankRedirectData::Giropay { .. } => Ok(Self::BankRedirect(
                StripeBankRedirectData::StripeGiropay(Box::new(StripeGiropay {
                    payment_method_data_type,
                })),
            )),
            BankRedirectData::Ideal { bank_name, .. } => {
                let bank_name = bank_name
                    .map(|bank_name| StripeBankNames::try_from(&bank_name))
                    .transpose()?;
                Ok(Self::BankRedirect(StripeBankRedirectData::StripeIdeal(
                    Box::new(StripeIdeal {
                        payment_method_data_type,
                        ideal_bank_name: bank_name,
                    }),
                )))
            }
            BankRedirectData::Przelewy24 { bank_name, .. } => {
                let bank_name = bank_name
                    .map(|bank_name| StripeBankNames::try_from(&bank_name))
                    .transpose()?;
                Ok(Self::BankRedirect(
                    StripeBankRedirectData::StripePrezelewy24(Box::new(StripePrezelewy24 {
                        payment_method_data_type,
                        bank_name,
                    })),
                ))
            }
            BankRedirectData::OnlineBankingFpx { .. } => Err(ConnectorError::NotImplemented(
                get_unimplemented_payment_method_error_message("stripe"),
            )
            .into()),
            BankRedirectData::Bizum {}
            | BankRedirectData::Eft { .. }
            | BankRedirectData::Interac { .. }
            | BankRedirectData::OnlineBankingCzechRepublic { .. }
            | BankRedirectData::OnlineBankingFinland { .. }
            | BankRedirectData::OnlineBankingPoland { .. }
            | BankRedirectData::OnlineBankingSlovakia { .. }
            | BankRedirectData::OnlineBankingThailand { .. }
            | BankRedirectData::OpenBankingUk { .. }
            | BankRedirectData::Sofort { .. }
            | BankRedirectData::Trustly { .. }
            | BankRedirectData::LocalBankRedirect {}
            | BankRedirectData::OpenBanking { .. } => Err(ConnectorError::NotImplemented(
                get_unimplemented_payment_method_error_message("stripe"),
            )
            .into()),
        }
    }
}

impl
    TryFrom<(
        &GooglePayWalletData,
        Option<PaymentMethodToken>,
        enums::AuthenticationType,
    )> for StripePaymentMethodData
{
    type Error = error_stack::Report<ConnectorError>;
    fn try_from(
        (gpay_data, payment_method_token, auth_type): (
            &GooglePayWalletData,
            Option<PaymentMethodToken>,
            enums::AuthenticationType,
        ),
    ) -> Result<Self, error_stack::Report<ConnectorError>> {
        match payment_method_token {
            Some(PaymentMethodToken::GooglePayDecrypt(predecrypted_data)) => {
                // Use predecrypted token flow
                let expiry_year_4_digit = predecrypted_data
                    .get_four_digit_expiry_year()
                    .change_context(ConnectorError::InvalidDataFormat {
                        field_name: "expiry_year_4_digit".into(),
                    })?;

                // ECI is optional for the predecrypted token, only the cryptogram is required
                match predecrypted_data.cryptogram.clone() {
                    Some(cryptogram) => Ok(Self::Wallet(StripeWallet::GooglePayPredecryptToken(
                        Box::new(StripeGooglePayPredecrypt {
                            number: predecrypted_data.application_primary_account_number.clone(),
                            exp_year: expiry_year_4_digit,
                            exp_month: predecrypted_data.card_exp_month.clone(),
                            cryptogram,
                            eci: get_stripe_wallet_eci(predecrypted_data.eci_indicator.as_ref()),
                            tokenization_method: GOOGLE_PAY_TOKENIZATION_METHOD.to_string(),
                        }),
                    ))),
                    None => Ok(Self::Card(StripeCardData {
                        payment_method_data_type: StripePaymentMethodType::Card,
                        payment_method_data_card_number: predecrypted_data
                            .application_primary_account_number
                            .clone(),
                        payment_method_data_card_exp_month: predecrypted_data
                            .card_exp_month
                            .clone(),
                        payment_method_data_card_exp_year: expiry_year_4_digit,
                        payment_method_data_card_cvc: None,
                        payment_method_auth_type: Some(auth_type.into()),
                        payment_method_data_card_preferred_network: None,
                        request_incremental_authorization: None,
                        request_extended_authorization: None,
                        request_overcapture: None,
                    })),
                }
            }
            Some(PaymentMethodToken::Token(gpay_token)) => {
                // Use decrypted token flow
                Ok(Self::Wallet(StripeWallet::GooglepayToken(GooglePayToken {
                    token: gpay_token,
                    payment_type: StripePaymentMethodType::Card,
                })))
            }
            _ => {
                // Use encrypted token flow
                Ok(Self::Wallet(StripeWallet::GooglepayToken(GooglePayToken {
                    token: Secret::new(
                        gpay_data
                            .tokenization_data
                            .get_encrypted_google_pay_token()
                            .change_context(ConnectorError::MissingRequiredField {
                                field_name: "gpay wallet_token".into(),
                            })?
                            .as_bytes()
                            .parse_struct::<StripeGpayToken>("StripeGpayToken")
                            .change_context(ConnectorError::InvalidWalletToken {
                                wallet_name: "Google Pay".to_string(),
                            })?
                            .id,
                    ),
                    payment_type: StripePaymentMethodType::Card,
                })))
            }
        }
    }
}

fn get_stripe_moto_flag(
    payment_method_data: &PaymentMethodData,
    payment_channel: Option<&common_enums::PaymentChannel>,
) -> Option<bool> {
    let is_card_payment = matches!(
        payment_method_data,
        PaymentMethodData::Card(_) | PaymentMethodData::CardWithOptionalCVC(_)
    );
    let is_moto_channel = matches!(
        payment_channel,
        Some(
            common_enums::PaymentChannel::MailOrder | common_enums::PaymentChannel::TelephoneOrder
        )
    );
    (is_card_payment && is_moto_channel).then_some(true)
}

fn create_stripe_line_items_data(
    l2_l3_data: &Option<Box<hyperswitch_domain_models::router_data::L2L3Data>>,
) -> Option<StripeLineItemsData> {
    l2_l3_data.as_ref().map(|data| {
        let customer_reference = data.get_customer_id().map(|id| id.get_string_repr().to_string());
        let order_reference = data.get_merchant_order_reference_id();

        let shipping_from_postal_code = data.get_shipping_origin_zip();
        let shipping_to_postal_code = data.get_shipping_zip();
        let shipping_amount = data.get_shipping_cost();

        let discount_amount = data.get_discount_amount();

        // Stripe requires tax to be either at order level OR line-item level, not both
        let (line_items, order_tax_amount) = data.get_order_details().map_or((None, data.get_order_tax_amount()), |order_details| {
            if order_details.is_empty() {
                (None, data.get_order_tax_amount())
            } else {
                let mut items_map = HashMap::new();
                let mut has_line_item_tax = false;

                for (index, order_item) in order_details.iter().enumerate() {
                    items_map.insert(
                        format!("amount_details[line_items][{}][product_name]", index),
                        order_item.product_name.clone(),
                    );
                    items_map.insert(
                        format!("amount_details[line_items][{}][unit_cost]", index),
                        order_item.amount.get_amount_as_i64().to_string(),
                    );
                    items_map.insert(
                        format!("amount_details[line_items][{}][quantity]", index),
                        order_item.quantity.to_string(),
                    );

                    if let Some(ref product_code) = order_item.product_id {
                        items_map.insert(
                            format!("amount_details[line_items][{}][product_code]", index),
                            product_code.clone(),
                        );
                    }

                    // Line-item level tax (mutually exclusive with order-level tax)
                    if let Some(tax_amount) = order_item.total_tax_amount {
                        has_line_item_tax = true;
                        items_map.insert(
                            format!("amount_details[line_items][{}][tax][total_tax_amount]", index),
                            tax_amount.get_amount_as_i64().to_string(),
                        );
                    }

                    if let Some(ref unit_of_measure) = order_item.unit_of_measure {
                        items_map.insert(
                            format!("amount_details[line_items][{}][unit_of_measure]", index),
                            unit_of_measure.clone(),
                        );
                    }

                    // Line-item level discount (mutually exclusive with order-level discount)
                    if let Some(line_discount) = order_item.unit_discount_amount {
                        items_map.insert(
                            format!("amount_details[line_items][{}][discount_amount]", index),
                            line_discount.get_amount_as_i64().to_string(),
                        );
                    }

                    if let Some(ref commodity_code) = order_item.commodity_code {
                        items_map.insert(
                            format!("amount_details[line_items][{}][payment_method_options][card][commodity_code]", index),
                            commodity_code.clone(),
                        );
                    }
                }

                let order_tax = if has_line_item_tax {
                    None
                } else {
                    data.get_order_tax_amount()
                };

                (Some(items_map), order_tax)
            }
        });

        StripeLineItemsData {
            customer_reference,
            order_reference,
            shipping_from_postal_code,
            shipping_to_postal_code,
            shipping_amount,
            order_tax_amount,
            discount_amount,
            line_items,
        }
    })
}

/// Shipping address of a PaymentIntent, sent only when it has the name and the first address line.
fn get_payment_intent_shipping_address(
    item: &PaymentsAuthorizeRouterData,
) -> Option<StripeShippingAddress> {
    item.get_optional_shipping_full_name()
        .zip(item.get_optional_shipping_line1())
        .map(|(name, line1)| StripeShippingAddress {
            city: item.get_optional_shipping_city(),
            country: item.get_optional_shipping_country(),
            line1: Some(line1),
            line2: item.get_optional_shipping_line2(),
            zip: item.get_optional_shipping_zip(),
            state: item.get_optional_shipping_state(),
            name: Some(name),
            phone: item.get_optional_shipping_phone_number(),
        })
}

fn is_klarna_payment(payment_method_data: &PaymentMethodData) -> bool {
    matches!(
        payment_method_data,
        PaymentMethodData::PayLater(PayLaterData::KlarnaRedirect { .. })
    )
}

/// Stripe `payment_method_types` for pay later data; `None` for every other payment method,
/// where Stripe falls back to `card`
fn get_pay_later_payment_method_type(
    payment_method_data: &PaymentMethodData,
) -> Result<Option<StripePaymentMethodType>, ConnectorError> {
    match payment_method_data {
        PaymentMethodData::PayLater(pay_later_data) => {
            StripePaymentMethodType::try_from(pay_later_data).map(Some)
        }
        _ => Ok(None),
    }
}

/// Whether the tokenization call creates a PaymentMethod (`pm_…`) via `/v1/payment_methods`.
/// Every other payment method is tokenized via `/v1/tokens`, which returns a legacy token
/// (`tok_…`) instead.
pub fn is_payment_methods_api_tokenization(
    split_payments: Option<&SplitPaymentsRequest>,
    payment_method_data: &PaymentMethodData,
) -> bool {
    matches!(
        (split_payments, payment_method_data),
        (
            Some(SplitPaymentsRequest::StripeSplitPayment(_)),
            PaymentMethodData::Card(_)
                | PaymentMethodData::CardWithOptionalCVC(_)
                | PaymentMethodData::CardDetailsForNetworkTransactionId(_)
                | PaymentMethodData::PayLater(PayLaterData::KlarnaRedirect { .. })
        )
    )
}

pub fn is_payment_method_tokenize_flow_required(data: &PaymentsAuthorizeRouterData) -> bool {
    data.request.is_stripe_split_payment()
        && (data.request.payment_method_data.is_card_payment()
            || is_klarna_payment(&data.request.payment_method_data)
            || data
                .request
                .mandate_id
                .as_ref()
                .map(|mandate_id| mandate_id.is_network_transaction_id_flow())
                .unwrap_or(false))
}

fn is_tokenized_ntid_flow(item: &PaymentsAuthorizeRouterData) -> bool {
    item.payment_method_token.is_some()
        && item.request.is_stripe_split_payment()
        && item
            .request
            .mandate_id
            .as_ref()
            .map(|mandate_id| mandate_id.is_network_transaction_id_flow())
            .unwrap_or(false)
}

/// Stripe rejects empty strings in the AFT fields, so a blank value is the same as none.
fn non_blank(value: Option<&Secret<String>>) -> Option<Secret<String>> {
    value
        .filter(|value| !value.peek().trim().is_empty())
        .cloned()
}

/// `+<country code><number>`. A number that is already international, or that comes without a
/// country code, is sent as it is.
fn get_stripe_sender_phone(phone: &PhoneDetails) -> Option<Secret<String>> {
    phone
        .number
        .as_ref()
        .map(|number| number.peek().trim())
        .filter(|number| !number.is_empty())
        .map(|number| {
            // `+44`, `44` and `0044` all mean the same country.
            let country_code = phone
                .country_code
                .as_deref()
                .map(|code| code.trim().trim_start_matches('+'))
                .map(|code| code.strip_prefix("00").unwrap_or(code))
                .filter(|code| !code.is_empty());
            Secret::new(match country_code {
                Some(code) if !number.starts_with('+') => format!("+{code}{number}"),
                _ => number.to_owned(),
            })
        })
}

/// Stripe runs AFTs on cards only, including the cards behind Apple Pay and Google Pay.
fn validate_account_funding_payment_method(
    item: &PaymentsAuthorizeRouterData,
) -> Result<(), error_stack::Report<ConnectorError>> {
    let is_supported = match &item.request.payment_method_data {
        PaymentMethodData::Card(_)
        | PaymentMethodData::CardWithOptionalCVC(_)
        | PaymentMethodData::CardDetailsForNetworkTransactionId(_)
        | PaymentMethodData::Wallet(WalletData::ApplePay(_) | WalletData::GooglePay(_)) => true,
        // A stored mandate doesn't say what it is, so its payment method type decides. Credit,
        // debit, Apple Pay and Google Pay are all `card` to Stripe.
        PaymentMethodData::MandatePayment => item
            .request
            .payment_method_type
            .or_else(|| {
                item.recurring_mandate_payment_data
                    .as_ref()
                    .and_then(|data| data.payment_method_type)
            })
            .map_or(
                item.payment_method == enums::PaymentMethod::Card,
                |payment_method_type| {
                    matches!(
                        StripePaymentMethodType::try_from(payment_method_type),
                        Ok(StripePaymentMethodType::Card)
                    )
                },
            ),
        _ => false,
    };
    if is_supported {
        Ok(())
    } else {
        Err(ConnectorError::NotSupported {
            message: "this payment method for an account funding transaction".to_string(),
            connector: "stripe".into(),
        }
        .into())
    }
}

fn get_stripe_account_reference(
    account: &payments::RecipientAccount,
) -> Result<Option<Secret<String>>, error_stack::Report<ConnectorError>> {
    use api_models::payments::{RecipientAccount, RecipientBankAccount};

    let account_reference = match account {
        RecipientAccount::BankAccount(bank_account) => match bank_account {
            RecipientBankAccount::Iban { iban } => iban.clone(),
            RecipientBankAccount::RoutingNumber { account_number, .. }
            | RecipientBankAccount::Bic { account_number, .. }
            | RecipientBankAccount::AccountNumber { account_number } => account_number.clone(),
            RecipientBankAccount::TruncatedPan { card_isin, last4 } => {
                get_truncated_card_reference(card_isin, last4)?
            }
        },
        // Stripe keeps this as a plain reference, so a full card number must never go in it.
        RecipientAccount::Card { .. } => Err(ConnectorError::NotSupported {
            message: "a card number as a recipient account identifier".to_string(),
            connector: "stripe".into(),
        })?,
        RecipientAccount::Wallet { wallet_id } => wallet_id.clone(),
        RecipientAccount::Email { email } => Secret::new(email.peek().to_string()),
        RecipientAccount::Phone { phone_number } => phone_number.clone(),
        RecipientAccount::SocialNetwork { social_network_id } => social_network_id.clone(),
    };
    Ok(non_blank(Some(&account_reference)))
}

/// A truncated card number is exactly the first 6 and the last 4 digits. Anything else could
/// put a full card number in `account_reference`, so it is refused, not trimmed.
fn get_truncated_card_reference(
    card_isin: &Secret<String>,
    last4: &Secret<String>,
) -> Result<Secret<String>, error_stack::Report<ConnectorError>> {
    let is_digits = |value: &str, length: usize| {
        value.len() == length && value.bytes().all(|byte| byte.is_ascii_digit())
    };
    if !is_digits(card_isin.peek(), 6) {
        Err(ConnectorError::InvalidDataFormat {
            field_name: "recipient_details.account.card_isin".into(),
        })?
    }
    if !is_digits(last4.peek(), 4) {
        Err(ConnectorError::InvalidDataFormat {
            field_name: "recipient_details.account.last4".into(),
        })?
    }
    Ok(Secret::new(format!("{}{}", card_isin.peek(), last4.peek())))
}

/// Builds the AFT fields, or `None` when the payment is not an AFT. Only the flag decides: core
/// fills `sender_details` from billing on ordinary payments too.
fn get_stripe_account_funding_data(
    item: &PaymentsAuthorizeRouterData,
) -> Result<Option<StripeAccountFundingData>, error_stack::Report<ConnectorError>> {
    if item.request.is_account_funded_transaction != Some(true) {
        return Ok(None);
    }
    validate_account_funding_payment_method(item)?;

    let sender = match item
        .request
        .sender_details
        .as_ref()
        .ok_or_else(missing_field_err("sender_details"))?
    {
        SenderDetails::Individual(individual) => individual,
        SenderDetails::Corporate(_) => Err(ConnectorError::NotSupported {
            message: "a company as the sender of an account funding transaction".to_string(),
            connector: "stripe".into(),
        })?,
    };
    let sender_address = sender.address.as_ref();
    let sender_date_of_birth = sender
        .date_of_birth
        .clone()
        .or_else(|| item.get_optional_customer_date_of_birth())
        .map(ExposeInterface::expose);

    let recipient = item
        .request
        .recipient_details
        .as_ref()
        .ok_or_else(missing_field_err("recipient_details"))?;
    let recipient_address = recipient.address.as_ref();
    let recipient_date_of_birth = recipient.date_of_birth.as_ref().map(PeekInterface::peek);

    Ok(Some(StripeAccountFundingData {
        transaction_type: StripeMoneyServicesTransactionType::AccountFunding,
        sender_given_name: non_blank(sender.first_name.as_ref())
            .ok_or_else(missing_field_err("sender_details.first_name"))?,
        sender_surname: non_blank(sender.last_name.as_ref())
            .ok_or_else(missing_field_err("sender_details.last_name"))?,
        sender_email: sender.email.clone(),
        sender_phone: sender.phone.as_ref().and_then(get_stripe_sender_phone),
        sender_address_line1: non_blank(sender_address.and_then(|a| a.line1.as_ref())),
        sender_address_line2: non_blank(sender_address.and_then(|a| a.line2.as_ref())),
        sender_address_city: non_blank(
            sender_address
                .and_then(|a| a.city.clone())
                .map(Secret::new)
                .as_ref(),
        ),
        sender_address_state: non_blank(sender_address.and_then(|a| a.state.as_ref())),
        sender_address_postal_code: non_blank(sender_address.and_then(|a| a.zip.as_ref())),
        sender_address_country: sender_address.and_then(|a| a.country),
        sender_date_of_birth_day: sender_date_of_birth.map(|date| Secret::new(date.day())),
        sender_date_of_birth_month: sender_date_of_birth
            .map(|date| Secret::new(date.month().into())),
        sender_date_of_birth_year: sender_date_of_birth.map(|date| Secret::new(date.year())),
        beneficiary_given_name: non_blank(recipient_address.and_then(|a| a.first_name.as_ref()))
            .ok_or_else(missing_field_err("recipient_details.address.first_name"))?,
        beneficiary_surname: non_blank(recipient_address.and_then(|a| a.last_name.as_ref()))
            .ok_or_else(missing_field_err("recipient_details.address.last_name"))?,
        beneficiary_email: recipient.email.clone(),
        beneficiary_phone: non_blank(recipient.phone_number.as_ref()),
        beneficiary_address_line1: non_blank(recipient_address.and_then(|a| a.line1.as_ref())),
        beneficiary_address_line2: non_blank(recipient_address.and_then(|a| a.line2.as_ref())),
        beneficiary_address_city: non_blank(
            recipient_address
                .and_then(|a| a.city.clone())
                .map(Secret::new)
                .as_ref(),
        ),
        beneficiary_address_state: non_blank(recipient_address.and_then(|a| a.state.as_ref())),
        beneficiary_address_postal_code: non_blank(recipient_address.and_then(|a| a.zip.as_ref())),
        beneficiary_address_country: recipient_address.and_then(|a| a.country),
        beneficiary_date_of_birth_day: recipient_date_of_birth.map(|date| Secret::new(date.day())),
        beneficiary_date_of_birth_month: recipient_date_of_birth
            .map(|date| Secret::new(date.month().into())),
        beneficiary_date_of_birth_year: recipient_date_of_birth
            .map(|date| Secret::new(date.year())),
        beneficiary_account_reference: recipient
            .account
            .as_ref()
            .map(get_stripe_account_reference)
            .transpose()?
            .flatten(),
        digital_asset_category: item
            .request
            .connector_intent_metadata
            .as_ref()
            .and_then(|metadata| metadata.stripe.as_ref())
            .and_then(|stripe| stripe.digital_asset_category),
    }))
}

/// An AFT always pins the PaymentIntent to cards. Without `payment_method_types`, the AFT API
/// version adds every payment method enabled on the Stripe account.
fn get_payment_intent_payment_method_types(
    payment_method_types: Option<StripePaymentMethodType>,
    account_funding: Option<&StripeAccountFundingData>,
) -> Option<StripePaymentMethodType> {
    match account_funding {
        Some(_) => Some(StripePaymentMethodType::Card),
        None => payment_method_types,
    }
}

impl TryFrom<(&PaymentsAuthorizeRouterData, MinorUnit)> for PaymentIntentRequest {
    type Error = error_stack::Report<ConnectorError>;
    fn try_from(data: (&PaymentsAuthorizeRouterData, MinorUnit)) -> Result<Self, Self::Error> {
        let item = data.0;

        let account_funding = get_stripe_account_funding_data(item)?;

        let mandate_metadata = item
            .request
            .mandate_id
            .as_ref()
            .and_then(|mandate_id| mandate_id.mandate_reference_id.as_ref())
            .and_then(|reference_id| match reference_id {
                mandates::MandateReferenceId::ConnectorMandateId(mandate_data) => {
                    Some(mandate_data.get_mandate_metadata())
                }
                _ => None,
            });

        let (transfer_account_id, charge_type, mandate_on_behalf_of) = if let Some(secret_value) =
            mandate_metadata.as_ref().and_then(|s| s.as_ref())
        {
            let json_value = secret_value.clone().expose();

            let parsed: Result<StripeSplitPaymentRequest, _> = serde_json::from_value(json_value);

            match parsed {
                Ok(data) => (
                    data.transfer_account_id,
                    data.charge_type,
                    data.on_behalf_of,
                ),
                Err(_) => (None, None, None),
            }
        } else {
            (None, None, None)
        };

        let payment_method_token = if is_payment_method_tokenize_flow_required(item) {
            match item.payment_method_token.clone() {
                Some(PaymentMethodToken::Token(secret)) => Some(secret),
                _ => None,
            }
        } else {
            None
        };

        let amount = data.1;
        let order_id = item.connector_request_reference_id.clone();

        let shipping_address = get_payment_intent_shipping_address(item);

        let billing_address = if payment_method_token.is_some() {
            None
        } else {
            Some(StripeBillingAddress {
                city: item.get_optional_billing_city(),
                country: item.get_optional_billing_country(),
                address_line1: item.get_optional_billing_line1(),
                address_line2: item.get_optional_billing_line2(),
                zip_code: item.get_optional_billing_zip(),
                state: item.get_optional_billing_state(),
                name: item.get_optional_billing_full_name(),
                email: item.get_optional_billing_email(),
                phone: item.get_optional_billing_phone_number(),
            })
        };

        let mut payment_method_options = None;

        let (
            mut payment_data,
            payment_method,
            billing_address,
            payment_method_types,
            setup_future_usage,
        ) = if payment_method_token.is_some() {
            let setup_future_usage = validate_and_get_setup_future_usage(
                item.request.setup_future_usage,
                item.request.payment_method_type,
            )?;

            if is_tokenized_ntid_flow(item) {
                payment_method_options = Some(StripePaymentMethodOptions::Card {
                    mandate_options: None,
                    network_transaction_id: None,
                    mit_exemption: item
                        .request
                        .get_network_mandate_id_from_network_transaction_id_flow()
                        .map(|network_mandate_id| MitExemption {
                            network_transaction_id: Secret::new(network_mandate_id),
                        }),
                })
            };

            // Stripe defaults payment_method_types to card, so a tokenized pay later payment
            // method needs its type on the PaymentIntent
            let payment_method_types =
                get_pay_later_payment_method_type(&item.request.payment_method_data)?;

            (
                None,
                None,
                StripeBillingAddress::default(),
                payment_method_types,
                setup_future_usage,
            )
        } else {
            match item
                .request
                .mandate_id
                .clone()
                .and_then(|mandate_ids| mandate_ids.mandate_reference_id)
            {
                Some(mandates::MandateReferenceId::ConnectorMandateId(connector_mandate_ids)) => (
                    None,
                    connector_mandate_ids.get_connector_mandate_id(),
                    StripeBillingAddress::default(),
                    get_payment_method_type_for_saved_payment_method_payment(item)?,
                    None,
                ),
                Some(mandates::MandateReferenceId::NetworkMandateId(network_transaction_id)) => {
                    payment_method_options = Some(StripePaymentMethodOptions::Card {
                        mandate_options: None,
                        network_transaction_id: None,
                        mit_exemption: Some(MitExemption {
                            network_transaction_id: Secret::new(
                                network_transaction_id.network_transaction_id.clone(),
                            ),
                        }),
                    });

                    let payment_data = match item.request.payment_method_data {
                        PaymentMethodData::CardDetailsForNetworkTransactionId(
                            ref card_details_for_network_transaction_id,
                        ) => StripePaymentMethodData::Card(StripeCardData {
                            payment_method_data_type: StripePaymentMethodType::Card,
                            payment_method_data_card_number:
                                card_details_for_network_transaction_id.card_number.clone(),
                            payment_method_data_card_exp_month:
                                card_details_for_network_transaction_id
                                    .card_exp_month
                                    .clone(),
                            payment_method_data_card_exp_year:
                                card_details_for_network_transaction_id
                                    .card_exp_year
                                    .clone(),
                            payment_method_data_card_cvc: None,
                            payment_method_auth_type: None,
                            payment_method_data_card_preferred_network:
                                card_details_for_network_transaction_id
                                    .card_network
                                    .clone()
                                    .and_then(get_stripe_card_network),
                            request_incremental_authorization: None,
                            request_extended_authorization: None,
                            request_overcapture: None,
                        }),
                        PaymentMethodData::CardRedirect(_)
                        | PaymentMethodData::Wallet(_)
                        | PaymentMethodData::PayLater(_)
                        | PaymentMethodData::BankRedirect(_)
                        | PaymentMethodData::BankDebit(_)
                        | PaymentMethodData::BankTransfer(_)
                        | PaymentMethodData::Crypto(_)
                        | PaymentMethodData::MandatePayment
                        | PaymentMethodData::Reward
                        | PaymentMethodData::ExternalVaultProxy(_)
                        | PaymentMethodData::RealTimePayment(_)
                        | PaymentMethodData::MobilePayment(_)
                        | PaymentMethodData::Upi(_)
                        | PaymentMethodData::Voucher(_)
                        | PaymentMethodData::GiftCard(_)
                        | PaymentMethodData::OpenBanking(_)
                        | PaymentMethodData::CardToken(_)
                        | PaymentMethodData::NetworkToken(_)
                        | PaymentMethodData::Card(_)
                        | PaymentMethodData::CardWithOptionalCVC(_)
                        | PaymentMethodData::CardWithNetworkTokenDetails(_)
                        | PaymentMethodData::CardWithLimitedDetails(_)
                        | PaymentMethodData::DecryptedWalletTokenDetailsForNetworkTransactionId(
                            _,
                        )
                        | PaymentMethodData::NetworkTokenDetailsForNetworkTransactionId(_) => {
                            Err(ConnectorError::NotSupported {
                                message: "Network tokenization for payment method".to_string(),
                                connector: "Stripe".into(),
                            })?
                        }
                    };

                    (
                        Some(payment_data),
                        None,
                        StripeBillingAddress::default(),
                        None,
                        None,
                    )
                }
                Some(mandates::MandateReferenceId::NetworkTokenWithNTI(_)) | None => {
                    let (payment_method_data, payment_method_type, billing_address) =
                        create_stripe_payment_method(
                            &item.request.payment_method_data,
                            PaymentRequestDetails {
                                auth_type : item.auth_type,
                                payment_method_token: item.payment_method_token.clone(),
                                is_customer_initiated_mandate_payment: Some(
                                PaymentsAuthorizeRequestData::is_customer_initiated_mandate_payment(
                                    &item.request,
                                ),
                            ),
                            billing_address: billing_address.ok_or_else(|| {
                                ConnectorError::MissingRequiredField {
                                    field_name: "billing_address".into(),
                                }
                            })?,
                            request_incremental_authorization: item.request.request_incremental_authorization,
                            request_extended_authorization: item.request.request_extended_authorization,
                            request_overcapture: item.request
                                .enable_overcapture
                                .and_then(get_stripe_overcapture_request),
                }
            , item.request.authentication_data.clone()
            )?;

                    validate_shipping_address_against_payment_method(
                        &shipping_address,
                        payment_method_type.as_ref(),
                    )?;

                    let setup_future_usage = validate_and_get_setup_future_usage(
                        item.request.setup_future_usage,
                        item.request.payment_method_type,
                    )?;

                    (
                        Some(payment_method_data),
                        None,
                        billing_address,
                        payment_method_type,
                        setup_future_usage,
                    )
                }
                Some(mandates::MandateReferenceId::CardWithLimitedData(_)) => {
                    Err(ConnectorError::NotSupported {
                        message: "Card Only MIT for payment method".to_string(),
                        connector: "Stripe".into(),
                    })?
                }
            }
        };

        if payment_method_token.is_none() {
            payment_data = match item.request.payment_method_data {
                PaymentMethodData::Wallet(WalletData::ApplePay(_)) => {
                    let payment_method_token = item
                        .payment_method_token
                        .to_owned()
                        .get_required_value("payment_token")
                        .change_context(ConnectorError::InvalidWalletToken {
                            wallet_name: "Apple Pay".to_string(),
                        })?;

                    match payment_method_token {
                        PaymentMethodToken::Token(payment_method_token) => {
                            Some(StripePaymentMethodData::Wallet(
                                StripeWallet::ApplepayPayment(ApplepayPayment {
                                    token: payment_method_token,
                                    payment_method_types: StripePaymentMethodType::Card,
                                }),
                            ))
                        }
                        // Payment is not made via a single-use token, send the decrypted token directly
                        PaymentMethodToken::ApplePayDecrypt(decrypt_data) => {
                            Some(StripePaymentMethodData::Wallet(
                                StripeWallet::WalletNetworkTokenPayment(Box::new(
                                    StripeWalletNetworkTokenPayment::from(decrypt_data.as_ref()),
                                )),
                            ))
                        }
                        PaymentMethodToken::PazeDecrypt(_) => {
                            Err(crate::unimplemented_payment_method!("Paze", "Stripe"))?
                        }
                        PaymentMethodToken::GooglePayDecrypt(_) => {
                            Err(crate::unimplemented_payment_method!("Google Pay", "Stripe"))?
                        }
                    }
                }
                // Payment is not made via a single-use token, send the decrypted token directly
                PaymentMethodData::Wallet(WalletData::GooglePay(_)) => {
                    get_wallet_network_token_payment_data(
                        &item.request.payment_method_data,
                        item.payment_method_token.as_ref(),
                        account_funding.is_some(),
                    )?
                    .or(payment_data)
                }
                _ => payment_data,
            }
        } else {
            payment_data = None
        };

        let setup_mandate_details = item
            .request
            .setup_mandate_details
            .as_ref()
            .and_then(|mandate_details| mandate_details.customer_acceptance.as_ref())
            .map(StripeMandateRequest::try_from)
            .transpose()?
            .or_else(|| {
                get_off_session_mandate_details(
                    payment_method_types,
                    setup_future_usage,
                    item.request.customer_acceptance.as_ref(),
                )
            })
            .or_else(|| {
                //stripe requires us to send mandate_data while making recurring payment through saved bank debit
                if payment_method.is_some() {
                    //check if payment is done through saved payment method
                    match &payment_method_types {
                        //check if payment method is bank debit
                        Some(
                            StripePaymentMethodType::Ach
                            | StripePaymentMethodType::Sepa
                            | StripePaymentMethodType::Becs
                            | StripePaymentMethodType::Bacs,
                        ) => Some(StripeMandateRequest {
                            mandate_type: StripeMandateType::Offline,
                        }),
                        _ => None,
                    }
                } else {
                    None
                }
            });

        let meta_data =
            get_transaction_metadata(item.request.metadata.clone().map(Into::into), order_id);

        // We pass browser_info only when payment_data exists.
        // Hence, we're pass Null during recurring payments as payment_method_data[type] is not passed
        let browser_info = if payment_data.is_some() && payment_method_token.is_none() {
            item.request
                .browser_info
                .clone()
                .map(StripeBrowserInformation::from)
        } else {
            None
        };

        let charges = match &item.request.split_payments {
            Some(SplitPaymentsRequest::StripeSplitPayment(stripe_split_payment)) => {
                match &stripe_split_payment.charge_type {
                    PaymentChargeType::Stripe(charge_type) => match charge_type {
                        StripeChargeType::Direct => Some(IntentCharges {
                            application_fee_amount: stripe_split_payment.application_fees,
                            destination_account_id: None,
                        }),
                        StripeChargeType::Destination => Some(IntentCharges {
                            application_fee_amount: stripe_split_payment.application_fees,
                            destination_account_id: Some(
                                stripe_split_payment.transfer_account_id.clone(),
                            ),
                        }),
                    },
                }
            }
            Some(SplitPaymentsRequest::AdyenSplitPayment(_))
            | Some(SplitPaymentsRequest::XenditSplitPayment(_))
            | Some(SplitPaymentsRequest::PayloadSplitPayment(_))
            | None => match charge_type {
                Some(PaymentChargeType::Stripe(StripeChargeType::Direct)) => Some(IntentCharges {
                    application_fee_amount: None, // default to 0 if None
                    destination_account_id: None,
                }),
                Some(PaymentChargeType::Stripe(StripeChargeType::Destination)) => {
                    Some(IntentCharges {
                        application_fee_amount: None,
                        destination_account_id: transfer_account_id,
                    })
                }
                _ => None,
            },
        };

        // on_behalf_of is only supported for destination charges, not direct charges
        let on_behalf_of = match &item.request.split_payments {
            Some(SplitPaymentsRequest::StripeSplitPayment(stripe_split_payment)) => {
                match &stripe_split_payment.charge_type {
                    PaymentChargeType::Stripe(StripeChargeType::Destination) => {
                        stripe_split_payment.on_behalf_of.clone()
                    }
                    _ => None,
                }
            }
            _ => match charge_type {
                Some(PaymentChargeType::Stripe(StripeChargeType::Destination)) => {
                    mandate_on_behalf_of
                }
                _ => None,
            },
        };

        let pm = match (payment_method, payment_method_token.clone()) {
            (Some(method), _) => Some(Secret::new(method)),
            (None, Some(token)) => Some(token),
            (None, None) => None,
        };

        let is_mit_payment = item.request.mandate_id.is_some()
            || matches!(
                item.request.payment_method_data,
                PaymentMethodData::MandatePayment
            );
        let error_on_requires_action = item
            .request
            .connector_intent_metadata
            .as_ref()
            .and_then(|connector_metadata| connector_metadata.stripe.as_ref())
            .and_then(|stripe_metadata| stripe_metadata.error_on_requires_action);

        let is_moto = get_stripe_moto_flag(
            &item.request.payment_method_data,
            item.request.payment_channel.as_ref(),
        );

        Ok(Self {
            amount,                                      //hopefully we don't loose some cents here
            currency: item.request.currency.to_string(), //we need to copy the value and not transfer ownership
            statement_descriptor_suffix: item
                .request
                .billing_descriptor
                .as_ref()
                .and_then(|descriptor| descriptor.statement_descriptor_suffix.clone()),
            statement_descriptor: item
                .request
                .billing_descriptor
                .as_ref()
                .and_then(|descriptor| descriptor.statement_descriptor.clone()),
            meta_data,
            return_url: item
                .request
                .router_return_url
                .clone()
                .unwrap_or_else(|| "https://juspay.in/".to_string().into()),
            confirm: true, // Stripe requires confirm to be true if return URL is present
            description: item.description.clone(),
            shipping: shipping_address,
            billing: billing_address,
            capture_method: StripeCaptureMethod::from(item.request.capture_method),
            payment_data,
            payment_method_options,
            payment_method: pm,
            customer: item.connector_customer.clone().map(Secret::new),
            setup_mandate_details,
            off_session: item.request.off_session,
            // Only meaningful for MIT (merchant-initiated) payments: no customer is present to
            // complete additional authentication, so fail outright instead of coming back as
            // `requires_action`.
            error_on_requires_action: is_mit_payment.then_some(error_on_requires_action).flatten(),
            setup_future_usage: match (
                item.request.split_payments.as_ref(),
                setup_future_usage,
                item.request.customer_acceptance.as_ref(),
                is_moto,
            ) {
                (_, Some(enums::FutureUsage::OnSession), _, Some(true)) => None,
                (Some(_), Some(usage), Some(_), _) => Some(usage),
                _ => setup_future_usage,
            },

            payment_method_types: get_payment_intent_payment_method_types(
                payment_method_types,
                account_funding.as_ref(),
            ),
            expand: Some(ExpandableObjects::LatestCharge),
            browser_info,
            charges,
            moto: is_moto,
            on_behalf_of,
            line_items: create_stripe_line_items_data(&item.l2_l3_data),
            account_funding,
        })
    }
}

fn get_stripe_overcapture_request(
    enable_overcapture: primitive_wrappers::EnableOvercaptureBool,
) -> Option<StripeRequestOvercaptureBool> {
    match enable_overcapture.deref() {
        true => Some(StripeRequestOvercaptureBool::IfAvailable),
        false => None,
    }
}

fn get_payment_method_type_for_saved_payment_method_payment(
    item: &PaymentsAuthorizeRouterData,
) -> Result<Option<StripePaymentMethodType>, error_stack::Report<ConnectorError>> {
    if item.payment_method == api_enums::PaymentMethod::Card {
        Ok(Some(StripePaymentMethodType::Card)) //stripe takes ["Card"] as default
    } else {
        let stripe_payment_method_type = match item.recurring_mandate_payment_data.clone() {
            Some(recurring_payment_method_data) => {
                match recurring_payment_method_data.payment_method_type {
                    Some(payment_method_type) => {
                        StripePaymentMethodType::try_from(payment_method_type)
                    }
                    None => Err(ConnectorError::MissingRequiredField {
                        field_name: "payment_method_type".into(),
                    }
                    .into()),
                }
            }
            None => Err(ConnectorError::MissingRequiredField {
                field_name: "recurring_mandate_payment_data".into(),
            }
            .into()),
        }?;
        match stripe_payment_method_type {
            //Stripe converts Ideal, Bancontact & Sofort Bank redirect methods to Sepa direct debit and attaches to the customer for future usage
            StripePaymentMethodType::Ideal
            | StripePaymentMethodType::Bancontact
            | StripePaymentMethodType::Sofort => Ok(Some(StripePaymentMethodType::Sepa)),
            _ => Ok(Some(stripe_payment_method_type)),
        }
    }
}

impl From<BrowserInformation> for StripeBrowserInformation {
    fn from(item: BrowserInformation) -> Self {
        Self {
            ip_address: item.ip_address.map(|ip| Secret::new(ip.to_string())),
            user_agent: item.user_agent,
        }
    }
}

/// Validates the fields Stripe mandates for setting up a payment method for future use.
fn validate_setup_mandate_payment_method(
    item: &SetupMandateRouterData,
) -> Result<(), error_stack::Report<ConnectorError>> {
    match &item.request.payment_method_data {
        // Klarna SetupIntents redirect the customer, so Stripe rejects them without a return_url
        PaymentMethodData::PayLater(PayLaterData::KlarnaRedirect { .. }) => {
            if item.request.router_return_url.is_none() {
                Err(ConnectorError::MissingRequiredField {
                    field_name: "return_url".into(),
                })?
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// `payment_method` and `payment_method_data[...]` fields of a SetupIntent; only one is set
struct SetupIntentPaymentMethodDetails {
    payment_method: Option<Secret<String>>,
    payment_data: Option<StripePaymentMethodData>,
}

impl TryFrom<(&SetupMandateRouterData, StripePaymentMethodType)>
    for SetupIntentPaymentMethodDetails
{
    type Error = error_stack::Report<ConnectorError>;
    fn try_from(
        (item, pm_type): (&SetupMandateRouterData, StripePaymentMethodType),
    ) -> Result<Self, Self::Error> {
        match &item.payment_method_token {
            Some(PaymentMethodToken::Token(payment_method_id))
                if is_payment_methods_api_tokenization(
                    item.request.split_payments.as_ref(),
                    &item.request.payment_method_data,
                ) =>
            {
                Ok(Self {
                    payment_method: Some(payment_method_id.clone()),
                    payment_data: None,
                })
            }
            // Setup mandate is not made via a single-use token, send the decrypted wallet token directly
            _ => {
                let payment_data = match get_wallet_network_token_payment_data(
                    &item.request.payment_method_data,
                    item.payment_method_token.as_ref(),
                    false,
                )? {
                    Some(network_token_payment_data) => network_token_payment_data,
                    None => StripePaymentMethodData::try_from((item, item.auth_type, pm_type))?,
                };
                Ok(Self {
                    payment_method: None,
                    payment_data: Some(payment_data),
                })
            }
        }
    }
}

impl From<&SetupMandateRouterData> for StripeBillingAddress {
    fn from(item: &SetupMandateRouterData) -> Self {
        Self {
            city: item.get_optional_billing_city(),
            country: item.get_optional_billing_country(),
            address_line1: item.get_optional_billing_line1(),
            address_line2: item.get_optional_billing_line2(),
            zip_code: item.get_optional_billing_zip(),
            state: item.get_optional_billing_state(),
            name: item.get_optional_billing_full_name(),
            email: item.get_optional_billing_email(),
            phone: item.get_optional_billing_phone_number(),
        }
    }
}

/// Billing details sent inline with the payment method data of a SetupIntent
fn get_setup_intent_billing_address(
    item: &SetupMandateRouterData,
    payment_data: Option<&StripePaymentMethodData>,
) -> Option<StripeBillingAddress> {
    match payment_data {
        // A tokenized payment method already holds its billing details
        None => None,
        // Multibanco already carries `payment_method_data[billing_details][email]`
        Some(StripePaymentMethodData::BankTransfer(
            StripeBankTransferData::MultibancoBankTransfers(_),
        )) => None,
        Some(_) => Some(StripeBillingAddress::from(item)),
    }
}

/// Browser info is sent as `payment_method_data[ip]` and `payment_method_data[user_agent]`, so it
/// goes only with inline payment method data. Next to a tokenized `payment_method` Stripe rejects
/// it for the missing `payment_method_data[type]`; the payment method already carries the ip and
/// user agent from the tokenization call
fn get_setup_intent_browser_info(
    item: &SetupMandateRouterData,
    payment_data: Option<&StripePaymentMethodData>,
) -> Option<StripeBrowserInformation> {
    payment_data
        .and(item.request.browser_info.clone())
        .map(StripeBrowserInformation::from)
}

/// Customer acceptance sent so Stripe creates the mandate along with the SetupIntent. It is sent
/// only when complete, so an incomplete acceptance doesn't fail the setup mandate; Stripe doesn't
/// require it to set up a payment method
fn get_setup_intent_mandate_details(item: &SetupMandateRouterData) -> Option<StripeMandateRequest> {
    item.request
        .customer_acceptance
        .as_ref()
        .and_then(StripeMandateRequest::from_complete_customer_acceptance)
}

/// Currency of the future payments, required by Stripe for Klarna SetupIntents
fn get_setup_intent_klarna_currency(
    item: &SetupMandateRouterData,
    pm_type: StripePaymentMethodType,
) -> Option<enums::Currency> {
    match pm_type {
        StripePaymentMethodType::Klarna => Some(item.request.currency),
        _ => None,
    }
}

/// `payment_method_types` of a SetupIntent
impl TryFrom<&SetupMandateRouterData> for StripePaymentMethodType {
    type Error = error_stack::Report<ConnectorError>;
    fn try_from(item: &SetupMandateRouterData) -> Result<Self, Self::Error> {
        // Stripe takes `card` for every other mandate payment method (cards, wallets)
        Ok(
            get_pay_later_payment_method_type(&item.request.payment_method_data)?
                .unwrap_or(Self::Card),
        )
    }
}

impl TryFrom<&SetupMandateRouterData> for SetupIntentRequest {
    type Error = error_stack::Report<ConnectorError>;
    fn try_from(item: &SetupMandateRouterData) -> Result<Self, Self::Error> {
        validate_setup_mandate_payment_method(item)?;

        let pm_type = StripePaymentMethodType::try_from(item)?;

        let SetupIntentPaymentMethodDetails {
            payment_method,
            payment_data,
        } = SetupIntentPaymentMethodDetails::try_from((item, pm_type))?;

        let meta_data = Some(get_transaction_metadata(
            item.request.metadata.clone(),
            item.connector_request_reference_id.clone(),
        ));

        let browser_info = get_setup_intent_browser_info(item, payment_data.as_ref());

        let is_moto = get_stripe_moto_flag(
            &item.request.payment_method_data,
            item.request.payment_channel.as_ref(),
        );

        let setup_future_usage = match (item.request.setup_future_usage, is_moto) {
            (Some(enums::FutureUsage::OnSession), Some(true)) => None,
            _ => item.request.setup_future_usage,
        };

        let on_behalf_of = match &item.request.split_payments {
            Some(SplitPaymentsRequest::StripeSplitPayment(stripe_split_payment)) => {
                match &stripe_split_payment.charge_type {
                    PaymentChargeType::Stripe(StripeChargeType::Destination) => {
                        stripe_split_payment.on_behalf_of.clone()
                    }
                    _ => None,
                }
            }
            _ => None,
        };

        let billing = get_setup_intent_billing_address(item, payment_data.as_ref());
        let setup_mandate_details = get_setup_intent_mandate_details(item);
        let klarna_currency = get_setup_intent_klarna_currency(item, pm_type);

        Ok(Self {
            confirm: true,
            payment_method,
            payment_data,
            return_url: item.request.router_return_url.clone(),
            off_session: item.request.off_session,
            usage: setup_future_usage,
            payment_method_options: None,
            customer: item.connector_customer.to_owned().map(Secret::new),
            meta_data,
            payment_method_types: Some(pm_type),
            expand: Some(ExpandableObjects::LatestAttempt),
            browser_info,
            moto: is_moto,
            on_behalf_of,
            billing,
            setup_mandate_details,
            klarna_currency,
        })
    }
}

impl TryFrom<&TokenizationRouterData> for TokenRequest {
    type Error = error_stack::Report<ConnectorError>;
    fn try_from(item: &TokenizationRouterData) -> Result<Self, Self::Error> {
        let billing_address = StripeBillingAddressCardToken {
            name: item.get_optional_billing_full_name(),
            email: item.get_optional_billing_email(),
            phone: item.get_optional_billing_phone_number(),
            address_line1: item.get_optional_billing_line1(),
            address_line2: item.get_optional_billing_line2(),
            city: item.get_optional_billing_city(),
            state: item.get_optional_billing_state(),
            zip_code: item.get_optional_billing_zip(),
            country: item.get_optional_billing_country(),
        };

        // Card flow for tokenization is handled separately because of API contact difference
        let request_payment_data = match &item.request.payment_method_data {
            PaymentMethodData::Card(card_details) => StripePaymentMethodData::CardToken(
                StripeCardToken::from((StripeCardDetails::from(card_details), billing_address)),
            ),
            PaymentMethodData::CardWithOptionalCVC(card_details) => {
                StripePaymentMethodData::CardToken(StripeCardToken::from((
                    StripeCardDetails::from(card_details),
                    billing_address,
                )))
            }
            PaymentMethodData::CardDetailsForNetworkTransactionId(card_details) => {
                StripePaymentMethodData::get_stripe_ntid_card_token_data(
                    card_details,
                    billing_address,
                )?
            }
            PaymentMethodData::PayLater(PayLaterData::KlarnaRedirect { .. }) => {
                StripePaymentMethodData::KlarnaToken(StripeKlarnaToken {
                    payment_method_type: StripePaymentMethodType::Klarna,
                    billing: billing_address,
                })
            }
            _ => {
                create_stripe_payment_method(
                    &item.request.payment_method_data,
                    PaymentRequestDetails {
                        auth_type: item.auth_type,
                        payment_method_token: item.payment_method_token.clone(),
                        is_customer_initiated_mandate_payment: None,
                        billing_address: StripeBillingAddress::default(),
                        request_incremental_authorization: false,
                        request_extended_authorization: None,
                        request_overcapture: None,
                    },
                    None,
                )?
                .0
            }
        };

        Ok(Self {
            token_data: request_payment_data,
            ip: item.request.get_optional_ip_address(),
            user_agent: item.request.get_optional_user_agent(),
        })
    }
}

impl TryFrom<&ConnectorCustomerRouterData> for CustomerRequest {
    type Error = error_stack::Report<ConnectorError>;
    fn try_from(item: &ConnectorCustomerRouterData) -> Result<Self, Self::Error> {
        Ok(Self {
            description: item.request.description.to_owned(),
            email: item.request.email.to_owned(),
            phone: item.request.phone.to_owned(),
            name: item.request.name.to_owned(),
            source: item.request.preprocessing_id.to_owned().map(Secret::new),
        })
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct StripeSplitPaymentRequest {
    pub charge_type: Option<PaymentChargeType>,
    pub application_fees: Option<MinorUnit>,
    pub transfer_account_id: Option<String>,
    pub on_behalf_of: Option<String>,
}

pub fn get_stripe_compatible_connect_account_header(
    request: &PaymentsAuthorizeRouterData,
) -> Result<Option<String>, error_stack::Report<ConnectorError>> {
    let cit_metadata = request
        .request
        .mandate_id
        .as_ref()
        .and_then(|mandate_id| mandate_id.mandate_reference_id.as_ref())
        .and_then(|reference_id| match reference_id {
            mandates::MandateReferenceId::ConnectorMandateId(mandate_data) => {
                mandate_data.get_mandate_metadata()
            }
            _ => None,
        })
        .and_then(|secret_value| {
            let json_value = secret_value.clone().expose();
            match serde_json::from_value::<StripeSplitPaymentRequest>(json_value.clone()) {
                Ok(val) => Some(val),
                Err(err) => {
                    router_env::logger::info!(
                        "STRIPE: Picking stripe splitpayment from metadata {:?}",
                        err
                    );
                    None
                }
            }
        });

    let split_payment_new = request.request.split_payments.clone();

    let transfer_id = match (cit_metadata, split_payment_new) {
        // MIT Payments where split payment request is passed
        (
            Some(cit_metadata),
            Some(SplitPaymentsRequest::StripeSplitPayment(split_payment_object)),
        ) => {
            if cit_metadata.charge_type != Some(split_payment_object.charge_type.clone())
                || cit_metadata.transfer_account_id
                    != Some(split_payment_object.transfer_account_id.clone())
                || cit_metadata.on_behalf_of != split_payment_object.on_behalf_of.clone()
            {
                let mismatched_fields = ["transfer_account_id", "charge_type", "on_behalf_of"];

                let field_str = mismatched_fields.join(", ");
                return Err(error_stack::Report::from(
                    ConnectorError::MandatePaymentDataMismatch { fields: field_str },
                ));
            }
            if split_payment_object.charge_type
                == PaymentChargeType::Stripe(StripeChargeType::Direct)
            {
                Some(split_payment_object.transfer_account_id.clone())
            } else {
                None
            }
        }

        // Only MIT : when no split payments is provided, uses previous transfer_account_id
        (Some(cit), _) => {
            if cit.charge_type == Some(PaymentChargeType::Stripe(StripeChargeType::Direct)) {
                cit.transfer_account_id.clone()
            } else {
                None
            }
        }

        // CIT payments
        (None, Some(SplitPaymentsRequest::StripeSplitPayment(split_payment_object))) => {
            if split_payment_object.charge_type
                == PaymentChargeType::Stripe(StripeChargeType::Direct)
            {
                Some(split_payment_object.transfer_account_id.clone())
            } else {
                None
            }
        }
        // cit or mit
        (None, _) => None,
    };

    Ok(transfer_id)
}

#[derive(Debug, Serialize)]
pub struct StripeIncrementalAuthRequest {
    pub amount: MinorUnit,
}

#[derive(Clone, Default, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StripePaymentStatus {
    Succeeded,
    Failed,
    #[default]
    Processing,
    #[serde(rename = "requires_action")]
    RequiresCustomerAction,
    #[serde(rename = "requires_payment_method")]
    RequiresPaymentMethod,
    RequiresConfirmation,
    Canceled,
    RequiresCapture,
    Chargeable,
    Consumed,
    Pending,
    #[serde(other)]
    Unknown,
}

pub fn get_stripe_payment_status(
    stripe_status: StripePaymentStatus,
    prev_status: AttemptStatus,
) -> AttemptStatus {
    match stripe_status {
        StripePaymentStatus::Succeeded => AttemptStatus::Charged,
        StripePaymentStatus::Failed => AttemptStatus::Failure,
        StripePaymentStatus::Processing => AttemptStatus::Authorizing,
        StripePaymentStatus::RequiresCustomerAction => AttemptStatus::AuthenticationPending,
        // Make the payment attempt status as failed
        StripePaymentStatus::RequiresPaymentMethod => AttemptStatus::Failure,
        StripePaymentStatus::RequiresConfirmation => AttemptStatus::ConfirmationAwaited,
        StripePaymentStatus::Canceled => AttemptStatus::Voided,
        StripePaymentStatus::RequiresCapture => AttemptStatus::Authorized,
        StripePaymentStatus::Chargeable => AttemptStatus::Authorizing,
        StripePaymentStatus::Consumed => AttemptStatus::Authorizing,
        StripePaymentStatus::Pending => AttemptStatus::Pending,
        StripePaymentStatus::Unknown => {
            router_env::logger::warn!(
                "Unknown stripe payment status received; retaining previous status {:?}",
                prev_status
            );
            prev_status
        }
    }
}

#[derive(Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
pub struct PaymentIntentResponse {
    pub id: String,
    pub object: Option<String>,
    pub amount: MinorUnit,
    #[serde(default, deserialize_with = "deserialize_zero_minor_amount_as_none")]
    // stripe gives amount_captured as 0 for payment intents instead of null
    pub amount_received: Option<MinorUnit>,
    pub amount_capturable: Option<MinorUnit>,
    pub currency: String,
    pub status: StripePaymentStatus,
    pub client_secret: Option<Secret<String>>,
    #[serde(default, with = "common_utils::custom_serde::timestamp::option")]
    pub created: Option<PrimitiveDateTime>,
    pub customer: Option<Secret<String>>,
    pub payment_method: Option<Secret<String>>,
    pub description: Option<String>,
    pub statement_descriptor: Option<String>,
    pub statement_descriptor_suffix: Option<String>,
    pub metadata: Option<StripeMetadata>,
    pub next_action: Option<StripeNextActionResponse>,
    pub payment_method_options: Option<StripePaymentMethodOptions>,
    pub last_payment_error: Option<ErrorDetails>,
    pub latest_attempt: Option<LatestAttempt>, //need a merchant to test this
    pub latest_charge: Option<StripeChargeEnum>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
pub struct StripeSourceResponse {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ach_credit_transfer: Option<AchCreditTransferResponse>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub multibanco: Option<MultibancoCreditTansferResponse>,
    pub receiver: AchReceiverDetails,
    pub status: StripePaymentStatus,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
pub struct AchCreditTransferResponse {
    pub account_number: Secret<String>,
    pub bank_name: Secret<String>,
    pub routing_number: Secret<String>,
    pub swift_code: Secret<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
pub struct MultibancoCreditTansferResponse {
    pub reference: Secret<String>,
    pub entity: Secret<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
pub struct AchReceiverDetails {
    pub amount_received: MinorUnit,
    pub amount_charged: MinorUnit,
}

#[serde_with::skip_serializing_none]
#[derive(Clone, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
pub struct SepaAndBacsBankTransferInstructions {
    pub bacs_bank_instructions: Option<BacsFinancialDetails>,
    pub sepa_bank_instructions: Option<SepaFinancialDetails>,
    pub receiver: SepaAndBacsReceiver,
}

#[serde_with::skip_serializing_none]
#[derive(Clone, Debug, Serialize)]
pub struct QrCodeNextInstructions {
    pub image_data_url: Url,
    pub display_to_timestamp: Option<i64>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
pub struct SepaAndBacsReceiver {
    pub amount_received: MinorUnit,
    pub amount_remaining: MinorUnit,
}

#[derive(Debug, Default, Eq, PartialEq, Deserialize)]
pub struct PaymentSyncResponse {
    #[serde(flatten)]
    pub intent_fields: PaymentIntentResponse,
    pub last_payment_error: Option<ErrorDetails>,
}

impl Deref for PaymentSyncResponse {
    type Target = PaymentIntentResponse;

    fn deref(&self) -> &Self::Target {
        &self.intent_fields
    }
}

#[derive(Deserialize, Debug, Serialize)]
pub struct PaymentIntentSyncResponse {
    #[serde(flatten)]
    payment_intent_fields: PaymentIntentResponse,
    pub latest_charge: Option<StripeChargeEnum>,
}

#[derive(Debug, Eq, PartialEq, Deserialize, Clone, Serialize)]
#[serde(untagged)]
pub enum StripeChargeEnum {
    ChargeId(String),
    ChargeObject(Box<StripeCharge>),
}

impl StripeChargeEnum {
    pub fn get_overcapture_status(&self) -> Option<primitive_wrappers::OvercaptureEnabledBool> {
        match self {
            Self::ChargeObject(charge_object) => charge_object
                .payment_method_details
                .as_ref()
                .and_then(|payment_method_details| match payment_method_details {
                    StripePaymentMethodDetailsResponse::Card { card } => card
                        .overcapture
                        .as_ref()
                        .and_then(|overcapture| match overcapture.status {
                            Some(StripeOvercaptureStatus::Available) => {
                                Some(primitive_wrappers::OvercaptureEnabledBool::new(true))
                            }
                            Some(StripeOvercaptureStatus::Unavailable) => {
                                Some(primitive_wrappers::OvercaptureEnabledBool::new(false))
                            }
                            Some(StripeOvercaptureStatus::Unknown) | None => None,
                        }),
                    _ => None,
                }),
            _ => None,
        }
    }

    pub fn get_maximum_capturable_amount(&self) -> Option<MinorUnit> {
        match self {
            Self::ChargeObject(charge_object) => {
                if let Some(payment_method_details) = charge_object.payment_method_details.as_ref()
                {
                    match payment_method_details {
                        StripePaymentMethodDetailsResponse::Card { card } => card
                            .overcapture
                            .clone()
                            .filter(|overcapture| {
                                matches!(
                                    overcapture.status,
                                    Some(StripeOvercaptureStatus::Available)
                                )
                            })
                            .and_then(|overcapture_data| {
                                overcapture_data.maximum_amount_capturable
                            }),
                        _ => None,
                    }
                } else {
                    None
                }
            }
            _ => None,
        }
    }
}

#[derive(Deserialize, Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StripeCharge {
    pub id: String,
    pub payment_method_details: Option<StripePaymentMethodDetailsResponse>,
    pub outcome: Option<StripeChargeOutcome>,
}

#[derive(Deserialize, Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StripeBankRedirectDetails {
    #[serde(rename = "generated_sepa_debit")]
    attached_payment_method: Option<Secret<String>>,
}

#[derive(Deserialize, Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StripeCashappDetails {
    buyer_id: Option<String>,
    cashtag: Option<String>,
}

impl Deref for PaymentIntentSyncResponse {
    type Target = PaymentIntentResponse;

    fn deref(&self) -> &Self::Target {
        &self.payment_intent_fields
    }
}

#[derive(Deserialize, Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StripeAdditionalCardDetails {
    checks: Option<Value>,
    three_d_secure: Option<Value>,
    network_transaction_id: Option<String>,
    extended_authorization: Option<StripeExtendedAuthorizationResponse>,
    #[serde(default, with = "common_utils::custom_serde::timestamp::option")]
    capture_before: Option<PrimitiveDateTime>,
    overcapture: Option<StripeOvercaptureResponse>,
    payment_account_reference: Option<String>,
}

#[derive(Deserialize, Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StripeExtendedAuthorizationResponse {
    status: Option<StripeExtendedAuthorizationStatus>,
}

#[derive(Deserialize, Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum StripeExtendedAuthorizationStatus {
    Disabled,
    Enabled,
    #[serde(other)]
    Unknown,
}

#[derive(Deserialize, Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StripeOvercaptureResponse {
    status: Option<StripeOvercaptureStatus>,
    #[serde(default, deserialize_with = "deserialize_zero_minor_amount_as_none")]
    // stripe gives amount_captured as 0 for payment intents instead of null
    maximum_amount_capturable: Option<MinorUnit>,
}

#[derive(Deserialize, Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StripeOvercaptureStatus {
    Available,
    Unavailable,
    #[serde(other)]
    Unknown,
}

#[derive(Deserialize, Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "type")]
pub enum StripePaymentMethodDetailsResponse {
    //only ideal and bancontact is supported by stripe for recurring payment in bank redirect
    Ideal {
        ideal: StripeBankRedirectDetails,
    },
    Bancontact {
        bancontact: StripeBankRedirectDetails,
    },

    //other payment method types supported by stripe. To avoid deserialization error.
    Blik,
    Eps,
    Fpx,
    Giropay,
    #[serde(rename = "p24")]
    Przelewy24,
    Card {
        card: StripeAdditionalCardDetails,
    },
    Cashapp {
        cashapp: StripeCashappDetails,
    },
    Klarna,
    Affirm,
    AfterpayClearpay,
    AmazonPay,
    ApplePay,
    #[serde(rename = "us_bank_account")]
    Ach,
    #[serde(rename = "sepa_debit")]
    Sepa,
    #[serde(rename = "au_becs_debit")]
    Becs,
    #[serde(rename = "bacs_debit")]
    Bacs,
    #[serde(rename = "wechat_pay")]
    Wechatpay,
    Alipay,
    CustomerBalance,
    RevolutPay,
    #[serde(other)]
    Unknown,
}

pub struct AdditionalPaymentMethodDetails {
    pub payment_checks: Option<Value>,
    pub authentication_details: Option<Value>,
    pub extended_authorization: Option<StripeExtendedAuthorizationResponse>,
    pub capture_before: Option<PrimitiveDateTime>,
}

impl From<&AdditionalPaymentMethodDetails> for AdditionalPaymentMethodConnectorResponse {
    fn from(item: &AdditionalPaymentMethodDetails) -> Self {
        Self::Card {
            authentication_data: item.authentication_details.clone(),
            payment_checks: item.payment_checks.clone(),
            card_network: None,
            domestic_network: None,
            auth_code: None,
            processor_card_network: None,
            card_subtype: None,
            card_segment_type: None,
            funding_source: None,
            card_type: None,
            issuer_name: None,
            issuer_country: None,
        }
    }
}

fn get_extended_authorization_data(
    item: &AdditionalPaymentMethodDetails,
    created_at: Option<PrimitiveDateTime>,
) -> Option<ExtendedAuthorizationResponseData> {
    match item
        .extended_authorization
        .as_ref()
        .map(|extended_authorization| {
            matches!(
                extended_authorization.status,
                Some(StripeExtendedAuthorizationStatus::Enabled)
            )
        }) {
        Some(true) => Some(ExtendedAuthorizationResponseData {
            extended_authentication_applied: Some(
                primitive_wrappers::ExtendedAuthorizationAppliedBool::from(true),
            ),
            capture_before: item.capture_before,
            extended_authorization_last_applied_at: created_at,
        }),
        Some(false) => Some(ExtendedAuthorizationResponseData {
            extended_authentication_applied: Some(
                primitive_wrappers::ExtendedAuthorizationAppliedBool::from(false),
            ),
            capture_before: None,
            extended_authorization_last_applied_at: None,
        }),
        None => None,
    }
}

impl StripePaymentMethodDetailsResponse {
    pub fn get_additional_payment_method_data(&self) -> Option<AdditionalPaymentMethodDetails> {
        match self {
            Self::Card { card } => Some(AdditionalPaymentMethodDetails {
                payment_checks: card.checks.clone(),
                authentication_details: card.three_d_secure.clone(),
                extended_authorization: card.extended_authorization.clone(),
                capture_before: card.capture_before,
            }),
            Self::Ideal { .. }
            | Self::Bancontact { .. }
            | Self::Blik
            | Self::Eps
            | Self::Fpx
            | Self::Giropay
            | Self::Przelewy24
            | Self::Klarna
            | Self::Affirm
            | Self::AfterpayClearpay
            | Self::AmazonPay
            | Self::ApplePay
            | Self::Ach
            | Self::Sepa
            | Self::Becs
            | Self::Bacs
            | Self::Wechatpay
            | Self::Alipay
            | Self::CustomerBalance
            | Self::RevolutPay
            | Self::Cashapp { .. }
            | Self::Unknown => None,
        }
    }
}

#[derive(Deserialize)]
pub struct SetupIntentSyncResponse {
    #[serde(flatten)]
    setup_intent_fields: SetupIntentResponse,
}

impl Deref for SetupIntentSyncResponse {
    type Target = SetupIntentResponse;

    fn deref(&self) -> &Self::Target {
        &self.setup_intent_fields
    }
}

impl From<SetupIntentSyncResponse> for PaymentIntentSyncResponse {
    fn from(value: SetupIntentSyncResponse) -> Self {
        Self {
            payment_intent_fields: value.setup_intent_fields.into(),
            latest_charge: None,
        }
    }
}

impl From<SetupIntentResponse> for PaymentIntentResponse {
    fn from(value: SetupIntentResponse) -> Self {
        Self {
            id: value.id,
            object: value.object,
            status: value.status,
            client_secret: Some(value.client_secret),
            customer: value.customer,
            description: None,
            statement_descriptor: value.statement_descriptor,
            statement_descriptor_suffix: value.statement_descriptor_suffix,
            metadata: value.metadata,
            next_action: value.next_action,
            payment_method_options: value.payment_method_options,
            last_payment_error: value.last_setup_error,
            ..Default::default()
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
pub struct SetupIntentResponse {
    pub id: String,
    pub object: Option<String>,
    pub status: StripePaymentStatus, // Change to SetupStatus
    pub client_secret: Secret<String>,
    pub customer: Option<Secret<String>>,
    pub payment_method: Option<String>,
    pub statement_descriptor: Option<String>,
    pub statement_descriptor_suffix: Option<String>,
    pub metadata: Option<StripeMetadata>,
    pub next_action: Option<StripeNextActionResponse>,
    pub payment_method_options: Option<StripePaymentMethodOptions>,
    pub latest_attempt: Option<LatestAttempt>,
    pub last_setup_error: Option<ErrorDetails>,
}

fn extract_payment_method_connector_response_from_latest_charge(
    stripe_charge_enum: &StripeChargeEnum,
    created_at: Option<PrimitiveDateTime>,
) -> Option<ConnectorResponseData> {
    let is_overcapture_enabled = stripe_charge_enum.get_overcapture_status();
    let additional_payment_method_details =
        if let StripeChargeEnum::ChargeObject(charge_object) = stripe_charge_enum {
            charge_object
                .payment_method_details
                .as_ref()
                .and_then(StripePaymentMethodDetailsResponse::get_additional_payment_method_data)
        } else {
            None
        };

    let additional_payment_method_data = additional_payment_method_details
        .as_ref()
        .map(AdditionalPaymentMethodConnectorResponse::from);
    let extended_authorization_data =
        additional_payment_method_details
            .as_ref()
            .and_then(|additional_payment_methods_details| {
                get_extended_authorization_data(additional_payment_methods_details, created_at)
            });

    if additional_payment_method_data.is_some()
        || extended_authorization_data.is_some()
        || is_overcapture_enabled.is_some()
    {
        Some(ConnectorResponseData::new(
            additional_payment_method_data,
            is_overcapture_enabled,
            extended_authorization_data,
            None,
        ))
    } else {
        None
    }
}

fn extract_payment_method_connector_response_from_latest_attempt(
    stripe_latest_attempt: &LatestAttempt,
) -> Option<ConnectorResponseData> {
    if let LatestAttempt::PaymentIntentAttempt(intent_attempt) = stripe_latest_attempt {
        intent_attempt
            .payment_method_details
            .as_ref()
            .and_then(StripePaymentMethodDetailsResponse::get_additional_payment_method_data)
    } else {
        None
    }
    .as_ref()
    .map(AdditionalPaymentMethodConnectorResponse::from)
    .map(ConnectorResponseData::with_additional_payment_method_data)
}

impl<F, T> TryFrom<ResponseRouterData<F, PaymentIntentResponse, T, PaymentsResponseData>>
    for RouterData<F, T, PaymentsResponseData>
where
    T: SplitPaymentData + GetRequestIncrementalAuthorization,
{
    type Error = error_stack::Report<ConnectorError>;
    fn try_from(
        //
        item: ResponseRouterData<F, PaymentIntentResponse, T, PaymentsResponseData>,
    ) -> Result<Self, Self::Error> {
        let redirect_data = item.response.next_action.clone();
        let redirection_data = redirect_data
            .and_then(|redirection_data| redirection_data.get_url())
            .map(|redirection_url| RedirectForm::from((redirection_url, Method::Get)));

        let mandate_reference = item.response.payment_method.map(|payment_method_id| {
            // Implemented Save and re-use payment information for recurring charges
            // For more info: https://docs.stripe.com/recurring-payments#accept-recurring-payments
            // For backward compatibility payment_method_id & connector_mandate_id is being populated with the same value
            let connector_mandate_id = Some(payment_method_id.clone().expose());
            let payment_method_id = Some(payment_method_id.expose());

            let mandate_metadata: Option<Secret<Value>> =
                match item.data.request.get_split_payment_data() {
                    Some(SplitPaymentsRequest::StripeSplitPayment(stripe_split_data)) => {
                        Some(Secret::new(serde_json::json!({
                            "transfer_account_id": stripe_split_data.transfer_account_id,
                            "charge_type": stripe_split_data.charge_type,
                            "application_fees": stripe_split_data.application_fees,
                            "on_behalf_of": stripe_split_data.on_behalf_of,
                        })))
                    }
                    _ => None,
                };

            MandateReference {
                connector_mandate_id,
                payment_method_id,
                mandate_metadata,
                connector_mandate_request_reference_id: None,
            }
        });

        //Note: we might have to call retrieve_setup_intent to get the network_transaction_id in case its not sent in PaymentIntentResponse
        // Or we identify the mandate txns before hand and always call SetupIntent in case of mandate payment call
        let card_details_from_latest_charge = match item.response.latest_charge.as_ref() {
            Some(StripeChargeEnum::ChargeObject(charge_object)) => charge_object
                .payment_method_details
                .as_ref()
                .and_then(|payment_method_details| match payment_method_details {
                    StripePaymentMethodDetailsResponse::Card { card } => Some(card),
                    _ => None,
                }),
            _ => None,
        };
        let network_txn_id =
            card_details_from_latest_charge.and_then(|card| card.network_transaction_id.clone());
        let payment_account_reference =
            card_details_from_latest_charge.and_then(|card| card.payment_account_reference.clone());

        let connector_metadata =
            get_connector_metadata(item.response.next_action.as_ref(), item.response.amount)?;

        let status = get_stripe_payment_status(item.response.status, item.data.status);

        let response = if is_payment_failure(status) {
            *get_stripe_payments_response_data(
                &item.response.last_payment_error,
                item.http_code,
                item.response.id.clone(),
            )
        } else {
            let charges = item
                .response
                .latest_charge
                .as_ref()
                .map(|charge| match charge {
                    StripeChargeEnum::ChargeId(charges) => charges.clone(),
                    StripeChargeEnum::ChargeObject(charge) => charge.id.clone(),
                })
                .and_then(|charge_id| construct_charge_response(charge_id, &item.data.request));

            Ok(PaymentsResponseData::TransactionResponse {
                resource_id: ResponseId::ConnectorTransactionId(item.response.id.clone()),
                redirection_data: Box::new(redirection_data),
                mandate_reference: Box::new(mandate_reference),
                connector_metadata,
                network_txn_id,
                network_txn_link_id: None,
                connector_response_reference_id: Some(item.response.id),
                payment_account_reference,
                incremental_authorization_allowed: item
                    .data
                    .request
                    .get_request_incremental_authorization(),
                authentication_data: None,
                charges,
            })
        };

        let connector_response_data =
            item.response
                .latest_charge
                .as_ref()
                .and_then(|latest_charge| {
                    extract_payment_method_connector_response_from_latest_charge(
                        latest_charge,
                        item.response.created,
                    )
                });

        let minor_amount_capturable = item
            .response
            .latest_charge
            .as_ref()
            .and_then(StripeChargeEnum::get_maximum_capturable_amount);

        Ok(Self {
            status,
            /* Commented out fields:
            client_secret: Some(item.response.client_secret.clone().as_str()),
            description: item.response.description.map(|x| x.as_str()),
            statement_descriptor_suffix: item.response.statement_descriptor_suffix.map(|x| x.as_str()),
            three_ds_form,
            */
            response,
            amount_captured: item
                .response
                .amount_received
                .map(|amount| amount.get_amount_as_i64()),
            minor_amount_captured: item.response.amount_received,
            connector_response: connector_response_data,
            minor_amount_capturable,
            ..item.data
        })
    }
}

impl From<StripePaymentStatus> for common_enums::AuthorizationStatus {
    fn from(item: StripePaymentStatus) -> Self {
        match item {
            StripePaymentStatus::Succeeded
            | StripePaymentStatus::RequiresCapture
            | StripePaymentStatus::Chargeable
            | StripePaymentStatus::RequiresCustomerAction
            | StripePaymentStatus::RequiresConfirmation
            | StripePaymentStatus::Consumed => Self::Success,
            StripePaymentStatus::Processing | StripePaymentStatus::Pending => Self::Processing,
            StripePaymentStatus::Failed
            | StripePaymentStatus::Canceled
            | StripePaymentStatus::RequiresPaymentMethod => Self::Failure,
            StripePaymentStatus::Unknown => {
                router_env::logger::warn!(
                    "Unknown stripe payment status received for incremental authorization; marking as unresolved"
                );
                Self::Unresolved
            }
        }
    }
}

impl<F>
    TryFrom<
        ResponseRouterData<
            F,
            PaymentIntentResponse,
            PaymentsIncrementalAuthorizationData,
            PaymentsResponseData,
        >,
    > for RouterData<F, PaymentsIncrementalAuthorizationData, PaymentsResponseData>
{
    type Error = error_stack::Report<ConnectorError>;
    fn try_from(
        item: ResponseRouterData<
            F,
            PaymentIntentResponse,
            PaymentsIncrementalAuthorizationData,
            PaymentsResponseData,
        >,
    ) -> Result<Self, Self::Error> {
        let status = common_enums::AuthorizationStatus::from(item.response.status);
        Ok(Self {
            response: Ok(PaymentsResponseData::IncrementalAuthorizationResponse {
                status,
                error_code: None,
                error_message: None,
                connector_authorization_id: Some(item.response.id),
            }),
            ..item.data
        })
    }
}

pub fn get_connector_metadata(
    next_action: Option<&StripeNextActionResponse>,
    amount: MinorUnit,
) -> CustomResult<Option<Value>, ConnectorError> {
    let next_action_response = next_action
        .and_then(|next_action_response| match next_action_response {
            StripeNextActionResponse::DisplayBankTransferInstructions(response) => {
                match response.financial_addresses.clone() {
                    FinancialInformation::StripeFinancialInformation(financial_addresses) => {
                        let bank_instructions = financial_addresses.first();
                        let (sepa_bank_instructions, bacs_bank_instructions) = bank_instructions
                            .map_or((None, None), |financial_address| {
                                (
                                    financial_address.iban.to_owned().map(
                                        |sepa_financial_details| SepaFinancialDetails {
                                            account_holder_name: sepa_financial_details
                                                .account_holder_name,
                                            bic: sepa_financial_details.bic,
                                            country: sepa_financial_details.country,
                                            iban: sepa_financial_details.iban,
                                            reference: response.reference.to_owned(),
                                        },
                                    ),
                                    financial_address.sort_code.to_owned(),
                                )
                            });
                        let bank_transfer_instructions = SepaAndBacsBankTransferInstructions {
                            sepa_bank_instructions,
                            bacs_bank_instructions,
                            receiver: SepaAndBacsReceiver {
                                amount_received: amount - response.amount_remaining,
                                amount_remaining: response.amount_remaining,
                            },
                        };

                        Some(bank_transfer_instructions.encode_to_value())
                    }
                    FinancialInformation::AchFinancialInformation(financial_addresses) => {
                        let mut ach_financial_information = HashMap::new();
                        for address in financial_addresses {
                            match address.financial_details {
                                AchFinancialDetails::Aba(aba_details) => {
                                    ach_financial_information
                                        .insert("account_number", aba_details.account_number);
                                    ach_financial_information
                                        .insert("bank_name", aba_details.bank_name);
                                    ach_financial_information
                                        .insert("routing_number", aba_details.routing_number);
                                }
                                AchFinancialDetails::Swift(swift_details) => {
                                    ach_financial_information
                                        .insert("swift_code", swift_details.swift_code);
                                }
                                AchFinancialDetails::Unknown => {}
                            }
                        }

                        let ach_financial_information_value =
                            serde_json::to_value(ach_financial_information).ok()?;

                        let ach_transfer_instruction =
                            serde_json::from_value::<payments::AchTransfer>(
                                ach_financial_information_value,
                            )
                            .ok()?;

                        let bank_transfer_instructions = payments::BankTransferNextStepsData {
                            bank_transfer_instructions:
                                payments::BankTransferInstructions::AchCreditTransfer(Box::new(
                                    ach_transfer_instruction,
                                )),
                            receiver: None,
                        };

                        Some(bank_transfer_instructions.encode_to_value())
                    }
                }
            }
            StripeNextActionResponse::WechatPayDisplayQrCode(response) => {
                let wechat_pay_instructions = QrCodeNextInstructions {
                    image_data_url: response.image_data_url.to_owned(),
                    display_to_timestamp: None,
                };

                Some(wechat_pay_instructions.encode_to_value())
            }
            StripeNextActionResponse::CashappHandleRedirectOrDisplayQrCode(response) => {
                let cashapp_qr_instructions: QrCodeNextInstructions = QrCodeNextInstructions {
                    image_data_url: response.qr_code.image_url_png.to_owned(),
                    display_to_timestamp: response.qr_code.expires_at.to_owned(),
                };
                Some(cashapp_qr_instructions.encode_to_value())
            }
            StripeNextActionResponse::MultibancoDisplayDetails(response) => {
                let multibanco_bank_transfer_instructions = payments::BankTransferNextStepsData {
                    bank_transfer_instructions: payments::BankTransferInstructions::Multibanco(
                        Box::new(payments::MultibancoTransferInstructions {
                            reference: response.clone().reference,
                            entity: response.clone().entity.expose(),
                        }),
                    ),
                    receiver: None,
                };
                Some(multibanco_bank_transfer_instructions.encode_to_value())
            }
            _ => None,
        })
        .transpose()
        .change_context(ConnectorError::ResponseHandlingFailed)?;
    Ok(next_action_response)
}

pub fn get_payment_method_id(
    latest_charge: Option<StripeChargeEnum>,
    payment_method_id_from_intent_root: Secret<String>,
) -> String {
    match latest_charge {
        Some(StripeChargeEnum::ChargeObject(charge)) => match charge.payment_method_details {
            Some(StripePaymentMethodDetailsResponse::Bancontact { bancontact }) => bancontact
                .attached_payment_method
                .map(|attached_payment_method| attached_payment_method.expose())
                .unwrap_or(payment_method_id_from_intent_root.expose()),
            Some(StripePaymentMethodDetailsResponse::Ideal { ideal }) => ideal
                .attached_payment_method
                .map(|attached_payment_method| attached_payment_method.expose())
                .unwrap_or(payment_method_id_from_intent_root.expose()),
            Some(StripePaymentMethodDetailsResponse::Blik)
            | Some(StripePaymentMethodDetailsResponse::Eps)
            | Some(StripePaymentMethodDetailsResponse::Fpx)
            | Some(StripePaymentMethodDetailsResponse::Giropay)
            | Some(StripePaymentMethodDetailsResponse::Przelewy24)
            | Some(StripePaymentMethodDetailsResponse::Card { .. })
            | Some(StripePaymentMethodDetailsResponse::Klarna)
            | Some(StripePaymentMethodDetailsResponse::Affirm)
            | Some(StripePaymentMethodDetailsResponse::AfterpayClearpay)
            | Some(StripePaymentMethodDetailsResponse::AmazonPay)
            | Some(StripePaymentMethodDetailsResponse::ApplePay)
            | Some(StripePaymentMethodDetailsResponse::Ach)
            | Some(StripePaymentMethodDetailsResponse::Sepa)
            | Some(StripePaymentMethodDetailsResponse::Becs)
            | Some(StripePaymentMethodDetailsResponse::Bacs)
            | Some(StripePaymentMethodDetailsResponse::Wechatpay)
            | Some(StripePaymentMethodDetailsResponse::Alipay)
            | Some(StripePaymentMethodDetailsResponse::CustomerBalance)
            | Some(StripePaymentMethodDetailsResponse::Cashapp { .. })
            | Some(StripePaymentMethodDetailsResponse::RevolutPay)
            | Some(StripePaymentMethodDetailsResponse::Unknown)
            | None => payment_method_id_from_intent_root.expose(),
        },
        Some(StripeChargeEnum::ChargeId(_)) | None => payment_method_id_from_intent_root.expose(),
    }
}

impl<F, T> TryFrom<ResponseRouterData<F, PaymentIntentSyncResponse, T, PaymentsResponseData>>
    for RouterData<F, T, PaymentsResponseData>
where
    T: SplitPaymentData,
{
    type Error = error_stack::Report<ConnectorError>;
    fn try_from(
        item: ResponseRouterData<F, PaymentIntentSyncResponse, T, PaymentsResponseData>,
    ) -> Result<Self, Self::Error> {
        let redirect_data = item.response.next_action.clone();
        let redirection_data = redirect_data
            .and_then(|redirection_data| redirection_data.get_url())
            .map(|redirection_url| RedirectForm::from((redirection_url, Method::Get)));

        let mandate_reference = item
            .response
            .payment_method
            .clone()
            .map(|payment_method_id| {
                // Implemented Save and re-use payment information for recurring charges
                // For more info: https://docs.stripe.com/recurring-payments#accept-recurring-payments
                // For backward compatibility payment_method_id & connector_mandate_id is being populated with the same value
                let payment_method_id =
                    get_payment_method_id(item.response.latest_charge.clone(), payment_method_id);

                MandateReference {
                    connector_mandate_id: Some(payment_method_id.clone()),
                    payment_method_id: Some(payment_method_id),
                    mandate_metadata: None,
                    connector_mandate_request_reference_id: None,
                }
            });

        let connector_metadata =
            get_connector_metadata(item.response.next_action.as_ref(), item.response.amount)?;

        let status = get_stripe_payment_status(item.response.status.to_owned(), item.data.status);

        let connector_response_data =
            item.response
                .latest_charge
                .as_ref()
                .and_then(|latest_charge| {
                    extract_payment_method_connector_response_from_latest_charge(
                        latest_charge,
                        item.response.created,
                    )
                });

        let response = if is_payment_failure(status) {
            *get_stripe_payments_response_data(
                &item.response.payment_intent_fields.last_payment_error,
                item.http_code,
                item.response.id.clone(),
            )
        } else {
            let card_details_from_latest_charge = match item.response.latest_charge.clone() {
                Some(StripeChargeEnum::ChargeObject(charge_object)) => charge_object
                    .payment_method_details
                    .and_then(|payment_method_details| match payment_method_details {
                        StripePaymentMethodDetailsResponse::Card { card } => Some(card),
                        _ => None,
                    }),
                _ => None,
            };
            let network_transaction_id = card_details_from_latest_charge
                .as_ref()
                .and_then(|card| card.network_transaction_id.clone());
            let payment_account_reference =
                card_details_from_latest_charge.and_then(|card| card.payment_account_reference);
            let charges = item
                .response
                .latest_charge
                .as_ref()
                .map(|charge| match charge {
                    StripeChargeEnum::ChargeId(charges) => charges.clone(),
                    StripeChargeEnum::ChargeObject(charge) => charge.id.clone(),
                })
                .and_then(|charge_id| construct_charge_response(charge_id, &item.data.request));

            Ok(PaymentsResponseData::TransactionResponse {
                resource_id: ResponseId::ConnectorTransactionId(item.response.id.clone()),
                redirection_data: Box::new(redirection_data),
                mandate_reference: Box::new(mandate_reference),
                connector_metadata,
                network_txn_id: network_transaction_id,
                network_txn_link_id: None,
                connector_response_reference_id: Some(item.response.id.clone()),
                payment_account_reference,
                incremental_authorization_allowed: None,
                authentication_data: None,
                charges,
            })
        };

        Ok(Self {
            status,
            response,
            amount_captured: item
                .response
                .amount_received
                .map(|amount| amount.get_amount_as_i64()),
            minor_amount_captured: item.response.amount_received,
            connector_response: connector_response_data,
            ..item.data
        })
    }
}

impl<F, T> TryFrom<ResponseRouterData<F, SetupIntentResponse, T, PaymentsResponseData>>
    for RouterData<F, T, PaymentsResponseData>
where
    T: SplitPaymentData,
{
    type Error = error_stack::Report<ConnectorError>;
    fn try_from(
        item: ResponseRouterData<F, SetupIntentResponse, T, PaymentsResponseData>,
    ) -> Result<Self, Self::Error> {
        let redirect_data = item.response.next_action.clone();
        let redirection_data = redirect_data
            .and_then(|redirection_data| redirection_data.get_url())
            .map(|redirection_url| RedirectForm::from((redirection_url, Method::Get)));

        let mandate_reference = item.response.payment_method.map(|payment_method_id| {
            // Implemented Save and re-use payment information for recurring charges
            // For more info: https://docs.stripe.com/recurring-payments#accept-recurring-payments
            // For backward compatibility payment_method_id & connector_mandate_id is being populated with the same value
            let connector_mandate_id = Some(payment_method_id.clone());
            let payment_method_id = Some(payment_method_id);

            let mandate_metadata: Option<Secret<Value>> =
                match item.data.request.get_split_payment_data() {
                    Some(SplitPaymentsRequest::StripeSplitPayment(stripe_split_data)) => {
                        Some(Secret::new(serde_json::json!({
                            "transfer_account_id": stripe_split_data.transfer_account_id,
                            "charge_type": stripe_split_data.charge_type,
                            "application_fees": stripe_split_data.application_fees,
                            "on_behalf_of": stripe_split_data.on_behalf_of,
                        })))
                    }
                    _ => None,
                };

            MandateReference {
                connector_mandate_id,
                payment_method_id,
                mandate_metadata,
                connector_mandate_request_reference_id: None,
            }
        });
        let status = get_stripe_payment_status(item.response.status, item.data.status);
        let connector_response_data = item
            .response
            .latest_attempt
            .as_ref()
            .and_then(extract_payment_method_connector_response_from_latest_attempt);

        let response = if is_payment_failure(status) {
            *get_stripe_payments_response_data(
                &item.response.last_setup_error,
                item.http_code,
                item.response.id.clone(),
            )
        } else {
            let card_details_from_latest_attempt = match item.response.latest_attempt {
                Some(LatestAttempt::PaymentIntentAttempt(attempt)) => attempt
                    .payment_method_details
                    .and_then(|payment_method_details| match payment_method_details {
                        StripePaymentMethodDetailsResponse::Card { card } => Some(card),
                        _ => None,
                    }),
                _ => None,
            };
            let network_transaction_id = card_details_from_latest_attempt
                .as_ref()
                .and_then(|card| card.network_transaction_id.clone());
            let payment_account_reference =
                card_details_from_latest_attempt.and_then(|card| card.payment_account_reference);

            Ok(PaymentsResponseData::TransactionResponse {
                resource_id: ResponseId::ConnectorTransactionId(item.response.id.clone()),
                redirection_data: Box::new(redirection_data),
                mandate_reference: Box::new(mandate_reference),
                connector_metadata: None,
                network_txn_id: network_transaction_id,
                network_txn_link_id: None,
                connector_response_reference_id: Some(item.response.id),
                payment_account_reference,
                incremental_authorization_allowed: None,
                authentication_data: None,
                charges: None,
            })
        };

        Ok(Self {
            status,
            response,
            connector_response: connector_response_data,
            ..item.data
        })
    }
}

pub fn stripe_opt_latest_attempt_to_opt_string(
    latest_attempt: Option<LatestAttempt>,
) -> Option<String> {
    match latest_attempt {
        Some(LatestAttempt::PaymentIntentAttempt(attempt)) => attempt
            .payment_method_options
            .and_then(|payment_method_options| match payment_method_options {
                StripePaymentMethodOptions::Card {
                    network_transaction_id,
                    ..
                } => network_transaction_id.map(|network_id| network_id.expose()),
                _ => None,
            }),
        _ => None,
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case", remote = "Self")]
pub enum StripeNextActionResponse {
    CashappHandleRedirectOrDisplayQrCode(StripeCashappQrResponse),
    RedirectToUrl(StripeRedirectToUrlResponse),
    AlipayHandleRedirect(StripeRedirectToUrlResponse),
    VerifyWithMicrodeposits(StripeVerifyWithMicroDepositsResponse),
    WechatPayDisplayQrCode(WechatPayRedirectToQr),
    DisplayBankTransferInstructions(StripeBankTransferDetails),
    MultibancoDisplayDetails(MultibancoCreditTansferResponse),
    NoNextActionBody,
}

impl StripeNextActionResponse {
    fn get_url(&self) -> Option<Url> {
        match self {
            Self::RedirectToUrl(redirect_to_url) | Self::AlipayHandleRedirect(redirect_to_url) => {
                Some(redirect_to_url.url.to_owned())
            }
            Self::WechatPayDisplayQrCode(_) => None,
            Self::VerifyWithMicrodeposits(verify_with_microdeposits) => {
                Some(verify_with_microdeposits.hosted_verification_url.to_owned())
            }
            Self::CashappHandleRedirectOrDisplayQrCode(_) => None,
            Self::DisplayBankTransferInstructions(_) => None,
            Self::MultibancoDisplayDetails(_) => None,
            Self::NoNextActionBody => None,
        }
    }
}

// This impl is required because Stripe's response is of the below format, which is externally
// tagged, but also with an extra 'type' field specifying the enum variant name:
// "next_action": {
//   "redirect_to_url": { "return_url": "...", "url": "..." },
//   "type": "redirect_to_url"
// },
// Reference: https://github.com/serde-rs/serde/issues/1343#issuecomment-409698470
impl<'de> Deserialize<'de> for StripeNextActionResponse {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Wrapper {
            #[serde(rename = "type")]
            _ignore: String,
            #[serde(flatten, with = "StripeNextActionResponse")]
            inner: StripeNextActionResponse,
        }

        // There is some exception in the stripe next action, it usually sends :
        // "next_action": {
        //   "redirect_to_url": { "return_url": "...", "url": "..." },
        //   "type": "redirect_to_url"
        // },
        // But there is a case where it only sends the type and not other field named as it's type
        let stripe_next_action_response =
            Wrapper::deserialize(deserializer).map_or(Self::NoNextActionBody, |w| w.inner);

        Ok(stripe_next_action_response)
    }
}

impl Serialize for StripeNextActionResponse {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        match *self {
            Self::CashappHandleRedirectOrDisplayQrCode(ref i) => {
                Serialize::serialize(i, serializer)
            }
            Self::RedirectToUrl(ref i) => Serialize::serialize(i, serializer),
            Self::AlipayHandleRedirect(ref i) => Serialize::serialize(i, serializer),
            Self::VerifyWithMicrodeposits(ref i) => Serialize::serialize(i, serializer),
            Self::WechatPayDisplayQrCode(ref i) => Serialize::serialize(i, serializer),
            Self::DisplayBankTransferInstructions(ref i) => Serialize::serialize(i, serializer),
            Self::MultibancoDisplayDetails(ref i) => Serialize::serialize(i, serializer),
            Self::NoNextActionBody => Serialize::serialize("NoNextActionBody", serializer),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct StripeRedirectToUrlResponse {
    return_url: Option<Secret<String>>,
    url: Url,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct WechatPayRedirectToQr {
    // This data contains url, it should be converted to QR code.
    // Note: The url in this data is not redirection url
    data: Url,
    // This is the image source, this image_data_url can directly be used by sdk to show the QR code
    image_data_url: Url,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct StripeVerifyWithMicroDepositsResponse {
    hosted_verification_url: Url,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum FinancialInformation {
    AchFinancialInformation(Vec<AchFinancialInformation>),
    StripeFinancialInformation(Vec<StripeFinancialInformation>),
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct StripeBankTransferDetails {
    pub amount_remaining: MinorUnit,
    pub currency: Option<String>,
    pub financial_addresses: FinancialInformation,
    pub hosted_instructions_url: Option<String>,
    pub reference: Option<String>,
    #[serde(rename = "type")]
    pub bank_transfer_type: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct StripeCashappQrResponse {
    pub mobile_auth_url: Url,
    pub qr_code: QrCodeResponse,
    pub hosted_instructions_url: Url,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct QrCodeResponse {
    pub expires_at: Option<i64>,
    pub image_url_png: Url,
    pub image_url_svg: Url,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct AbaDetails {
    pub account_number: Secret<String>,
    pub bank_name: Secret<String>,
    pub routing_number: Secret<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct SwiftDetails {
    pub account_number: Option<Secret<String>>,
    pub bank_name: Option<Secret<String>>,
    pub swift_code: Secret<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AchFinancialDetails {
    Aba(AbaDetails),
    Swift(SwiftDetails),
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct StripeFinancialInformation {
    pub iban: Option<SepaFinancialDetails>,
    pub sort_code: Option<BacsFinancialDetails>,
    pub supported_networks: Vec<String>,
    #[serde(rename = "type")]
    pub financial_info_type: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct AchFinancialInformation {
    #[serde(flatten)]
    pub financial_details: AchFinancialDetails,
    pub supported_networks: Vec<String>,
    #[serde(rename = "type")]
    pub financial_info_type: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct SepaFinancialDetails {
    pub account_holder_name: Secret<String>,
    pub bic: Secret<String>,
    pub country: Secret<String>,
    pub iban: Secret<String>,
    pub reference: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct BacsFinancialDetails {
    pub account_holder_name: Secret<String>,
    pub account_number: Secret<String>,
    pub sort_code: Secret<String>,
}

// REFUND :
// Type definition for Stripe RefundRequest

#[derive(Debug, Serialize)]
pub struct RefundRequest {
    pub amount: Option<MinorUnit>, //amount in cents, hence passed as integer
    pub payment_intent: String,
    #[serde(flatten)]
    pub meta_data: StripeMetadata,
}

impl<F> TryFrom<(&RefundsRouterData<F>, MinorUnit)> for RefundRequest {
    type Error = error_stack::Report<ConnectorError>;
    fn try_from(
        (item, refund_amount): (&RefundsRouterData<F>, MinorUnit),
    ) -> Result<Self, Self::Error> {
        let payment_intent = item.request.connector_transaction_id.clone();
        Ok(Self {
            amount: Some(refund_amount),
            payment_intent,
            meta_data: StripeMetadata {
                order_id: Some(item.request.refund_id.clone()),
                is_refund_id_as_reference: Some("true".to_string()),
            },
        })
    }
}

#[derive(Debug, Serialize)]
pub struct ChargeRefundRequest {
    /// Stripe's Create Refund API accepts either identifier. `charge` is used when it is known,
    /// otherwise the refund is issued against `payment_intent` - which keeps `reverse_transfer`
    /// and `refund_application_fee` on the request either way.
    pub charge: Option<String>,
    pub payment_intent: Option<String>,
    pub refund_application_fee: Option<bool>,
    pub reverse_transfer: Option<bool>,
    pub amount: Option<MinorUnit>, //amount in cents, hence passed as integer
    #[serde(flatten)]
    pub meta_data: StripeMetadata,
}

impl<F> TryFrom<&RefundsRouterData<F>> for ChargeRefundRequest {
    type Error = error_stack::Report<ConnectorError>;
    fn try_from(item: &RefundsRouterData<F>) -> Result<Self, Self::Error> {
        let amount = item.request.minor_refund_amount;
        match item.request.split_refunds.as_ref() {
            None => Err(ConnectorError::MissingRequiredField {
                field_name: "split_refunds".into(),
            }
            .into()),

            Some(split_refunds) => match split_refunds {
                SplitRefundsRequest::StripeSplitRefund(stripe_refund) => {
                    let (refund_application_fee, reverse_transfer) = match &stripe_refund.options {
                        ChargeRefundsOptions::Direct(DirectChargeRefund {
                            revert_platform_fee,
                        }) => (Some(*revert_platform_fee), None),
                        ChargeRefundsOptions::Destination(DestinationChargeRefund {
                            revert_platform_fee,
                            revert_transfer,
                        }) => (Some(*revert_platform_fee), Some(*revert_transfer)),
                    };

                    let charge = stripe_refund.charge_id.clone();
                    let payment_intent = charge
                        .is_none()
                        .then(|| item.request.connector_transaction_id.clone());

                    Ok(Self {
                        charge,
                        payment_intent,
                        refund_application_fee,
                        reverse_transfer,
                        amount: Some(amount),
                        meta_data: StripeMetadata {
                            order_id: Some(item.request.refund_id.clone()),
                            is_refund_id_as_reference: Some("true".to_string()),
                        },
                    })
                }
                _ => Err(ConnectorError::MissingRequiredField {
                    field_name: "stripe_split_refund".into(),
                })?,
            },
        }
    }
}

// Type definition for Stripe Refund Response

#[derive(Default, Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "snake_case")]
pub enum RefundStatus {
    Succeeded,
    Failed,
    #[default]
    Pending,
    RequiresAction,
    #[serde(other)]
    Unknown,
}

pub fn get_stripe_refund_status(
    stripe_status: RefundStatus,
    prev_status: enums::RefundStatus,
) -> enums::RefundStatus {
    match stripe_status {
        RefundStatus::Succeeded => enums::RefundStatus::Success,
        RefundStatus::Failed => enums::RefundStatus::Failure,
        RefundStatus::Pending => enums::RefundStatus::Pending,
        RefundStatus::RequiresAction => enums::RefundStatus::ManualReview,
        RefundStatus::Unknown => {
            router_env::logger::warn!(
                "Unknown stripe refund status received; retaining previous status {:?}",
                prev_status
            );
            prev_status
        }
    }
}

#[derive(Default, Debug, Clone, Serialize, Deserialize)]
pub struct RefundResponse {
    pub id: String,
    pub object: Option<String>,
    pub amount: MinorUnit,
    pub currency: String,
    pub metadata: Option<StripeMetadata>,
    pub payment_intent: Option<String>,
    pub status: RefundStatus,
    pub failure_reason: Option<String>,
}

impl TryFrom<RefundsResponseRouterData<Execute, RefundResponse>> for RefundsRouterData<Execute> {
    type Error = error_stack::Report<ConnectorError>;
    fn try_from(
        item: RefundsResponseRouterData<Execute, RefundResponse>,
    ) -> Result<Self, Self::Error> {
        let refund_status =
            get_stripe_refund_status(item.response.status, item.data.request.refund_status);
        let response = if is_refund_failure(refund_status) {
            Err(hyperswitch_domain_models::router_data::ErrorResponse {
                code: consts::NO_ERROR_CODE.to_string(),
                message: item
                    .response
                    .failure_reason
                    .clone()
                    .unwrap_or_else(|| consts::NO_ERROR_MESSAGE.to_string()),
                reason: item.response.failure_reason,
                status_code: item.http_code,
                attempt_status: None,
                connector_transaction_id: Some(item.response.id),
                connector_response_reference_id: None,
                network_advice_code: None,
                network_decline_code: None,
                network_error_message: None,
                connector_metadata: None,
            })
        } else {
            Ok(RefundsResponseData {
                connector_refund_id: item.response.id,
                refund_status,
            })
        };

        Ok(Self {
            response,
            ..item.data
        })
    }
}

impl TryFrom<RefundsResponseRouterData<RSync, RefundResponse>> for RefundsRouterData<RSync> {
    type Error = error_stack::Report<ConnectorError>;
    fn try_from(
        item: RefundsResponseRouterData<RSync, RefundResponse>,
    ) -> Result<Self, Self::Error> {
        let refund_status =
            get_stripe_refund_status(item.response.status, item.data.request.refund_status);
        let response = if is_refund_failure(refund_status) {
            Err(hyperswitch_domain_models::router_data::ErrorResponse {
                code: consts::NO_ERROR_CODE.to_string(),
                message: item
                    .response
                    .failure_reason
                    .clone()
                    .unwrap_or_else(|| consts::NO_ERROR_MESSAGE.to_string()),
                reason: item.response.failure_reason,
                status_code: item.http_code,
                attempt_status: None,
                connector_transaction_id: Some(item.response.id),
                connector_response_reference_id: None,
                network_advice_code: None,
                network_decline_code: None,
                network_error_message: None,
                connector_metadata: None,
            })
        } else {
            Ok(RefundsResponseData {
                connector_refund_id: item.response.id,
                refund_status,
            })
        };

        Ok(Self {
            response,
            ..item.data
        })
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
pub struct ErrorDetails {
    pub code: Option<String>,
    #[serde(rename = "type")]
    pub error_type: Option<String>,
    pub message: Option<String>,
    pub param: Option<String>,
    pub decline_code: Option<String>,
    pub payment_intent: Option<PaymentIntentErrorResponse>,
    pub network_advice_code: Option<String>,
    pub network_decline_code: Option<String>,
    pub advice_code: Option<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
pub struct PaymentIntentErrorResponse {
    pub id: String,
}

#[derive(Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
pub struct ErrorResponse {
    pub error: ErrorDetails,
}

#[derive(Debug, Default, Eq, PartialEq, Serialize)]
pub struct StripeShippingAddress {
    #[serde(rename = "shipping[address][city]")]
    pub city: Option<String>,
    #[serde(rename = "shipping[address][country]")]
    pub country: Option<api_enums::CountryAlpha2>,
    #[serde(rename = "shipping[address][line1]")]
    pub line1: Option<Secret<String>>,
    #[serde(rename = "shipping[address][line2]")]
    pub line2: Option<Secret<String>>,
    #[serde(rename = "shipping[address][postal_code]")]
    pub zip: Option<Secret<String>>,
    #[serde(rename = "shipping[address][state]")]
    pub state: Option<Secret<String>>,
    #[serde(rename = "shipping[name]")]
    pub name: Option<Secret<String>>,
    #[serde(rename = "shipping[phone]")]
    pub phone: Option<Secret<String>>,
}

#[derive(Debug, Clone, Default, Eq, PartialEq, Serialize)]
pub struct StripeBillingAddress {
    #[serde(rename = "payment_method_data[billing_details][email]")]
    pub email: Option<Email>,
    #[serde(rename = "payment_method_data[billing_details][address][country]")]
    pub country: Option<api_enums::CountryAlpha2>,
    #[serde(rename = "payment_method_data[billing_details][name]")]
    pub name: Option<Secret<String>>,
    #[serde(rename = "payment_method_data[billing_details][address][city]")]
    pub city: Option<String>,
    #[serde(rename = "payment_method_data[billing_details][address][line1]")]
    pub address_line1: Option<Secret<String>>,
    #[serde(rename = "payment_method_data[billing_details][address][line2]")]
    pub address_line2: Option<Secret<String>>,
    #[serde(rename = "payment_method_data[billing_details][address][postal_code]")]
    pub zip_code: Option<Secret<String>>,
    #[serde(rename = "payment_method_data[billing_details][address][state]")]
    pub state: Option<Secret<String>>,
    #[serde(rename = "payment_method_data[billing_details][phone]")]
    pub phone: Option<Secret<String>>,
}

#[derive(Debug, Clone, serde::Deserialize, Eq, PartialEq)]
pub struct StripeRedirectResponse {
    pub payment_intent: Option<String>,
    pub payment_intent_client_secret: Option<Secret<String>>,
    pub source_redirect_slug: Option<String>,
    pub redirect_status: Option<StripePaymentStatus>,
    pub source_type: Option<Secret<String>>,
}

#[derive(Debug, Serialize)]
pub struct CancelRequest {
    cancellation_reason: Option<String>,
}

impl TryFrom<&PaymentsCancelRouterData> for CancelRequest {
    type Error = error_stack::Report<ConnectorError>;
    fn try_from(item: &PaymentsCancelRouterData) -> Result<Self, Self::Error> {
        Ok(Self {
            cancellation_reason: item.request.cancellation_reason.clone(),
        })
    }
}

#[derive(Debug, Serialize)]
pub struct UpdateMetadataRequest {
    #[serde(flatten)]
    pub metadata: Option<HashMap<String, String>>,
}

impl TryFrom<&PaymentsUpdateMetadataRouterData> for UpdateMetadataRequest {
    type Error = error_stack::Report<ConnectorError>;
    fn try_from(item: &PaymentsUpdateMetadataRouterData) -> Result<Self, Self::Error> {
        Ok(Self {
            metadata: item
                .request
                .metadata
                .as_ref()
                .map(|data| format_metadata_for_request(data.clone())),
        })
    }
}

fn format_metadata_for_request(merchant_metadata: Secret<Value>) -> HashMap<String, String> {
    let mut formatted_metadata = HashMap::new();
    if let Value::Object(metadata_map) = merchant_metadata.expose() {
        for (key, value) in metadata_map {
            formatted_metadata.insert(format!("metadata[{key}]"), value.to_string());
        }
    }
    formatted_metadata
}

#[derive(Serialize, Deserialize, Debug, Clone, Eq, PartialEq)]
#[non_exhaustive]
#[serde(rename_all = "snake_case")]
#[serde(untagged)]
pub enum StripePaymentMethodOptions {
    Card {
        mandate_options: Option<StripeMandateOptions>,
        #[serde(rename = "payment_method_options[card][network_transaction_id]")]
        network_transaction_id: Option<Secret<String>>,
        #[serde(flatten)]
        mit_exemption: Option<MitExemption>, // To be used for MIT mandate txns
    },
    Klarna {},
    Affirm {},
    AfterpayClearpay {},
    AmazonPay {},
    Eps {},
    Giropay {},
    Ideal {},
    Sofort {},
    #[serde(rename = "us_bank_account")]
    Ach {},
    #[serde(rename = "sepa_debit")]
    Sepa {},
    #[serde(rename = "au_becs_debit")]
    Becs {},
    #[serde(rename = "bacs_debit")]
    Bacs {},
    Bancontact {},
    WechatPay {},
    Alipay {},
    #[serde(rename = "p24")]
    Przelewy24 {},
    CustomerBalance {},
    Multibanco {},
    Blik {},
    Cashapp {},
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct MitExemption {
    #[serde(rename = "payment_method_options[card][mit_exemption][network_transaction_id]")]
    pub network_transaction_id: Secret<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum LatestAttempt {
    PaymentIntentAttempt(Box<LatestPaymentAttempt>),
    SetupAttempt(String),
}
#[derive(Clone, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
pub struct LatestPaymentAttempt {
    pub payment_method_options: Option<StripePaymentMethodOptions>,
    pub payment_method_details: Option<StripePaymentMethodDetailsResponse>,
}

// #[derive(Deserialize, Debug, Clone, Eq, PartialEq)]
// pub struct Card
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default, Eq, PartialEq)]
pub struct StripeMandateOptions {
    reference: Secret<String>, // Extendable, But only important field to be captured
}
/// Represents the capture request body for stripe connector.
#[derive(Debug, Serialize, Clone, Copy)]
pub struct CaptureRequest {
    /// If amount_to_capture is None stripe captures the amount in the payment intent.
    amount_to_capture: Option<MinorUnit>,
}

impl TryFrom<MinorUnit> for CaptureRequest {
    type Error = error_stack::Report<ConnectorError>;
    fn try_from(capture_amount: MinorUnit) -> Result<Self, Self::Error> {
        Ok(Self {
            amount_to_capture: Some(capture_amount),
        })
    }
}

impl<F, T> TryFrom<ResponseRouterData<F, StripeSourceResponse, T, PaymentsResponseData>>
    for RouterData<F, T, PaymentsResponseData>
{
    type Error = error_stack::Report<ConnectorError>;
    fn try_from(
        item: ResponseRouterData<F, StripeSourceResponse, T, PaymentsResponseData>,
    ) -> Result<Self, Self::Error> {
        let connector_source_response = item.response.to_owned();
        let connector_metadata = connector_source_response
            .encode_to_value()
            .change_context(ConnectorError::ResponseHandlingFailed)?;
        // We get pending as the status from stripe, but hyperswitch should give it as requires_customer_action as
        // customer has to make payment to the virtual account number given in the source response
        let mapped_status =
            get_stripe_payment_status(connector_source_response.status, item.data.status);
        let status = match mapped_status {
            AttemptStatus::Pending => AttemptStatus::AuthenticationPending,
            other => other,
        };
        Ok(Self {
            response: Ok(PaymentsResponseData::PreProcessingResponse {
                pre_processing_id: PreprocessingResponseId::PreProcessingId(item.response.id),
                connector_metadata: Some(connector_metadata),
                session_token: None,
                connector_response_reference_id: None,
            }),
            status,
            ..item.data
        })
    }
}

impl TryFrom<(&PaymentsAuthorizeRouterData, MinorUnit)> for ChargesRequest {
    type Error = error_stack::Report<ConnectorError>;

    fn try_from(data: (&PaymentsAuthorizeRouterData, MinorUnit)) -> Result<Self, Self::Error> {
        {
            let value = data.0;
            let amount = data.1;
            let order_id = value.connector_request_reference_id.clone();
            let meta_data = Some(get_transaction_metadata(
                value.request.metadata.clone().map(Into::into),
                order_id,
            ));
            Ok(Self {
                amount,
                currency: value.request.currency.to_string(),
                customer: Secret::new(value.get_connector_customer_id()?),
                source: Secret::new(value.get_preprocessing_id()?),
                meta_data,
            })
        }
    }
}

impl<F, T> TryFrom<ResponseRouterData<F, ChargesResponse, T, PaymentsResponseData>>
    for RouterData<F, T, PaymentsResponseData>
{
    type Error = error_stack::Report<ConnectorError>;
    fn try_from(
        item: ResponseRouterData<F, ChargesResponse, T, PaymentsResponseData>,
    ) -> Result<Self, Self::Error> {
        let connector_source_response = item.response.to_owned();
        let connector_metadata = connector_source_response
            .source
            .encode_to_value()
            .change_context(ConnectorError::ResponseHandlingFailed)?;
        let status = get_stripe_payment_status(item.response.status, item.data.status);
        let response = if is_payment_failure(status) {
            Err(hyperswitch_domain_models::router_data::ErrorResponse {
                code: item
                    .response
                    .failure_code
                    .unwrap_or_else(|| consts::NO_ERROR_CODE.to_string()),
                message: item
                    .response
                    .failure_message
                    .clone()
                    .unwrap_or_else(|| consts::NO_ERROR_MESSAGE.to_string()),
                reason: item.response.failure_message,
                status_code: item.http_code,
                attempt_status: Some(status),
                connector_transaction_id: Some(item.response.id),
                connector_response_reference_id: None,
                network_advice_code: None,
                network_decline_code: None,
                network_error_message: None,
                connector_metadata: None,
            })
        } else {
            Ok(PaymentsResponseData::TransactionResponse {
                resource_id: ResponseId::ConnectorTransactionId(item.response.id.clone()),
                redirection_data: Box::new(None),
                mandate_reference: Box::new(None),
                connector_metadata: Some(connector_metadata),
                network_txn_id: None,
                network_txn_link_id: None,
                connector_response_reference_id: Some(item.response.id.clone()),
                payment_account_reference: None,
                incremental_authorization_allowed: None,
                authentication_data: None,
                charges: None,
            })
        };

        Ok(Self {
            status,
            response,
            ..item.data
        })
    }
}

/// Stripe charge `outcome` object, shared by charge sync and the intent's `latest_charge`.
#[derive(Clone, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
pub struct StripeChargeOutcome {
    #[serde(rename = "type")]
    pub outcome_type: Option<String>,
    pub network_status: Option<String>,
    pub reason: Option<String>,
    pub risk_level: Option<String>,
    pub risk_score: Option<i32>,
    pub seller_message: Option<String>,
    pub advice_code: Option<String>,
    pub network_advice_code: Option<String>,
    pub network_decline_code: Option<String>,
    pub rule: Option<String>,
}

/// Stripe charge retrieve response, used when an attempt is tracked by a `ch_` charge id.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ChargeSyncResponse {
    pub id: String,
    pub status: StripePaymentStatus,
    pub payment_intent: Option<String>,
    pub amount_captured: Option<MinorUnit>,
    pub failure_code: Option<String>,
    pub failure_message: Option<String>,
    pub outcome: Option<StripeChargeOutcome>,
    pub payment_method_details: Option<StripePaymentMethodDetailsResponse>,
}

impl<F, T> TryFrom<ResponseRouterData<F, ChargeSyncResponse, T, PaymentsResponseData>>
    for RouterData<F, T, PaymentsResponseData>
{
    type Error = error_stack::Report<ConnectorError>;
    fn try_from(
        item: ResponseRouterData<F, ChargeSyncResponse, T, PaymentsResponseData>,
    ) -> Result<Self, Self::Error> {
        let status = get_stripe_payment_status(item.response.status, item.data.status);

        let resource_id = item
            .response
            .payment_intent
            .clone()
            .unwrap_or_else(|| item.response.id.clone());
        let outcome = item.response.outcome.clone();
        let response = if is_payment_failure(status) {
            Err(hyperswitch_domain_models::router_data::ErrorResponse {
                code: item
                    .response
                    .failure_code
                    .clone()
                    .unwrap_or_else(|| consts::NO_ERROR_CODE.to_string()),
                message: item
                    .response
                    .failure_message
                    .clone()
                    .unwrap_or_else(|| consts::NO_ERROR_MESSAGE.to_string()),
                reason: item.response.failure_message.clone(),
                status_code: item.http_code,
                attempt_status: Some(status),
                connector_transaction_id: Some(resource_id.clone()),
                connector_response_reference_id: Some(resource_id.clone()),
                network_advice_code: outcome.as_ref().and_then(|o| o.network_advice_code.clone()),
                network_decline_code: outcome
                    .as_ref()
                    .and_then(|o| o.network_decline_code.clone()),
                network_error_message: outcome.as_ref().and_then(|o| o.seller_message.clone()),
                connector_metadata: None,
            })
        } else {
            let payment_account_reference =
                item.response
                    .payment_method_details
                    .as_ref()
                    .and_then(|payment_method_details| match payment_method_details {
                        StripePaymentMethodDetailsResponse::Card { card } => {
                            card.payment_account_reference.clone()
                        }
                        _ => None,
                    });

            Ok(PaymentsResponseData::TransactionResponse {
                resource_id: ResponseId::ConnectorTransactionId(resource_id.clone()),
                redirection_data: Box::new(None),
                mandate_reference: Box::new(None),
                connector_metadata: None,
                network_txn_id: None,
                network_txn_link_id: None,
                connector_response_reference_id: Some(resource_id.clone()),
                payment_account_reference,
                incremental_authorization_allowed: None,
                authentication_data: None,
                charges: None,
            })
        };

        Ok(Self {
            status,
            response,
            amount_captured: item
                .response
                .amount_captured
                .map(|amount| amount.get_amount_as_i64()),
            minor_amount_captured: item.response.amount_captured,
            ..item.data
        })
    }
}

impl<F, T> TryFrom<ResponseRouterData<F, StripeTokenResponse, T, PaymentsResponseData>>
    for RouterData<F, T, PaymentsResponseData>
{
    type Error = error_stack::Report<ConnectorError>;
    fn try_from(
        item: ResponseRouterData<F, StripeTokenResponse, T, PaymentsResponseData>,
    ) -> Result<Self, Self::Error> {
        let token = item.response.id.clone().expose();
        Ok(Self {
            response: Ok(PaymentsResponseData::TokenizationResponse { token }),
            ..item.data
        })
    }
}

impl<F, T> TryFrom<ResponseRouterData<F, StripeCustomerResponse, T, PaymentsResponseData>>
    for RouterData<F, T, PaymentsResponseData>
{
    type Error = error_stack::Report<ConnectorError>;
    fn try_from(
        item: ResponseRouterData<F, StripeCustomerResponse, T, PaymentsResponseData>,
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            response: Ok(PaymentsResponseData::ConnectorCustomerResponse(
                ConnectorCustomerResponseData::new_with_customer_id(item.response.id),
            )),
            ..item.data
        })
    }
}

// #[cfg(test)]
// mod test_stripe_transformers {
//     use super::*;

//     #[test]
//     fn verify_transform_from_router_to_stripe_req() {
//         let router_req = PaymentsRequest {
//             amount: 100.0,
//             currency: "USD".to_string(),
//             ..Default::default()
//         };

//         let stripe_req = PaymentIntentRequest::from(router_req);

//         //metadata is generated everytime. So use the transformed struct to copy uuid

//         let stripe_req_expected = PaymentIntentRequest {
//             amount: 10000,
//             currency: "USD".to_string(),
//             statement_descriptor_suffix: None,
//             metadata_order_id: "Auto generate Order ID".to_string(),
//             metadata_txn_id: "Fetch from Merchant Account_Auto generate Order ID_1".to_string(),
//             metadata_txn_uuid: stripe_req.metadata_txn_uuid.clone(),
//             return_url: "Fetch Url from Merchant Account".to_string(),
//             confirm: false,
//             payment_method_types: "card".to_string(),
//             payment_method_data_type: "card".to_string(),
//             payment_method_data_card_number: None,
//             payment_method_data_card_exp_month: None,
//             payment_method_data_card_exp_year: None,
//             payment_method_data_card_cvc: None,
//             description: None,
//         };
//         assert_eq!(stripe_req_expected, stripe_req);
//     }
// }

#[derive(Debug, Deserialize)]
pub struct WebhookEventDataResource {
    pub object: Value,
}

#[derive(Debug, Deserialize)]
pub struct WebhookEventObjectResource {
    pub data: WebhookEventDataResource,
}

#[derive(Debug, Deserialize)]
pub struct WebhookEvent {
    #[serde(rename = "type")]
    pub event_type: WebhookEventType,
    #[serde(rename = "data")]
    pub event_data: WebhookEventData,
}

#[derive(Debug, Deserialize)]
pub struct WebhookEventTypeBody {
    #[serde(rename = "type")]
    pub event_type: WebhookEventType,
    #[serde(rename = "data")]
    pub event_data: WebhookStatusData,
}

#[derive(Debug, Deserialize)]
pub struct WebhookEventData {
    #[serde(rename = "object")]
    pub event_object: WebhookEventObjectData,
}

#[derive(Debug, Deserialize)]
pub struct WebhookStatusData {
    #[serde(rename = "object")]
    pub event_object: WebhookStatusObjectData,
}

#[derive(Debug, Deserialize)]
pub struct WebhookStatusObjectData {
    pub status: Option<WebhookEventStatus>,
    pub payment_method_details: Option<WebhookPaymentMethodDetails>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebhookPaymentMethodType {
    AchCreditTransfer,
    MultibancoBankTransfers,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Deserialize)]
pub struct WebhookPaymentMethodDetails {
    #[serde(rename = "type")]
    pub payment_method: WebhookPaymentMethodType,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebhookEventObjectData {
    pub id: String,
    pub object: WebhookEventObjectType,
    pub amount: Option<MinorUnit>,
    #[serde(default, deserialize_with = "convert_uppercase")]
    pub currency: enums::Currency,
    pub payment_intent: Option<String>,
    pub client_secret: Option<Secret<String>>,
    pub reason: Option<String>,
    #[serde(with = "common_utils::custom_serde::timestamp")]
    pub created: PrimitiveDateTime,
    pub evidence_details: Option<EvidenceDetails>,
    pub status: Option<WebhookEventStatus>,
    pub metadata: Option<StripeMetadata>,
    pub last_payment_error: Option<ErrorDetails>,
    pub network_details: Option<StripeDisputeNetworkDetails>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StripeDisputeNetworkDetails {
    Visa {
        visa: Option<StripeVisaDisputeNetworkDetails>,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StripeVisaDisputeNetworkDetails {
    pub rapid_dispute_resolution: Option<bool>,
}

impl From<StripeDisputeNetworkDetails> for Option<common_types::disputes::AdditionalDetails> {
    fn from(network_details: StripeDisputeNetworkDetails) -> Self {
        match network_details {
            StripeDisputeNetworkDetails::Visa { visa } => visa
                .and_then(|visa| visa.rapid_dispute_resolution)
                .map(|applied| common_types::disputes::AdditionalDetails {
                    network_details: Some(common_types::disputes::DisputeNetworkDetails::Visa {
                        rapid_dispute_resolution: Some(
                            common_types::disputes::RapidDisputeResolution {
                                applied: primitive_wrappers::RapidDisputeResolutionAppliedBool::new(
                                    applied,
                                ),
                            },
                        ),
                    }),
                }),
            StripeDisputeNetworkDetails::Unknown => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, strum::Display)]
#[serde(rename_all = "snake_case")]
pub enum WebhookEventObjectType {
    PaymentIntent,
    Dispute,
    Charge,
    Source,
    Refund,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Deserialize)]
pub enum WebhookEventType {
    #[serde(rename = "payment_intent.payment_failed")]
    PaymentIntentFailed,
    #[serde(rename = "payment_intent.succeeded")]
    PaymentIntentSucceed,
    #[serde(rename = "charge.dispute.created")]
    DisputeCreated,
    #[serde(rename = "charge.dispute.closed")]
    DisputeClosed,
    #[serde(rename = "charge.dispute.updated")]
    DisputeUpdated,
    #[serde(rename = "charge.dispute.funds_reinstated")]
    ChargeDisputeFundsReinstated,
    #[serde(rename = "charge.dispute.funds_withdrawn")]
    ChargeDisputeFundsWithdrawn,
    #[serde(rename = "charge.expired")]
    ChargeExpired,
    #[serde(rename = "charge.failed")]
    ChargeFailed,
    #[serde(rename = "charge.pending")]
    ChargePending,
    #[serde(rename = "charge.captured")]
    ChargeCaptured,
    #[serde(rename = "charge.refund.updated")]
    ChargeRefundUpdated,
    #[serde(rename = "charge.succeeded")]
    ChargeSucceeded,
    #[serde(rename = "charge.updated")]
    ChargeUpdated,
    #[serde(rename = "charge.refunded")]
    ChargeRefunded,
    #[serde(rename = "payment_intent.canceled")]
    PaymentIntentCanceled,
    #[serde(rename = "payment_intent.created")]
    PaymentIntentCreated,
    #[serde(rename = "payment_intent.processing")]
    PaymentIntentProcessing,
    #[serde(rename = "payment_intent.requires_action")]
    PaymentIntentRequiresAction,
    #[serde(rename = "payment_intent.amount_capturable_updated")]
    PaymentIntentAmountCapturableUpdated,
    #[serde(rename = "source.chargeable")]
    SourceChargeable,
    #[serde(rename = "source.transaction.created")]
    SourceTransactionCreated,
    #[serde(rename = "payment_intent.partially_funded")]
    PaymentIntentPartiallyFunded,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, strum::Display, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum WebhookEventStatus {
    WarningNeedsResponse,
    WarningClosed,
    WarningUnderReview,
    Won,
    Lost,
    NeedsResponse,
    UnderReview,
    ChargeRefunded,
    Succeeded,
    RequiresPaymentMethod,
    RequiresConfirmation,
    RequiresAction,
    Processing,
    RequiresCapture,
    Canceled,
    Chargeable,
    Failed,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EvidenceDetails {
    #[serde(with = "common_utils::custom_serde::timestamp")]
    pub due_by: PrimitiveDateTime,
}

impl
    TryFrom<(
        &SetupMandateRouterData,
        enums::AuthenticationType,
        StripePaymentMethodType,
    )> for StripePaymentMethodData
{
    type Error = error_stack::Report<ConnectorError>;
    fn try_from(
        (item, auth_type, pm_type): (
            &SetupMandateRouterData,
            enums::AuthenticationType,
            StripePaymentMethodType,
        ),
    ) -> Result<Self, Self::Error> {
        let pm_data = &item.request.payment_method_data;
        match pm_data {
            PaymentMethodData::Card(ref ccard) => Ok(Self::try_from((
                StripeCardDetails::from(ccard),
                auth_type,
                None,
                item.request.request_incremental_authorization,
                None,
                None,
            ))?),
            PaymentMethodData::CardWithOptionalCVC(ref ccard) => Ok(Self::try_from((
                StripeCardDetails::from(ccard),
                auth_type,
                None,
                item.request.request_incremental_authorization,
                None,
                None,
            ))?),
            PaymentMethodData::PayLater(_) => Ok(Self::PayLater(StripePayLaterData {
                payment_method_data_type: pm_type,
            })),
            PaymentMethodData::BankRedirect(ref bank_redirect_data) => {
                Ok(Self::try_from(bank_redirect_data)?)
            }
            PaymentMethodData::Wallet(ref wallet_data) => Ok(Self::try_from((
                wallet_data,
                item.payment_method_token.clone(),
                auth_type,
            ))?),
            PaymentMethodData::BankDebit(bank_debit_data) => {
                let (_pm_type, bank_data) = get_bank_debit_data(bank_debit_data);

                Ok(Self::BankDebit(StripeBankDebitData {
                    bank_specific_data: bank_data,
                }))
            }
            PaymentMethodData::BankTransfer(bank_transfer_data) => match bank_transfer_data.deref()
            {
                payment_method_data::BankTransferData::AchBankTransfer {} => {
                    Ok(Self::BankTransfer(StripeBankTransferData::AchBankTransfer(
                        Box::new(AchTransferData {
                            payment_method_data_type: StripePaymentMethodType::CustomerBalance,
                            bank_transfer_type: StripeCreditTransferTypes::AchCreditTransfer,
                            payment_method_type: StripePaymentMethodType::CustomerBalance,
                            balance_funding_type: BankTransferType::BankTransfers,
                        }),
                    )))
                }
                payment_method_data::BankTransferData::MultibancoBankTransfer {} => Ok(
                    Self::BankTransfer(StripeBankTransferData::MultibancoBankTransfers(Box::new(
                        MultibancoTransferData {
                            payment_method_data_type: StripeCreditTransferTypes::Multibanco,
                            payment_method_type: StripeCreditTransferTypes::Multibanco,
                            email: item.get_billing_email()?,
                        },
                    ))),
                ),
                payment_method_data::BankTransferData::SepaBankTransfer {} => {
                    Ok(Self::BankTransfer(
                        StripeBankTransferData::SepaBankTransfer(Box::new(SepaBankTransferData {
                            payment_method_data_type: StripePaymentMethodType::CustomerBalance,
                            bank_transfer_type: BankTransferType::EuBankTransfer,
                            balance_funding_type: BankTransferType::BankTransfers,
                            payment_method_type: StripePaymentMethodType::CustomerBalance,
                            country: item.get_billing_country()?,
                        })),
                    ))
                }
                payment_method_data::BankTransferData::BacsBankTransfer { .. } => {
                    Ok(Self::BankTransfer(
                        StripeBankTransferData::BacsBankTransfers(Box::new(BacsBankTransferData {
                            payment_method_data_type: StripePaymentMethodType::CustomerBalance,
                            bank_transfer_type: BankTransferType::GbBankTransfer,
                            balance_funding_type: BankTransferType::BankTransfers,
                            payment_method_type: StripePaymentMethodType::CustomerBalance,
                        })),
                    ))
                }
                payment_method_data::BankTransferData::Pix { .. }
                | payment_method_data::BankTransferData::PixEmv {}
                | payment_method_data::BankTransferData::PixQr {}
                | payment_method_data::BankTransferData::PixAutomaticoPush { .. }
                | payment_method_data::BankTransferData::PixAutomaticoQr {}
                | payment_method_data::BankTransferData::Pse {}
                | payment_method_data::BankTransferData::PermataBankTransfer { .. }
                | payment_method_data::BankTransferData::BcaBankTransfer { .. }
                | payment_method_data::BankTransferData::BniVaBankTransfer { .. }
                | payment_method_data::BankTransferData::BriVaBankTransfer { .. }
                | payment_method_data::BankTransferData::CimbVaBankTransfer { .. }
                | payment_method_data::BankTransferData::DanamonVaBankTransfer { .. }
                | payment_method_data::BankTransferData::LocalBankTransfer { .. }
                | payment_method_data::BankTransferData::InstantBankTransfer {}
                | payment_method_data::BankTransferData::InstantBankTransferFinland {}
                | payment_method_data::BankTransferData::InstantBankTransferPoland {}
                | payment_method_data::BankTransferData::IndonesianBankTransfer { .. }
                | payment_method_data::BankTransferData::MandiriVaBankTransfer { .. } => {
                    Err(ConnectorError::NotImplemented(
                        get_unimplemented_payment_method_error_message("stripe"),
                    )
                    .into())
                }
            },
            PaymentMethodData::MandatePayment
            | PaymentMethodData::Crypto(_)
            | PaymentMethodData::Reward
            | PaymentMethodData::ExternalVaultProxy(_)
            | PaymentMethodData::RealTimePayment(_)
            | PaymentMethodData::MobilePayment(_)
            | PaymentMethodData::GiftCard(_)
            | PaymentMethodData::Upi(_)
            | PaymentMethodData::CardRedirect(_)
            | PaymentMethodData::Voucher(_)
            | PaymentMethodData::OpenBanking(_)
            | PaymentMethodData::CardToken(_)
            | PaymentMethodData::NetworkToken(_)
            | PaymentMethodData::CardDetailsForNetworkTransactionId(_)
            | PaymentMethodData::CardWithNetworkTokenDetails(_)
            | PaymentMethodData::CardWithLimitedDetails(_)
            | PaymentMethodData::DecryptedWalletTokenDetailsForNetworkTransactionId(_)
            | PaymentMethodData::NetworkTokenDetailsForNetworkTransactionId(_) => {
                Err(ConnectorError::NotImplemented(
                    get_unimplemented_payment_method_error_message("stripe"),
                ))?
            }
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct StripeGpayToken {
    pub id: String,
}

pub fn get_bank_transfer_request_data(
    req: &PaymentsAuthorizeRouterData,
    bank_transfer_data: &payment_method_data::BankTransferData,
    amount: MinorUnit,
) -> CustomResult<RequestContent, ConnectorError> {
    match bank_transfer_data {
        payment_method_data::BankTransferData::AchBankTransfer { .. }
        | payment_method_data::BankTransferData::MultibancoBankTransfer { .. } => {
            let req = ChargesRequest::try_from((req, amount))?;
            Ok(RequestContent::FormUrlEncoded(Box::new(req)))
        }
        _ => {
            let req = PaymentIntentRequest::try_from((req, amount))?;
            Ok(RequestContent::FormUrlEncoded(Box::new(req)))
        }
    }
}

#[derive(Debug, Serialize)]
pub struct StripeFileRequest {
    pub purpose: &'static str,
    #[serde(skip)]
    pub file: Vec<u8>,
    #[serde(skip)]
    pub file_key: String,
    #[serde(skip)]
    pub file_type: String,
}

pub fn construct_file_upload_request(
    file_upload_router_data: UploadFileRouterData,
) -> CustomResult<RequestContent, ConnectorError> {
    let request = file_upload_router_data.request;
    let stripe_file_request = StripeFileRequest {
        purpose: "dispute_evidence",
        file: request.file.clone(),
        file_key: request.file_key.clone(),
        file_type: request.file_type.to_string(),
    };
    let mut multipart = reqwest::multipart::Form::new();
    multipart = multipart.text("purpose", "dispute_evidence");
    let file_data = reqwest::multipart::Part::bytes(request.file)
        .file_name(request.file_key)
        .mime_str(request.file_type.as_ref())
        .map_err(|_| ConnectorError::RequestEncodingFailed)?;
    multipart = multipart.part("file", file_data);
    Ok(RequestContent::FormData((
        multipart,
        Box::new(stripe_file_request),
    )))
}

#[derive(Debug, Deserialize, Serialize)]
pub struct FileUploadResponse {
    #[serde(rename = "id")]
    pub file_id: String,
}

#[derive(Debug, Serialize)]
pub struct Evidence {
    #[serde(rename = "evidence[access_activity_log]")]
    pub access_activity_log: Option<String>,
    #[serde(rename = "evidence[billing_address]")]
    pub billing_address: Option<Secret<String>>,
    #[serde(rename = "evidence[cancellation_policy]")]
    pub cancellation_policy: Option<String>,
    #[serde(rename = "evidence[cancellation_policy_disclosure]")]
    pub cancellation_policy_disclosure: Option<String>,
    #[serde(rename = "evidence[cancellation_rebuttal]")]
    pub cancellation_rebuttal: Option<String>,
    #[serde(rename = "evidence[customer_communication]")]
    pub customer_communication: Option<String>,
    #[serde(rename = "evidence[customer_email_address]")]
    pub customer_email_address: Option<Secret<String, pii::EmailStrategy>>,
    #[serde(rename = "evidence[customer_name]")]
    pub customer_name: Option<Secret<String>>,
    #[serde(rename = "evidence[customer_purchase_ip]")]
    pub customer_purchase_ip: Option<Secret<String, pii::IpAddress>>,
    #[serde(rename = "evidence[customer_signature]")]
    pub customer_signature: Option<Secret<String>>,
    #[serde(rename = "evidence[product_description]")]
    pub product_description: Option<String>,
    #[serde(rename = "evidence[receipt]")]
    pub receipt: Option<Secret<String>>,
    #[serde(rename = "evidence[refund_policy]")]
    pub refund_policy: Option<String>,
    #[serde(rename = "evidence[refund_policy_disclosure]")]
    pub refund_policy_disclosure: Option<String>,
    #[serde(rename = "evidence[refund_refusal_explanation]")]
    pub refund_refusal_explanation: Option<String>,
    #[serde(rename = "evidence[service_date]")]
    pub service_date: Option<String>,
    #[serde(rename = "evidence[service_documentation]")]
    pub service_documentation: Option<String>,
    #[serde(rename = "evidence[shipping_address]")]
    pub shipping_address: Option<Secret<String>>,
    #[serde(rename = "evidence[shipping_carrier]")]
    pub shipping_carrier: Option<String>,
    #[serde(rename = "evidence[shipping_date]")]
    pub shipping_date: Option<String>,
    #[serde(rename = "evidence[shipping_documentation]")]
    pub shipping_documentation: Option<Secret<String>>,
    #[serde(rename = "evidence[shipping_tracking_number]")]
    pub shipping_tracking_number: Option<Secret<String>>,
    #[serde(rename = "evidence[uncategorized_file]")]
    pub uncategorized_file: Option<String>,
    #[serde(rename = "evidence[uncategorized_text]")]
    pub uncategorized_text: Option<String>,
    pub submit: bool,
}

// Mandates for bank redirects - ideal happens through sepa direct debit in stripe
fn mandatory_parameters_for_sepa_bank_debit_mandates(
    billing_details: &Option<StripeBillingAddress>,
    is_customer_initiated_mandate_payment: Option<bool>,
) -> Result<StripeBillingAddress, ConnectorError> {
    let billing_name = billing_details
        .clone()
        .and_then(|billing_data| billing_data.name.clone());

    let billing_email = billing_details
        .clone()
        .and_then(|billing_data| billing_data.email.clone());
    match is_customer_initiated_mandate_payment {
        Some(true) => Ok(StripeBillingAddress {
            name: Some(billing_name.ok_or(ConnectorError::MissingRequiredField {
                field_name: "billing_name".into(),
            })?),

            email: Some(billing_email.ok_or(ConnectorError::MissingRequiredField {
                field_name: "billing_email".into(),
            })?),
            ..StripeBillingAddress::default()
        }),
        Some(false) | None => Ok(StripeBillingAddress {
            name: billing_name,
            email: billing_email,
            ..StripeBillingAddress::default()
        }),
    }
}

impl TryFrom<&SubmitEvidenceRouterData> for Evidence {
    type Error = error_stack::Report<ConnectorError>;
    fn try_from(item: &SubmitEvidenceRouterData) -> Result<Self, Self::Error> {
        let submit_evidence_request_data = item.request.clone();
        Ok(Self {
            access_activity_log: submit_evidence_request_data.access_activity_log,
            billing_address: submit_evidence_request_data
                .billing_address
                .map(Secret::new),
            cancellation_policy: submit_evidence_request_data.cancellation_policy_provider_file_id,
            cancellation_policy_disclosure: submit_evidence_request_data
                .cancellation_policy_disclosure,
            cancellation_rebuttal: submit_evidence_request_data.cancellation_rebuttal,
            customer_communication: submit_evidence_request_data
                .customer_communication_provider_file_id,
            customer_email_address: submit_evidence_request_data.customer_email_address,
            customer_name: submit_evidence_request_data.customer_name.map(Secret::new),
            customer_purchase_ip: submit_evidence_request_data
                .customer_purchase_ip
                .map(Secret::new),
            customer_signature: submit_evidence_request_data
                .customer_signature_provider_file_id
                .map(Secret::new),
            product_description: submit_evidence_request_data.product_description,
            receipt: submit_evidence_request_data
                .receipt_provider_file_id
                .map(Secret::new),
            refund_policy: submit_evidence_request_data.refund_policy_provider_file_id,
            refund_policy_disclosure: submit_evidence_request_data.refund_policy_disclosure,
            refund_refusal_explanation: submit_evidence_request_data.refund_refusal_explanation,
            service_date: submit_evidence_request_data.service_date,
            service_documentation: submit_evidence_request_data
                .service_documentation_provider_file_id,
            shipping_address: submit_evidence_request_data
                .shipping_address
                .map(Secret::new),
            shipping_carrier: submit_evidence_request_data.shipping_carrier,
            shipping_date: submit_evidence_request_data.shipping_date,
            shipping_documentation: submit_evidence_request_data
                .shipping_documentation_provider_file_id
                .map(Secret::new),
            shipping_tracking_number: submit_evidence_request_data
                .shipping_tracking_number
                .map(Secret::new),
            uncategorized_file: submit_evidence_request_data.uncategorized_file_provider_file_id,
            uncategorized_text: submit_evidence_request_data.uncategorized_text,
            submit: true,
        })
    }
}

#[derive(Debug, Deserialize, Serialize)]
pub struct DisputeObj {
    #[serde(rename = "id")]
    pub dispute_id: Option<String>,
    pub status: String,
}

fn get_transaction_metadata(
    merchant_metadata: Option<Secret<Value>>,
    order_id: String,
) -> HashMap<String, String> {
    let mut meta_data = HashMap::from([("metadata[order_id]".to_string(), order_id)]);
    if let Some(metadata) = merchant_metadata {
        let hashmap: HashMap<String, Value> =
            serde_json::from_str(&metadata.peek().to_string()).unwrap_or(HashMap::new());

        for (key, value) in hashmap {
            let metadata_value = match value {
                Value::String(string_value) => string_value,
                value_data => value_data.to_string(),
            };
            meta_data.insert(format!("metadata[{key}]"), metadata_value);
        }
    };
    meta_data
}

fn get_stripe_payments_response_data(
    response: &Option<ErrorDetails>,
    http_code: u16,
    response_id: String,
) -> Box<Result<PaymentsResponseData, hyperswitch_domain_models::router_data::ErrorResponse>> {
    let (code, error_message) = match response {
        Some(error_details) => (
            error_details
                .code
                .to_owned()
                .unwrap_or_else(|| consts::NO_ERROR_CODE.to_string()),
            error_details
                .message
                .to_owned()
                .unwrap_or_else(|| consts::NO_ERROR_MESSAGE.to_string()),
        ),
        None => (
            consts::NO_ERROR_CODE.to_string(),
            consts::NO_ERROR_MESSAGE.to_string(),
        ),
    };

    Box::new(Err(hyperswitch_domain_models::router_data::ErrorResponse {
        code,
        message: error_message.clone(),
        reason: response.clone().and_then(|res| {
            res.decline_code
                .clone()
                .map(|decline_code| {
                    format!("message - {error_message}, decline_code - {decline_code}")
                })
                .or(Some(error_message.clone()))
        }),
        status_code: http_code,
        attempt_status: None,
        connector_transaction_id: Some(response_id),
        connector_response_reference_id: None,
        network_advice_code: response
            .as_ref()
            .and_then(|res| res.network_advice_code.clone()),
        network_decline_code: response
            .as_ref()
            .and_then(|res| res.network_decline_code.clone()),
        network_error_message: response
            .as_ref()
            .and_then(|res| res.decline_code.clone().or(res.advice_code.clone())),
        connector_metadata: None,
    }))
}

pub(super) fn transform_headers_for_connect_platform(
    charge_type: PaymentChargeType,
    transfer_account_id: String,
    header: &mut Vec<(String, Maskable<String>)>,
) {
    if let PaymentChargeType::Stripe(StripeChargeType::Direct) = charge_type {
        let mut customer_account_header = vec![(
            STRIPE_COMPATIBLE_CONNECT_ACCOUNT.to_string(),
            transfer_account_id.into_masked(),
        )];
        header.append(&mut customer_account_header);
    }
}

pub fn construct_charge_response<T>(
    charge_id: String,
    request: &T,
) -> Option<common_types::payments::ConnectorChargeResponseData>
where
    T: SplitPaymentData,
{
    let charge_request = request.get_split_payment_data();
    if let Some(SplitPaymentsRequest::StripeSplitPayment(stripe_split_payment)) = charge_request {
        let stripe_charge_response = common_types::payments::StripeChargeResponseData {
            charge_id: Some(charge_id),
            charge_type: stripe_split_payment.charge_type,
            application_fees: stripe_split_payment.application_fees,
            transfer_account_id: stripe_split_payment.transfer_account_id,
            on_behalf_of: stripe_split_payment.on_behalf_of,
        };
        Some(
            common_types::payments::ConnectorChargeResponseData::StripeSplitPayment(
                stripe_charge_response,
            ),
        )
    } else {
        None
    }
}

#[cfg(test)]
mod tests;
