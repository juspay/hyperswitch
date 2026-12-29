pub mod authentication;
pub mod fraud_check;
pub mod merchant_connector_webhook_management;
pub mod revenue_recovery;
pub mod subscriptions;
pub mod unified_authentication_service;
use api_models::payments::{
    AdditionalPaymentData, AddressDetails, ConnectorMetadata, RequestSurchargeDetails,
};
use common_enums;
use common_types::payments as common_payments_types;
use common_utils::{
    consts, errors,
    ext_traits::OptionExt,
    id_type, payout_method_utils, pii,
    types::{MinorUnit, SemanticVersion},
};
use diesel_models::{enums as storage_enums, types::OrderDetailsWithAmount};
use error_stack::ResultExt;
use hyperswitch_masking::Secret;
use serde::{Deserialize, Serialize};
use serde_with::serde_as;

use self::merchant_connector_webhook_management::ConnectorWebhookRegisterRequest;
use super::payment_method_data::PaymentMethodData;
#[cfg(feature = "payouts")]
use crate::payouts;
use crate::{
    address,
    errors::api_error_response::{ApiErrorResponse, NotImplementedMessage},
    mandates,
    payment_method_data::ExternalVaultPaymentMethodData,
    payments,
    router_data::{self, AccessTokenAuthenticationResponse, RouterData},
    router_flow_types as flows, router_response_types as response_types,
    vault::PaymentMethodCustomVaultingData,
};

/// Current flow information passed to the connector specifications trait
/// In order to make some decision about the preprocessing or alternate flow
#[derive(Clone, Debug, Serialize)]
pub enum CurrentFlowInfo {
    /// Authorize flow information
    Authorize {
        /// The authentication type being used
        auth_type: storage_enums::AuthenticationType,
        /// The payment authorize request data
        request_data: Box<PaymentsAuthorizeData>,
        /// The metadata configured at the merchant connector account level
        connector_meta_data: Option<pii::SecretSerdeValue>,
    },
    /// CompleteAuthorize flow information
    CompleteAuthorize {
        /// The authentication type being used
        auth_type: storage_enums::AuthenticationType,
        /// The payment authorize request data
        request_data: Box<CompleteAuthorizeData>,
        /// The payment method that is used
        payment_method: Option<common_enums::PaymentMethod>,
    },
    /// SetupMandate flow information
    SetupMandate {
        /// The authentication type being used
        auth_type: storage_enums::AuthenticationType,
        /// The payment setup mandate request data
        request_data: Box<SetupMandateRequestData>,
    },
    Psync {
        /// The payment setup mandate request data
        request_data: Box<PaymentsSyncData>,
    },
    /// UpdatePostConfirm flow information
    UpdatePostConfirm {
        /// The payment update post confirm request data
        request_data: Box<PaymentsUpdatePostConfirmData>,
    },
    /// Pre-authorize void flow information
    PreAuthorizeVoid {
        /// The payment method type used for the payment
        payment_method_type: Option<common_enums::PaymentMethodType>,
        /// The current payment attempt status
        attempt_status: storage_enums::AttemptStatus,
        /// Whether this is a merchant-initiated transaction
        is_mit_payment: bool,
    },
    ConnectorWebhookRegister {
        /// The payment setup mandate request data
        request_data: Box<ConnectorWebhookRegisterRequest>,
    },
    /// Connector execute flow.
    Execute,
    /// Payment-method-scoped connector mandate revoke flow information.
    ConnectorMandateRevoke {
        /// Payment-method type associated with the stored connector mandate.
        payment_method_type: Option<common_enums::PaymentMethodType>,
        /// Present when the flow is scoped to a stored payment method.
        payment_method_id: Option<String>,
    },
}

impl CurrentFlowInfo {
    pub fn get_feature_metadata(&self) -> Option<api_models::payments::FeatureMetadata> {
        match self {
            Self::Authorize { request_data, .. } => request_data.feature_metadata.clone(),
            Self::CompleteAuthorize { .. } => None,
            Self::SetupMandate { .. } => None,
            Self::Psync { request_data } => request_data.feature_metadata.clone(),
            Self::UpdatePostConfirm { request_data } => request_data.feature_metadata.clone(),
            Self::PreAuthorizeVoid { .. } => None,
            Self::ConnectorWebhookRegister { .. } => None,
            Self::Execute => None,
            Self::ConnectorMandateRevoke { .. } => None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct PaymentsAuthorizeData {
    pub payment_method_data: PaymentMethodData,
    /// total amount (original_amount + surcharge_amount + tax_on_surcharge_amount)
    /// If connector supports separate field for surcharge amount, consider using below functions defined on `PaymentsAuthorizeData` to fetch original amount and surcharge amount separately
    /// ```text
    /// get_original_amount()
    /// get_surcharge_amount()
    /// get_tax_on_surcharge_amount()
    /// get_total_surcharge_amount() // returns surcharge_amount + tax_on_surcharge_amount
    /// ```
    pub amount: i64,
    pub order_tax_amount: Option<MinorUnit>,
    pub email: Option<pii::Email>,
    pub customer_name: Option<Secret<String>>,
    pub currency: storage_enums::Currency,
    pub confirm: bool,
    pub capture_method: Option<storage_enums::CaptureMethod>,
    pub router_return_url: Option<Secret<String>>,
    /// Router callback for connector notifications, with a token independent of browser callbacks.
    pub router_notification_url: Option<Secret<String>>,
    pub webhook_url: Option<Secret<String>>,
    pub complete_authorize_url: Option<Secret<String>>,
    // Mandates
    pub setup_future_usage: Option<storage_enums::FutureUsage>,
    pub mandate_id: Option<mandates::MandateIds>,
    pub off_session: Option<bool>,
    pub customer_acceptance: Option<common_payments_types::CustomerAcceptance>,
    pub setup_mandate_details: Option<mandates::MandateData>,
    pub browser_info: Option<BrowserInformation>,
    pub order_details: Option<Vec<OrderDetailsWithAmount>>,
    pub order_category: Option<String>,
    pub session_token: Option<String>,
    pub enrolled_for_3ds: bool,
    pub related_transaction_id: Option<String>,
    pub payment_experience: Option<storage_enums::PaymentExperience>,
    pub payment_method_type: Option<storage_enums::PaymentMethodType>,
    pub surcharge_details: Option<SurchargeDetails>,
    pub customer_id: Option<id_type::CustomerId>,
    pub request_incremental_authorization: bool,
    pub metadata: Option<serde_json::Value>,
    pub authentication_data: Option<AuthenticationData>,
    pub ucs_authentication_data: Option<UcsAuthenticationData>,
    /// Indicates whether a 3DS challenge must be forced for the transaction
    pub force_3ds_challenge: Option<bool>,
    pub request_extended_authorization:
        Option<common_types::primitive_wrappers::RequestExtendedAuthorizationBool>,
    pub split_payments: Option<common_types::payments::SplitPaymentsRequest>,

    // Guest customer fields
    pub guest_customer: Option<payments::GuestCustomer>,

    // New amount for amount frame work
    pub minor_amount: MinorUnit,

    /// Merchant's identifier for the payment/invoice. This will be sent to the connector
    /// if the connector provides support to accept multiple reference ids.
    /// In case the connector supports only one reference id, Hyperswitch's Payment ID will be sent as reference.
    pub merchant_order_reference_id: Option<String>,
    pub integrity_object: Option<AuthoriseIntegrityObject>,
    pub shipping_cost: Option<MinorUnit>,
    pub additional_payment_method_data: Option<AdditionalPaymentData>,
    pub merchant_account_id: Option<Secret<String>>,
    pub merchant_config_currency: Option<storage_enums::Currency>,
    pub connector_testing_data: Option<pii::SecretSerdeValue>,
    pub order_id: Option<String>,
    pub locale: Option<String>,
    pub payment_channel: Option<common_enums::PaymentChannel>,
    pub enable_partial_authorization:
        Option<common_types::primitive_wrappers::EnablePartialAuthorizationBool>,
    pub enable_overcapture: Option<common_types::primitive_wrappers::EnableOvercaptureBool>,
    pub is_stored_credential: Option<bool>,
    pub mit_category: Option<common_enums::MitCategory>,
    pub billing_descriptor: Option<common_types::payments::BillingDescriptor>,
    pub tokenization: Option<common_enums::Tokenization>,
    pub partner_merchant_identifier_details:
        Option<common_types::payments::PartnerMerchantIdentifierDetails>,
    pub feature_metadata: Option<api_models::payments::FeatureMetadata>,
    pub installment_details: Option<common_types::payments::InstallmentData>,
    // Contains the connector specific metadata coming from payments request
    pub connector_intent_metadata: Option<ConnectorMetadata>,
    /// Indicates whether this payment is an account funded transaction.
    pub is_account_funded_transaction: Option<bool>,
    pub recipient_details: Option<api_models::payments::RecipientDetails>,
    pub sender_details: Option<api_models::sender::SenderDetails>,
    /// The merchant's business country for this payment. Connectors use it for requirements that
    /// apply only to merchants in particular countries.
    pub business_country: Option<common_enums::CountryAlpha2>,
    pub enable_avs_check: Option<bool>,
    pub enable_account_name_verification: Option<bool>,
}

impl PaymentsAuthorizeData {
    pub fn is_connector_mandate(&self) -> bool {
        self.customer_acceptance.is_some()
            && matches!(
                self.setup_future_usage,
                Some(storage_enums::FutureUsage::OffSession)
            )
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ExternalVaultProxyPaymentsData {
    pub payment_method_data: ExternalVaultPaymentMethodData,
    pub connector_intent_metadata: Option<ConnectorMetadata>,
    /// total amount (original_amount + surcharge_amount + tax_on_surcharge_amount)
    /// If connector supports separate field for surcharge amount, consider using below functions defined on `PaymentsAuthorizeData` to fetch original amount and surcharge amount separately
    /// ```text
    /// get_original_amount()
    /// get_surcharge_amount()
    /// get_tax_on_surcharge_amount()
    /// get_total_surcharge_amount() // returns surcharge_amount + tax_on_surcharge_amount
    /// ```
    pub amount: i64,
    pub order_tax_amount: Option<MinorUnit>,
    pub email: Option<pii::Email>,
    pub customer_name: Option<Secret<String>>,
    pub currency: storage_enums::Currency,
    pub confirm: bool,
    pub statement_descriptor_suffix: Option<String>,
    pub statement_descriptor: Option<String>,
    pub capture_method: Option<storage_enums::CaptureMethod>,
    pub router_return_url: Option<Secret<String>>,
    pub webhook_url: Option<Secret<String>>,
    pub complete_authorize_url: Option<Secret<String>>,
    // Mandates
    pub setup_future_usage: Option<storage_enums::FutureUsage>,
    pub mandate_id: Option<mandates::MandateIds>,
    pub off_session: Option<bool>,
    pub customer_acceptance: Option<common_payments_types::CustomerAcceptance>,
    pub setup_mandate_details: Option<mandates::MandateData>,
    pub browser_info: Option<BrowserInformation>,
    pub order_details: Option<Vec<OrderDetailsWithAmount>>,
    pub order_category: Option<String>,
    pub session_token: Option<String>,
    pub enrolled_for_3ds: bool,
    pub related_transaction_id: Option<String>,
    pub payment_experience: Option<storage_enums::PaymentExperience>,
    pub payment_method_type: Option<storage_enums::PaymentMethodType>,
    pub surcharge_details: Option<SurchargeDetails>,
    pub customer_id: Option<id_type::CustomerId>,
    pub request_incremental_authorization: bool,
    pub metadata: Option<serde_json::Value>,
    pub authentication_data: Option<AuthenticationData>,
    pub request_extended_authorization:
        Option<common_types::primitive_wrappers::RequestExtendedAuthorizationBool>,
    pub split_payments: Option<common_types::payments::SplitPaymentsRequest>,

    // New amount for amount frame work
    pub minor_amount: MinorUnit,
    /// Merchant's identifier for the payment/invoice. This will be sent to the connector
    /// if the connector provides support to accept multiple reference ids.
    /// In case the connector supports only one reference id, Hyperswitch's Payment ID will be sent as reference.
    pub merchant_order_reference_id: Option<id_type::PaymentReferenceId>,
    pub integrity_object: Option<AuthoriseIntegrityObject>,
    pub shipping_cost: Option<MinorUnit>,
    pub additional_payment_method_data: Option<AdditionalPaymentData>,
    pub merchant_account_id: Option<Secret<String>>,
    pub merchant_config_currency: Option<storage_enums::Currency>,
    pub connector_testing_data: Option<pii::SecretSerdeValue>,
    pub order_id: Option<String>,
}

// Note: Integrity traits for ExternalVaultProxyPaymentsData are not implemented
// as they are not mandatory for this flow. The integrity_check field in RouterData
// will use Ok(()) as default, similar to other flows.

// Implement ConnectorCustomerData conversion for ExternalVaultProxy RouterData
impl
    TryFrom<
        &RouterData<
            flows::ExternalVaultProxy,
            ExternalVaultProxyPaymentsData,
            response_types::PaymentsResponseData,
        >,
    > for ConnectorCustomerData
{
    type Error = error_stack::Report<ApiErrorResponse>;

    fn try_from(
        data: &RouterData<
            flows::ExternalVaultProxy,
            ExternalVaultProxyPaymentsData,
            response_types::PaymentsResponseData,
        >,
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            email: data.request.email.clone(),
            payment_method_data: None, // External vault proxy doesn't use regular payment method data
            description: None,
            phone: None,
            name: data.request.customer_name.clone(),
            preprocessing_id: data.preprocessing_id.clone(),
            split_payments: data.request.split_payments.clone(),
            setup_future_usage: data.request.setup_future_usage,
            customer_acceptance: data.request.customer_acceptance.clone(),
            customer_id: None,
            billing_address: None,
            metadata: None,
            currency: Some(data.request.currency),
        })
    }
}
#[derive(Debug, Clone, Serialize)]
pub struct PaymentsPostSessionTokensData {
    // amount here would include amount, surcharge_amount and shipping_cost
    pub amount: MinorUnit,
    /// original amount sent by the merchant
    pub order_amount: MinorUnit,
    pub currency: storage_enums::Currency,
    pub capture_method: Option<storage_enums::CaptureMethod>,
    /// Merchant's identifier for the payment/invoice. This will be sent to the connector
    /// if the connector provides support to accept multiple reference ids.
    /// In case the connector supports only one reference id, Hyperswitch's Payment ID will be sent as reference.
    pub merchant_order_reference_id: Option<String>,
    pub shipping_cost: Option<MinorUnit>,
    pub setup_future_usage: Option<storage_enums::FutureUsage>,
    pub router_return_url: Option<Secret<String>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PaymentsUpdateMetadataData {
    pub metadata: Option<pii::SecretSerdeValue>,
    pub connector_transaction_id: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PaymentsUpdatePostConfirmData {
    pub feature_metadata: Option<api_models::payments::FeatureMetadata>,
    pub amount: Option<MinorUnit>,
    pub currency: storage_enums::Currency,
    pub connector_attempt_metadata: Option<serde_json::Value>,
    pub connector_transaction_id: String,
    pub description: Option<String>,
    pub billing_descriptor: Option<common_types::payments::BillingDescriptor>,
    pub billing_address: Option<AddressDetails>,
    pub metadata: Option<serde_json::Value>,
    pub merchant_order_reference_id: Option<String>,
    pub customer_document_details: Option<api_models::customers::CustomerDocumentDetails>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AuthoriseIntegrityObject {
    /// Authorise amount
    pub amount: MinorUnit,
    /// Authorise currency
    pub currency: storage_enums::Currency,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SyncIntegrityObject {
    /// Sync amount
    pub amount: Option<MinorUnit>,
    /// Sync currency
    pub currency: Option<storage_enums::Currency>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct PaymentsCaptureData {
    pub amount_to_capture: i64,
    pub currency: storage_enums::Currency,
    pub connector_transaction_id: String,
    pub payment_amount: i64,
    pub multiple_capture_data: Option<MultipleCaptureRequestData>,
    pub connector_meta: Option<serde_json::Value>,
    pub browser_info: Option<BrowserInformation>,
    pub metadata: Option<serde_json::Value>,
    // This metadata is used to store the metadata shared during the payment intent request.
    pub capture_method: Option<storage_enums::CaptureMethod>,
    pub split_payments: Option<common_types::payments::SplitPaymentsRequest>,
    // New amount for amount frame work
    pub minor_payment_amount: MinorUnit,
    pub minor_amount_to_capture: MinorUnit,
    pub order_tax_amount: Option<MinorUnit>,
    pub integrity_object: Option<CaptureIntegrityObject>,
    pub webhook_url: Option<Secret<String>>,
    pub merchant_order_reference_id: Option<String>,
    /// Whether the merchant is allowed to capture more than the originally authorized/requested
    /// amount for this payment. Used to avoid treating a legitimate overcapture as an integrity
    /// mismatch.
    pub is_overcapture_enabled: Option<common_types::primitive_wrappers::OvercaptureEnabledBool>,
    pub payment_method_data: Option<PaymentMethodData>,
    pub mandate_id: Option<mandates::MandateIds>,
    /// Original payment settlement metadata for operation validation.
    pub payment_feature_metadata: Option<api_models::payments::FeatureMetadata>,
    /// Feature metadata persisted for this operation.
    pub feature_metadata: Option<api_models::payments::CaptureFeatureMetadata>,
    // Contains the connector specific metadata coming from payments request
    pub connector_intent_metadata: Option<ConnectorMetadata>,
    /// Brand network transaction id returned by the original authorization
    pub network_transaction_id: Option<String>,
    /// Additional payment method data of the original authorization (auth code, payment checks,
    /// card network, ...). Never holds a card number, DPAN or cryptogram.
    pub additional_payment_method_data: Option<AdditionalPaymentData>,
    /// Network transaction link id returned by the original authorization (e.g. Mastercard TLID)
    pub network_transaction_link_id: Option<String>,
    /// Future usage the original payment set up
    pub setup_future_usage: Option<storage_enums::FutureUsage>,
    /// Customer acceptance given on the original payment
    pub customer_acceptance: Option<common_payments_types::CustomerAcceptance>,
    /// MIT category the original payment declared
    pub mit_category: Option<common_enums::MitCategory>,
    /// `off_session` value the original payment was sent with
    pub off_session: Option<bool>,
    /// Whether the original payment used a stored credential
    pub is_stored_credential: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CaptureIntegrityObject {
    /// capture amount
    pub capture_amount: Option<MinorUnit>,
    /// capture currency
    pub currency: storage_enums::Currency,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct PaymentsIncrementalAuthorizationData {
    pub total_amount: i64,
    pub additional_amount: i64,
    pub currency: storage_enums::Currency,
    pub reason: Option<String>,
    pub connector_transaction_id: String,
    pub connector_meta: Option<serde_json::Value>,
    pub payment_method_data: Option<PaymentMethodData>,
    pub mandate_id: Option<mandates::MandateIds>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct MultipleCaptureRequestData {
    pub capture_sequence: i16,
    pub capture_reference: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct AuthorizeSessionTokenData {
    pub amount_to_capture: Option<i64>,
    pub currency: storage_enums::Currency,
    pub connector_transaction_id: String,
    pub amount: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ConnectorCustomerData {
    pub description: Option<String>,
    pub email: Option<pii::Email>,
    pub phone: Option<Secret<String>>,
    pub name: Option<Secret<String>>,
    pub preprocessing_id: Option<String>,
    pub payment_method_data: Option<PaymentMethodData>,
    pub split_payments: Option<common_types::payments::SplitPaymentsRequest>,
    // Mandates
    pub setup_future_usage: Option<storage_enums::FutureUsage>,
    pub customer_acceptance: Option<common_payments_types::CustomerAcceptance>,
    pub customer_id: Option<id_type::CustomerId>,
    pub billing_address: Option<AddressDetails>,
    pub metadata: Option<Secret<serde_json::Value>>,
    pub currency: Option<storage_enums::Currency>,
}

impl TryFrom<SetupMandateRequestData> for ConnectorCustomerData {
    type Error = error_stack::Report<ApiErrorResponse>;
    fn try_from(data: SetupMandateRequestData) -> Result<Self, Self::Error> {
        Ok(Self {
            email: data.email,
            payment_method_data: Some(data.payment_method_data),
            description: None,
            phone: None,
            name: data.customer_name.clone(),
            preprocessing_id: None,
            split_payments: data.split_payments,
            setup_future_usage: data.setup_future_usage,
            customer_acceptance: data.customer_acceptance,
            customer_id: None,
            billing_address: None,
            metadata: data.metadata,
            currency: Some(data.currency),
        })
    }
}

impl TryFrom<SetupMandateRequestData> for PushNotificationRequestData {
    type Error = error_stack::Report<ApiErrorResponse>;

    fn try_from(data: SetupMandateRequestData) -> Result<Self, Self::Error> {
        Ok(Self {
            payment_method_data: Some(data.payment_method_data),
            feature_metadata: data.feature_metadata,
            mandate_id: data.mandate_id,
            amount: Some(data.amount),
        })
    }
}

impl TryFrom<PaymentsAuthorizeData> for PushNotificationRequestData {
    type Error = error_stack::Report<ApiErrorResponse>;

    fn try_from(data: PaymentsAuthorizeData) -> Result<Self, Self::Error> {
        Ok(Self {
            payment_method_data: Some(data.payment_method_data),
            feature_metadata: None,
            mandate_id: None,
            amount: None,
        })
    }
}

impl TryFrom<PaymentsAuthenticateData> for PushNotificationRequestData {
    type Error = error_stack::Report<ApiErrorResponse>;

    fn try_from(data: PaymentsAuthenticateData) -> Result<Self, Self::Error> {
        Ok(Self {
            payment_method_data: data.payment_method_data,
            feature_metadata: None,
            mandate_id: None,
            amount: None,
        })
    }
}

impl TryFrom<CompleteAuthorizeData> for PushNotificationRequestData {
    type Error = error_stack::Report<ApiErrorResponse>;

    fn try_from(data: CompleteAuthorizeData) -> Result<Self, Self::Error> {
        Ok(Self {
            payment_method_data: data.payment_method_data,
            feature_metadata: None,
            mandate_id: None,
            amount: None,
        })
    }
}

impl
    TryFrom<
        &RouterData<flows::Authorize, PaymentsAuthorizeData, response_types::PaymentsResponseData>,
    > for ConnectorCustomerData
{
    type Error = error_stack::Report<ApiErrorResponse>;

    fn try_from(
        data: &RouterData<
            flows::Authorize,
            PaymentsAuthorizeData,
            response_types::PaymentsResponseData,
        >,
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            email: data.request.email.clone(),
            payment_method_data: Some(data.request.payment_method_data.clone()),
            description: None,
            phone: None,
            name: data.request.customer_name.clone(),
            preprocessing_id: data.preprocessing_id.clone(),
            split_payments: data.request.split_payments.clone(),
            setup_future_usage: data.request.setup_future_usage,
            customer_acceptance: data.request.customer_acceptance.clone(),
            customer_id: None,
            billing_address: None,
            metadata: data.request.metadata.clone().map(Secret::new),
            currency: Some(data.request.currency),
        })
    }
}

impl TryFrom<&RouterData<flows::Session, PaymentsSessionData, response_types::PaymentsResponseData>>
    for ConnectorCustomerData
{
    type Error = error_stack::Report<ApiErrorResponse>;

    fn try_from(
        data: &RouterData<
            flows::Session,
            PaymentsSessionData,
            response_types::PaymentsResponseData,
        >,
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            email: data.request.email.clone(),
            payment_method_data: None,
            description: None,
            phone: None,
            name: data.request.customer_name.clone(),
            preprocessing_id: data.preprocessing_id.clone(),
            split_payments: None,
            setup_future_usage: None,
            customer_acceptance: None,
            customer_id: None,
            billing_address: None,
            metadata: None,
            currency: Some(data.request.currency),
        })
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct PaymentMethodTokenizationData {
    pub payment_method_data: PaymentMethodData,
    pub payment_method_type: Option<common_enums::PaymentMethodType>,
    pub browser_info: Option<BrowserInformation>,
    pub currency: storage_enums::Currency,
    pub amount: Option<i64>,
    pub split_payments: Option<common_types::payments::SplitPaymentsRequest>,
    pub customer_acceptance: Option<common_payments_types::CustomerAcceptance>,
    pub setup_future_usage: Option<storage_enums::FutureUsage>,
    pub setup_mandate_details: Option<mandates::MandateData>,
    pub mandate_id: Option<mandates::MandateIds>,
    pub router_return_url: Option<Secret<String>>,
    pub capture_method: Option<storage_enums::CaptureMethod>,
}

impl TryFrom<SetupMandateRequestData> for PaymentMethodTokenizationData {
    type Error = error_stack::Report<ApiErrorResponse>;

    fn try_from(data: SetupMandateRequestData) -> Result<Self, Self::Error> {
        Ok(Self {
            payment_method_data: data.payment_method_data,
            browser_info: data.browser_info,
            currency: data.currency,
            amount: Some(data.amount),
            split_payments: data.split_payments,
            customer_acceptance: data.customer_acceptance,
            setup_future_usage: data.setup_future_usage,
            setup_mandate_details: data.setup_mandate_details,
            mandate_id: data.mandate_id,
            payment_method_type: data.payment_method_type,
            router_return_url: data.router_return_url,
            capture_method: data.capture_method,
        })
    }
}
impl<F> From<&RouterData<F, PaymentsAuthorizeData, response_types::PaymentsResponseData>>
    for PaymentMethodTokenizationData
{
    fn from(
        data: &RouterData<F, PaymentsAuthorizeData, response_types::PaymentsResponseData>,
    ) -> Self {
        Self {
            payment_method_data: data.request.payment_method_data.clone(),
            browser_info: None,
            currency: data.request.currency,
            amount: Some(data.request.amount),
            split_payments: data.request.split_payments.clone(),
            customer_acceptance: data.request.customer_acceptance.clone(),
            setup_future_usage: data.request.setup_future_usage,
            setup_mandate_details: data.request.setup_mandate_details.clone(),
            mandate_id: data.request.mandate_id.clone(),
            payment_method_type: data.payment_method_type,
            router_return_url: None,
            capture_method: None,
        }
    }
}

impl TryFrom<PaymentsAuthorizeData> for PaymentMethodTokenizationData {
    type Error = error_stack::Report<ApiErrorResponse>;

    fn try_from(data: PaymentsAuthorizeData) -> Result<Self, Self::Error> {
        Ok(Self {
            payment_method_data: data.payment_method_data,
            browser_info: data.browser_info,
            currency: data.currency,
            amount: Some(data.amount),
            split_payments: data.split_payments.clone(),
            customer_acceptance: data.customer_acceptance,
            setup_future_usage: data.setup_future_usage,
            setup_mandate_details: data.setup_mandate_details,
            mandate_id: data.mandate_id,
            payment_method_type: data.payment_method_type,
            router_return_url: data.router_return_url,
            capture_method: data.capture_method,
        })
    }
}

impl TryFrom<CompleteAuthorizeData> for PaymentMethodTokenizationData {
    type Error = error_stack::Report<ApiErrorResponse>;

    fn try_from(data: CompleteAuthorizeData) -> Result<Self, Self::Error> {
        Ok(Self {
            payment_method_data: data
                .payment_method_data
                .get_required_value("payment_method_data")
                .change_context(ApiErrorResponse::MissingRequiredField {
                    field_name: "payment_method_data".into(),
                })?,
            browser_info: data.browser_info,
            currency: data.currency,
            amount: Some(data.amount),
            split_payments: None,
            customer_acceptance: data.customer_acceptance,
            setup_future_usage: data.setup_future_usage,
            setup_mandate_details: data.setup_mandate_details,
            mandate_id: data.mandate_id,
            payment_method_type: data.payment_method_type,
            router_return_url: data.router_return_url,
            capture_method: data.capture_method,
        })
    }
}

impl TryFrom<ExternalVaultProxyPaymentsData> for PaymentMethodTokenizationData {
    type Error = error_stack::Report<ApiErrorResponse>;

    fn try_from(_data: ExternalVaultProxyPaymentsData) -> Result<Self, Self::Error> {
        // TODO: External vault proxy payments should not use regular payment method tokenization
        // This needs to be implemented separately for external vault flows
        Err(ApiErrorResponse::NotImplemented {
            message: NotImplementedMessage::Reason(
                "External vault proxy tokenization not implemented".to_string(),
            ),
        }
        .into())
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct CreateOrderRequestData {
    pub minor_amount: MinorUnit,
    pub currency: storage_enums::Currency,
    pub payment_method_data: Option<PaymentMethodData>,
    pub order_details: Option<Vec<OrderDetailsWithAmount>>,
    pub webhook_url: Option<Secret<String>>,
    pub payment_method_type: Option<common_enums::PaymentMethodType>,
    pub router_return_url: Option<Secret<String>>,
    pub setup_mandate_details: Option<mandates::MandateData>,
    pub capture_method: Option<storage_enums::CaptureMethod>,
    /// Store-for-later intent of the payment this order is created for.
    /// Connectors that fix an order's reusability at creation time read it.
    pub setup_future_usage: Option<storage_enums::FutureUsage>,
}

impl CreateOrderRequestData {
    pub fn is_auto_capture(&self) -> bool {
        match self.capture_method {
            Some(storage_enums::CaptureMethod::Automatic)
            | Some(storage_enums::CaptureMethod::SequentialAutomatic)
            | None => true,
            Some(storage_enums::CaptureMethod::Manual)
            | Some(storage_enums::CaptureMethod::ManualMultiple)
            | Some(storage_enums::CaptureMethod::Scheduled) => false,
        }
    }
}

impl TryFrom<PaymentsAuthorizeData> for CreateOrderRequestData {
    type Error = error_stack::Report<ApiErrorResponse>;

    fn try_from(data: PaymentsAuthorizeData) -> Result<Self, Self::Error> {
        Ok(Self {
            payment_method_type: data.payment_method_type,
            minor_amount: data.minor_amount,
            currency: data.currency,
            payment_method_data: Some(data.payment_method_data),
            order_details: data.order_details,
            webhook_url: data.webhook_url,
            router_return_url: data.router_return_url,
            setup_mandate_details: data.setup_mandate_details,
            capture_method: data.capture_method,
            setup_future_usage: data.setup_future_usage,
        })
    }
}

impl TryFrom<ExternalVaultProxyPaymentsData> for CreateOrderRequestData {
    type Error = error_stack::Report<ApiErrorResponse>;

    fn try_from(data: ExternalVaultProxyPaymentsData) -> Result<Self, Self::Error> {
        Ok(Self {
            payment_method_type: data.payment_method_type,
            minor_amount: data.minor_amount,
            currency: data.currency,
            payment_method_data: None,
            order_details: data.order_details,
            webhook_url: data.webhook_url,
            router_return_url: data.router_return_url,
            setup_mandate_details: data.setup_mandate_details,
            capture_method: data.capture_method,
            setup_future_usage: data.setup_future_usage,
        })
    }
}

impl TryFrom<SetupMandateRequestData> for CreateOrderRequestData {
    type Error = error_stack::Report<ApiErrorResponse>;

    fn try_from(data: SetupMandateRequestData) -> Result<Self, Self::Error> {
        Ok(Self {
            minor_amount: data.minor_amount,
            currency: data.currency,
            payment_method_data: Some(data.payment_method_data),
            order_details: data.order_details,
            webhook_url: data.webhook_url,
            payment_method_type: data.payment_method_type,
            router_return_url: data.router_return_url,
            setup_mandate_details: data.setup_mandate_details,
            capture_method: data.capture_method,
            setup_future_usage: data.setup_future_usage,
        })
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct GiftCardBalanceCheckRequestData {
    pub payment_method_data: PaymentMethodData,
    pub currency: Option<storage_enums::Currency>,
    pub minor_amount: Option<MinorUnit>,
}

impl TryFrom<SetupMandateRequestData> for GiftCardBalanceCheckRequestData {
    type Error = error_stack::Report<ApiErrorResponse>;
    fn try_from(data: SetupMandateRequestData) -> Result<Self, Self::Error> {
        Ok(Self {
            payment_method_data: data.payment_method_data,
            currency: Some(data.currency),
            minor_amount: Some(data.minor_amount),
        })
    }
}

impl TryFrom<CompleteAuthorizeData> for GiftCardBalanceCheckRequestData {
    type Error = error_stack::Report<ApiErrorResponse>;
    fn try_from(data: CompleteAuthorizeData) -> Result<Self, Self::Error> {
        Ok(Self {
            payment_method_data: data
                .payment_method_data
                .get_required_value("payment_method_data")
                .change_context(ApiErrorResponse::MissingRequiredField {
                    field_name: "payment_method_data".into(),
                })?,
            currency: Some(data.currency),
            minor_amount: Some(data.minor_amount),
        })
    }
}

impl TryFrom<PaymentsAuthorizeData> for GiftCardBalanceCheckRequestData {
    type Error = error_stack::Report<ApiErrorResponse>;
    fn try_from(data: PaymentsAuthorizeData) -> Result<Self, Self::Error> {
        Ok(Self {
            payment_method_data: data.payment_method_data,
            currency: Some(data.currency),
            minor_amount: Some(data.minor_amount),
        })
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct PaymentsPreAuthenticateData {
    pub payment_method_data: PaymentMethodData,
    /// Connector order identifier, when an order was created before pre-authentication.
    /// Elavon PG's hosted-payment-page 3DS opens its payment session against the Order
    /// resource created by the preceding CreateOrder call, so the id has to reach this leg.
    pub order_id: Option<String>,
    pub amount: i64,
    pub email: Option<pii::Email>,
    pub capture_method: Option<storage_enums::CaptureMethod>,
    pub currency: Option<storage_enums::Currency>,
    pub payment_method_type: Option<storage_enums::PaymentMethodType>,
    pub router_return_url: Option<Secret<String>>,
    pub complete_authorize_url: Option<Secret<String>>,
    pub browser_info: Option<BrowserInformation>,
    pub enrolled_for_3ds: bool,
    pub customer_name: Option<Secret<String>>,
    pub metadata: Option<pii::SecretSerdeValue>,
    // New amount for amount frame work
    pub minor_amount: MinorUnit,
    pub webhook_url: Option<Secret<String>>,
}

impl TryFrom<PaymentsAuthorizeData> for PaymentsPreAuthenticateData {
    type Error = error_stack::Report<ApiErrorResponse>;

    fn try_from(data: PaymentsAuthorizeData) -> Result<Self, Self::Error> {
        Ok(Self {
            payment_method_data: data.payment_method_data,
            order_id: data.order_id,
            customer_name: data.customer_name,
            metadata: data.metadata.map(Secret::new),
            amount: data.amount,
            minor_amount: data.minor_amount,
            email: data.email,
            capture_method: data.capture_method,
            currency: Some(data.currency),
            payment_method_type: data.payment_method_type,
            router_return_url: data.router_return_url,
            complete_authorize_url: data.complete_authorize_url,
            browser_info: data.browser_info,
            enrolled_for_3ds: data.enrolled_for_3ds,
            webhook_url: data.webhook_url,
        })
    }
}

impl TryFrom<SetupMandateRequestData> for PaymentsPreAuthenticateData {
    type Error = error_stack::Report<ApiErrorResponse>;

    fn try_from(data: SetupMandateRequestData) -> Result<Self, Self::Error> {
        Ok(Self {
            payment_method_data: data.payment_method_data,
            // SetupMandate has no preceding order-create leg.
            order_id: None,
            customer_name: data.customer_name,
            metadata: data.metadata,
            amount: data.amount,
            minor_amount: data.minor_amount,
            email: data.email,
            capture_method: data.capture_method,
            currency: Some(data.currency),
            payment_method_type: data.payment_method_type,
            router_return_url: data.router_return_url,
            complete_authorize_url: data.complete_authorize_url,
            browser_info: data.browser_info,
            enrolled_for_3ds: data.enrolled_for_3ds,
            webhook_url: data.webhook_url,
        })
    }
}

impl TryFrom<PaymentsAuthorizeData> for PaymentsAuthenticateData {
    type Error = error_stack::Report<ApiErrorResponse>;

    fn try_from(data: PaymentsAuthorizeData) -> Result<Self, Self::Error> {
        let device_channel = Some(BrowserInformation::resolve_device_channel(
            data.browser_info.as_ref(),
        ));
        Ok(Self {
            payment_method_data: Some(data.payment_method_data),
            payment_method_type: data.payment_method_type,
            amount: Some(data.amount),
            minor_amount: Some(data.minor_amount),
            email: data.email,
            currency: Some(data.currency),
            complete_authorize_url: data.complete_authorize_url,
            browser_info: data.browser_info,
            redirect_response: None,
            capture_method: data.capture_method,
            // This is hard coded to None to avoid back and forth authentication_data conversion between UcsAuthenticationData and AuthenticationData.
            // This is handled within authentication_step function in authorize_flow.rs
            authentication_data: None,
            sdk_information: None,
            device_channel,
            webhook_url: data.webhook_url,
            force_3ds_challenge: data.force_3ds_challenge,
            router_return_url: data.router_return_url,
        })
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct PaymentsAuthenticateData {
    pub payment_method_data: Option<PaymentMethodData>,
    pub payment_method_type: Option<storage_enums::PaymentMethodType>,
    pub amount: Option<i64>,
    pub email: Option<pii::Email>,
    pub currency: Option<storage_enums::Currency>,
    pub complete_authorize_url: Option<Secret<String>>,
    pub browser_info: Option<BrowserInformation>,
    pub redirect_response: Option<CompleteAuthorizeRedirectResponse>,
    pub minor_amount: Option<MinorUnit>,
    pub capture_method: Option<storage_enums::CaptureMethod>,
    pub authentication_data: Option<UcsAuthenticationData>,
    pub sdk_information: Option<api_models::payments::SdkInformation>,
    pub device_channel: Option<api_models::payments::DeviceChannel>,
    pub webhook_url: Option<Secret<String>>,
    pub force_3ds_challenge: Option<bool>,
    /// Merchant return URL, forwarded to the authentication leg.
    pub router_return_url: Option<Secret<String>>,
}

impl TryFrom<CompleteAuthorizeData> for PaymentsAuthenticateData {
    type Error = error_stack::Report<ApiErrorResponse>;

    fn try_from(data: CompleteAuthorizeData) -> Result<Self, Self::Error> {
        let device_channel = Some(BrowserInformation::resolve_device_channel(
            data.browser_info.as_ref(),
        ));
        Ok(Self {
            payment_method_data: data.payment_method_data,
            payment_method_type: data.payment_method_type,
            amount: Some(data.amount),
            minor_amount: Some(data.minor_amount),
            email: data.email,
            currency: Some(data.currency),
            complete_authorize_url: data.complete_authorize_url,
            browser_info: data.browser_info,
            redirect_response: data.redirect_response,
            capture_method: data.capture_method,
            authentication_data: data.authentication_data,
            sdk_information: None,
            device_channel,
            webhook_url: None,
            force_3ds_challenge: data.force_3ds_challenge,
            router_return_url: data.router_return_url,
        })
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct PaymentsPostAuthenticateData {
    pub payment_method_data: Option<PaymentMethodData>,
    pub payment_method_type: Option<storage_enums::PaymentMethodType>,
    pub amount: Option<i64>,
    pub email: Option<pii::Email>,
    pub currency: Option<storage_enums::Currency>,
    pub capture_method: Option<storage_enums::CaptureMethod>,
    pub browser_info: Option<BrowserInformation>,
    pub connector_transaction_id: Option<String>,
    pub redirect_response: Option<CompleteAuthorizeRedirectResponse>,
    // New amount for amount frame work
    pub minor_amount: Option<MinorUnit>,
    pub metadata: Option<pii::SecretSerdeValue>,
    pub complete_authorize_url: Option<Secret<String>>,
    pub order_id: Option<String>,
}

impl TryFrom<CompleteAuthorizeData> for PaymentsPostAuthenticateData {
    type Error = error_stack::Report<ApiErrorResponse>;

    fn try_from(data: CompleteAuthorizeData) -> Result<Self, Self::Error> {
        Ok(Self {
            payment_method_type: data.payment_method_type,
            payment_method_data: data.payment_method_data,
            amount: Some(data.amount),
            minor_amount: Some(data.minor_amount),
            email: data.email,
            currency: Some(data.currency),
            capture_method: data.capture_method,
            browser_info: data.browser_info,
            connector_transaction_id: data.connector_transaction_id,
            redirect_response: data.redirect_response,
            metadata: data.connector_meta.map(Secret::new),
            complete_authorize_url: data.complete_authorize_url,
            order_id: data.order_id,
        })
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct PaymentsPostProcessingData {
    pub payment_method_data: PaymentMethodData,
    pub customer_id: Option<id_type::CustomerId>,
    pub connector_transaction_id: Option<String>,
    pub country: Option<common_enums::CountryAlpha2>,
    pub connector_meta_data: Option<pii::SecretSerdeValue>,
    pub header_payload: Option<payments::HeaderPayload>,
}

impl<F> TryFrom<RouterData<F, PaymentsAuthorizeData, response_types::PaymentsResponseData>>
    for PaymentsPostProcessingData
{
    type Error = error_stack::Report<ApiErrorResponse>;

    fn try_from(
        data: RouterData<F, PaymentsAuthorizeData, response_types::PaymentsResponseData>,
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            payment_method_data: data.request.payment_method_data,
            connector_transaction_id: match data.response {
                Ok(response_types::PaymentsResponseData::TransactionResponse {
                    resource_id: ResponseId::ConnectorTransactionId(id),
                    ..
                }) => Some(id.clone()),
                _ => None,
            },
            customer_id: data.request.customer_id,
            country: data
                .address
                .get_payment_billing()
                .and_then(|bl| bl.address.as_ref())
                .and_then(|address| address.country),
            connector_meta_data: data.connector_meta_data.clone(),
            header_payload: data.header_payload,
        })
    }
}
#[derive(Debug, Clone, Serialize)]
pub struct CompleteAuthorizeData {
    pub payment_method_data: Option<PaymentMethodData>,
    /// Non-sensitive payment method details stored on the attempt (e.g. wallet card network
    /// and last4), available when `payment_method_data` is not carried through a redirect.
    pub additional_payment_method_data: Option<AdditionalPaymentData>,
    pub amount: i64,
    pub email: Option<pii::Email>,
    pub currency: storage_enums::Currency,
    pub confirm: bool,
    pub statement_descriptor_suffix: Option<String>,
    pub capture_method: Option<storage_enums::CaptureMethod>,
    // Mandates
    pub setup_future_usage: Option<storage_enums::FutureUsage>,
    pub mandate_id: Option<mandates::MandateIds>,
    pub off_session: Option<bool>,
    pub setup_mandate_details: Option<mandates::MandateData>,
    pub redirect_response: Option<CompleteAuthorizeRedirectResponse>,
    pub browser_info: Option<BrowserInformation>,
    pub connector_transaction_id: Option<String>,
    pub connector_meta: Option<serde_json::Value>,
    pub complete_authorize_url: Option<Secret<String>>,
    pub metadata: Option<serde_json::Value>,
    pub customer_acceptance: Option<common_payments_types::CustomerAcceptance>,
    pub request_incremental_authorization: bool,
    pub authentication_data: Option<UcsAuthenticationData>,
    pub payment_method_type: Option<storage_enums::PaymentMethodType>,
    // New amount for amount frame work
    pub minor_amount: MinorUnit,
    pub merchant_account_id: Option<Secret<String>>,
    pub merchant_config_currency: Option<storage_enums::Currency>,
    pub threeds_method_comp_ind: Option<api_models::payments::ThreeDsCompletionIndicator>,
    pub is_stored_credential: Option<bool>,
    pub tokenization: Option<common_enums::Tokenization>,
    pub router_return_url: Option<Secret<String>>,
    pub merchant_order_reference_id: Option<String>,
    pub is_account_funded_transaction: Option<bool>,
    pub recipient_details: Option<api_models::payments::RecipientDetails>,
    pub sender_details: Option<api_models::sender::SenderDetails>,
    pub business_country: Option<common_enums::CountryAlpha2>,
    pub connector_intent_metadata: Option<ConnectorMetadata>,
    pub order_id: Option<String>,
    pub force_3ds_challenge: Option<bool>,
    pub customer_id: Option<id_type::CustomerId>,
    pub billing_descriptor: Option<common_types::payments::BillingDescriptor>,
    pub payment_channel: Option<common_enums::PaymentChannel>,
    pub enable_partial_authorization:
        Option<common_types::primitive_wrappers::EnablePartialAuthorizationBool>,
    pub order_details: Option<Vec<OrderDetailsWithAmount>>,
    pub enable_overcapture: Option<common_types::primitive_wrappers::EnableOvercaptureBool>,
    /// Payment feature metadata retained through redirect completion.
    pub feature_metadata: Option<api_models::payments::FeatureMetadata>,
    pub enable_account_name_verification: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CompleteAuthorizeRedirectResponse {
    pub params: Option<Secret<String>>,
    pub payload: Option<pii::SecretSerdeValue>,
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct PaymentsSyncData {
    //TODO : add fields based on the connector requirements
    pub connector_transaction_id: ResponseId,
    pub encoded_data: Option<String>,
    pub capture_method: Option<storage_enums::CaptureMethod>,
    pub connector_meta: Option<serde_json::Value>,
    pub connector_intent_metadata: Option<ConnectorMetadata>,
    pub sync_type: SyncRequestType,
    pub mandate_id: Option<mandates::MandateIds>,
    pub payment_method_type: Option<storage_enums::PaymentMethodType>,
    pub currency: storage_enums::Currency,
    pub payment_experience: Option<common_enums::PaymentExperience>,
    pub split_payments: Option<common_types::payments::SplitPaymentsRequest>,
    pub amount: MinorUnit,
    pub integrity_object: Option<SyncIntegrityObject>,
    pub connector_reference_id: Option<String>,
    pub setup_future_usage: Option<storage_enums::FutureUsage>,
    pub feature_metadata: Option<api_models::payments::FeatureMetadata>,
    pub connector_mandate_id: Option<String>,
    /// Whether partial authorization was enabled for this payment. Used to avoid treating a
    /// legitimately lower authorized amount as an integrity mismatch on sync.
    pub enable_partial_authorization:
        Option<common_types::primitive_wrappers::EnablePartialAuthorizationBool>,
    /// Whether overcapture was applied for this payment by the connector. Used to avoid treating
    /// a legitimate overcapture as an integrity mismatch on sync.
    pub is_overcapture_enabled: Option<common_types::primitive_wrappers::OvercaptureEnabledBool>,
}

#[derive(Debug, Default, Clone, Serialize)]
pub enum SyncRequestType {
    MultipleCaptureSync(Vec<String>),
    #[default]
    SinglePaymentSync,
}

#[derive(Debug, Clone, Serialize)]
pub struct PaymentsAuthorizeRetryData {
    pub connector_transaction_id: String,
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct PaymentsCancelData {
    pub amount: Option<i64>,
    pub currency: Option<storage_enums::Currency>,
    pub connector_transaction_id: String,
    pub cancellation_reason: Option<String>,
    pub connector_meta: Option<serde_json::Value>,
    pub browser_info: Option<BrowserInformation>,
    pub metadata: Option<serde_json::Value>,
    // This metadata is used to store the metadata shared during the payment intent request.

    // minor amount data for amount framework
    pub minor_amount: Option<MinorUnit>,
    pub webhook_url: Option<Secret<String>>,
    pub capture_method: Option<storage_enums::CaptureMethod>,
    pub split_payments: Option<common_types::payments::SplitPaymentsRequest>,
    pub merchant_order_reference_id: Option<String>,
    pub payment_method_type: Option<storage_enums::PaymentMethodType>,
    pub feature_metadata: Option<api_models::payments::FeatureMetadata>,
    pub payment_method_data: Option<PaymentMethodData>,
    pub mandate_id: Option<mandates::MandateIds>,
    /// Brand network transaction id returned by the original authorization
    pub network_transaction_id: Option<String>,
    /// Additional payment method data of the original authorization (auth code, payment checks,
    /// card network, ...). Never holds a card number, DPAN or cryptogram.
    pub additional_payment_method_data: Option<AdditionalPaymentData>,
    /// Network transaction link id returned by the original authorization (e.g. Mastercard TLID)
    pub network_transaction_link_id: Option<String>,
    /// Future usage the original payment set up
    pub setup_future_usage: Option<storage_enums::FutureUsage>,
    /// Customer acceptance given on the original payment
    pub customer_acceptance: Option<common_payments_types::CustomerAcceptance>,
    /// MIT category the original payment declared
    pub mit_category: Option<common_enums::MitCategory>,
    /// `off_session` value the original payment was sent with
    pub off_session: Option<bool>,
    /// Whether the original payment used a stored credential
    pub is_stored_credential: Option<bool>,
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct PaymentsCancelPostCaptureData {
    pub currency: Option<storage_enums::Currency>,
    pub connector_transaction_id: String,
    pub cancellation_reason: Option<String>,
    pub connector_meta: Option<serde_json::Value>,
    // minor amount data for amount framework
    pub minor_amount: Option<MinorUnit>,
    pub capture_method: Option<storage_enums::CaptureMethod>,
    pub payment_method_data: Option<PaymentMethodData>,
    pub mandate_id: Option<mandates::MandateIds>,
    /// Brand network transaction id returned by the original authorization
    pub network_transaction_id: Option<String>,
    /// Additional payment method data of the original authorization (auth code, payment checks,
    /// card network, ...). Never holds a card number, DPAN or cryptogram.
    pub additional_payment_method_data: Option<AdditionalPaymentData>,
    /// Network transaction link id returned by the original authorization (e.g. Mastercard TLID)
    pub network_transaction_link_id: Option<String>,
    /// Future usage the original payment set up
    pub setup_future_usage: Option<storage_enums::FutureUsage>,
    /// Customer acceptance given on the original payment
    pub customer_acceptance: Option<common_payments_types::CustomerAcceptance>,
    /// MIT category the original payment declared
    pub mit_category: Option<common_enums::MitCategory>,
    /// `off_session` value the original payment was sent with
    pub off_session: Option<bool>,
    /// Whether the original payment used a stored credential
    pub is_stored_credential: Option<bool>,
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct PaymentsCancelPostCaptureSyncData {
    pub currency: Option<storage_enums::Currency>,
    pub connector_payment_transaction_id: String,
    pub connector_post_capture_void_transaction_id: String,
    pub connector_meta: Option<pii::SecretSerdeValue>,
    // minor amount data for amount framework
    pub minor_amount: Option<MinorUnit>,
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct PaymentsPreAuthorizeCancelData {
    pub connector_transaction_id: String,
    pub connector_meta: Option<serde_json::Value>,
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct PaymentsExtendAuthorizationData {
    pub minor_amount: MinorUnit,
    pub currency: storage_enums::Currency,
    pub connector_transaction_id: String,
    pub connector_meta: Option<serde_json::Value>,
}

#[derive(Debug, Default, Clone)]
pub struct PaymentsRejectData {
    pub amount: Option<i64>,
    pub currency: Option<storage_enums::Currency>,
}

#[derive(Debug, Default, Clone)]
pub struct PaymentsApproveData {
    pub amount: Option<i64>,
    pub currency: Option<storage_enums::Currency>,
}

#[derive(Clone, Debug, Default, Serialize, serde::Deserialize)]
pub struct BrowserInformation {
    pub color_depth: Option<u8>,
    pub java_enabled: Option<bool>,
    pub java_script_enabled: Option<bool>,
    pub language: Option<String>,
    pub screen_height: Option<u32>,
    pub screen_width: Option<u32>,
    pub time_zone: Option<i32>,
    pub ip_address: Option<std::net::IpAddr>,
    pub accept_header: Option<String>,
    pub user_agent: Option<String>,
    pub os_type: Option<String>,
    pub os_version: Option<String>,
    pub device_model: Option<String>,
    pub accept_language: Option<String>,
    pub referer: Option<String>,
}

impl BrowserInformation {
    pub fn resolve_device_channel(
        browser_info: Option<&Self>,
    ) -> api_models::payments::DeviceChannel {
        match browser_info {
            Some(_) => api_models::payments::DeviceChannel::Browser,
            None => api_models::payments::DeviceChannel::App,
        }
    }
}

#[cfg(feature = "v2")]
impl From<common_utils::types::BrowserInformation> for BrowserInformation {
    fn from(value: common_utils::types::BrowserInformation) -> Self {
        Self {
            color_depth: value.color_depth,
            java_enabled: value.java_enabled,
            java_script_enabled: value.java_script_enabled,
            language: value.language,
            screen_height: value.screen_height,
            screen_width: value.screen_width,
            time_zone: value.time_zone,
            ip_address: value.ip_address,
            accept_header: value.accept_header,
            user_agent: value.user_agent,
            os_type: value.os_type,
            os_version: value.os_version,
            device_model: value.device_model,
            accept_language: value.accept_language,
            referer: value.referer,
        }
    }
}

#[cfg(feature = "v1")]
impl From<api_models::payments::BrowserInformation> for BrowserInformation {
    fn from(value: api_models::payments::BrowserInformation) -> Self {
        Self {
            color_depth: value.color_depth,
            java_enabled: value.java_enabled,
            java_script_enabled: value.java_script_enabled,
            language: value.language,
            screen_height: value.screen_height,
            screen_width: value.screen_width,
            time_zone: value.time_zone,
            ip_address: value.ip_address,
            accept_header: value.accept_header,
            user_agent: value.user_agent,
            os_type: value.os_type,
            os_version: value.os_version,
            device_model: value.device_model,
            accept_language: value.accept_language,
            referer: value.referer,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub enum ResponseId {
    ConnectorTransactionId(String),
    EncodedData(String),
    #[default]
    NoResponseId,
}
impl ResponseId {
    pub fn get_connector_transaction_id(
        &self,
    ) -> errors::CustomResult<String, errors::ValidationError> {
        match self {
            Self::ConnectorTransactionId(txn_id) => Ok(txn_id.to_string()),
            _ => Err(errors::ValidationError::IncorrectValueProvided {
                field_name: "connector_transaction_id".into(),
            })
            .attach_printable("Expected connector transaction ID not found"),
        }
    }
    pub fn get_optional_response_id(&self) -> Option<String> {
        match self {
            Self::ConnectorTransactionId(id) | Self::EncodedData(id) => Some(id.to_string()),
            Self::NoResponseId => None,
        }
    }
}

#[derive(Clone, Debug, serde::Deserialize, Serialize)]
pub struct SurchargeDetails {
    /// original_amount
    pub original_amount: MinorUnit,
    /// surcharge value
    pub surcharge: common_utils::types::Surcharge,
    /// tax on surcharge value
    pub tax_on_surcharge:
        Option<common_utils::types::Percentage<{ consts::SURCHARGE_PERCENTAGE_PRECISION_LENGTH }>>,
    /// surcharge amount for this payment
    pub surcharge_amount: MinorUnit,
    /// tax on surcharge amount for this payment
    pub tax_on_surcharge_amount: MinorUnit,
}

impl SurchargeDetails {
    pub fn get_total_surcharge_amount(&self) -> MinorUnit {
        self.surcharge_amount + self.tax_on_surcharge_amount
    }
}

#[cfg(feature = "v1")]
impl
    From<(
        &RequestSurchargeDetails,
        &payments::payment_attempt::PaymentAttempt,
    )> for SurchargeDetails
{
    fn from(
        (request_surcharge_details, payment_attempt): (
            &RequestSurchargeDetails,
            &payments::payment_attempt::PaymentAttempt,
        ),
    ) -> Self {
        let surcharge_amount = request_surcharge_details.surcharge_amount;
        let tax_on_surcharge_amount = request_surcharge_details.tax_amount.unwrap_or_default();
        Self {
            original_amount: payment_attempt.net_amount.get_order_amount(),
            surcharge: common_utils::types::Surcharge::Fixed(
                request_surcharge_details.surcharge_amount,
            ),
            tax_on_surcharge: None,
            surcharge_amount,
            tax_on_surcharge_amount,
        }
    }
}

#[cfg(feature = "v2")]
impl
    From<(
        &RequestSurchargeDetails,
        &payments::payment_attempt::PaymentAttempt,
    )> for SurchargeDetails
{
    fn from(
        (_request_surcharge_details, _payment_attempt): (
            &RequestSurchargeDetails,
            &payments::payment_attempt::PaymentAttempt,
        ),
    ) -> Self {
        todo!()
    }
}

/// Surcharge result from /eligibility, including connector errors, cached for /confirm.
/// The payment_method / payment_method_type carried here are the ones the surcharge
/// was calculated against; /confirm must match them before applying.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExternalSurchargeDetails {
    pub surcharge_amount: MinorUnit,
    pub tax_amount: Option<MinorUnit>,
    pub payment_method: common_enums::PaymentMethod,
    pub payment_method_type: Option<common_enums::PaymentMethodType>,
    pub external_surcharge_id: String,
    pub surcharge_percentage: Option<f64>,
    pub error_details: Option<common_types::payments::SurchargeErrorDetails>,
}

impl ExternalSurchargeDetails {
    pub fn matches_payment_method(
        &self,
        payment_method: Option<common_enums::PaymentMethod>,
        payment_method_type: Option<common_enums::PaymentMethodType>,
    ) -> bool {
        payment_method == Some(self.payment_method)
            && (self.payment_method_type.is_none()
                || self.payment_method_type == payment_method_type)
    }
}

#[cfg(feature = "v1")]
impl
    From<(
        &ExternalSurchargeDetails,
        &payments::payment_attempt::PaymentAttempt,
    )> for SurchargeDetails
{
    fn from(
        (external_surcharge_details, payment_attempt): (
            &ExternalSurchargeDetails,
            &payments::payment_attempt::PaymentAttempt,
        ),
    ) -> Self {
        let surcharge_amount = external_surcharge_details.surcharge_amount;
        let tax_on_surcharge_amount = external_surcharge_details.tax_amount.unwrap_or_default();
        Self {
            original_amount: payment_attempt.net_amount.get_order_amount(),
            surcharge: common_utils::types::Surcharge::Fixed(surcharge_amount),
            tax_on_surcharge: None,
            surcharge_amount,
            tax_on_surcharge_amount,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UcsAuthenticationData {
    pub eci: Option<String>,
    pub cavv: Option<Secret<String>>,
    pub threeds_server_transaction_id: Option<String>,
    pub message_version: Option<SemanticVersion>,
    pub ds_trans_id: Option<String>,
    pub acs_trans_id: Option<String>,
    pub trans_status: Option<common_enums::TransactionStatus>,
    pub transaction_id: Option<String>,
    pub ucaf_collection_indicator: Option<String>,
    pub challenge_code: Option<String>,
    pub challenge_cancel: Option<String>,
    pub challenge_code_reason: Option<String>,
    pub message_extension: Option<pii::SecretSerdeValue>,
    pub acs_signed_content: Option<String>,
    pub acs_reference_number: Option<String>,
    pub directory_server_id: Option<String>,
    pub scheme_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AuthenticationData {
    pub eci: Option<String>,
    pub cavv: Secret<String>,
    pub threeds_server_transaction_id: Option<String>,
    pub message_version: Option<SemanticVersion>,
    pub ds_trans_id: Option<String>,
    pub created_at: time::PrimitiveDateTime,
    pub challenge_code: Option<String>,
    pub challenge_cancel: Option<String>,
    pub challenge_code_reason: Option<String>,
    pub message_extension: Option<pii::SecretSerdeValue>,
    pub acs_trans_id: Option<String>,
    pub authentication_type: Option<common_enums::DecoupledAuthenticationType>,
    pub transaction_status: Option<common_enums::TransactionStatus>,
    pub cb_network_params: Option<api_models::payments::NetworkParams>,
    pub exemption_indicator: Option<common_enums::ExemptionIndicator>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct RefundsData {
    pub refund_id: String,
    pub connector_transaction_id: String,

    pub connector_refund_id: Option<String>,
    pub currency: storage_enums::Currency,
    /// Amount for the payment against which this refund is issued
    pub payment_amount: i64,

    pub reason: Option<String>,
    pub webhook_url: Option<Secret<String>>,
    /// Amount to be refunded
    pub refund_amount: i64,
    /// Arbitrary metadata required for refund
    pub connector_metadata: Option<serde_json::Value>,
    /// refund method
    pub refund_connector_metadata: Option<pii::SecretSerdeValue>,
    pub browser_info: Option<BrowserInformation>,
    /// Charges associated with the payment
    pub split_refunds: Option<SplitRefundsRequest>,

    // New amount for amount frame work
    pub minor_payment_amount: MinorUnit,
    pub minor_refund_amount: MinorUnit,
    pub integrity_object: Option<RefundIntegrityObject>,
    pub refund_status: storage_enums::RefundStatus,
    pub merchant_account_id: Option<Secret<String>>,
    pub merchant_config_currency: Option<storage_enums::Currency>,
    pub capture_method: Option<storage_enums::CaptureMethod>,
    pub additional_payment_method_data: Option<AdditionalPaymentData>,
    pub payment_method_data: Option<PaymentMethodData>,
    pub mandate_id: Option<mandates::MandateIds>,
    /// The `connector_request_reference_id` that was sent to the connector for the *original
    /// payment* this refund targets.
    ///
    /// `RouterData::connector_request_reference_id` identifies the refund itself, and
    /// `connector_transaction_id` holds the connector-generated identifier, so neither can be used
    /// by connectors that bind a refund to the merchant-side reference of the original payment.
    pub payment_connector_request_reference_id: Option<String>,
    /// Original payment settlement metadata for operation validation.
    pub payment_feature_metadata: Option<api_models::payments::FeatureMetadata>,
    /// Feature metadata persisted for this operation.
    pub feature_metadata: Option<api_models::refunds::RefundFeatureMetadata>,
    /// Brand network transaction id returned by the original authorization
    pub network_transaction_id: Option<String>,
    /// Network transaction link id returned by the original authorization (e.g. Mastercard TLID)
    pub network_transaction_link_id: Option<String>,
    /// Future usage the original payment set up
    pub setup_future_usage: Option<storage_enums::FutureUsage>,
    /// Customer acceptance given on the original payment
    pub customer_acceptance: Option<common_payments_types::CustomerAcceptance>,
    /// MIT category the original payment declared
    pub mit_category: Option<common_enums::MitCategory>,
    /// `off_session` value the original payment was sent with
    pub off_session: Option<bool>,
    /// Whether the original payment used a stored credential
    pub is_stored_credential: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct RefundIntegrityObject {
    /// refund currency
    pub currency: storage_enums::Currency,
    /// refund amount
    pub refund_amount: MinorUnit,
}

#[derive(Debug, serde::Deserialize, serde::Serialize, Clone)]
pub enum SplitRefundsRequest {
    StripeSplitRefund(StripeSplitRefund),
    AdyenSplitRefund(common_types::domain::AdyenSplitData),
    XenditSplitRefund(common_types::domain::XenditSplitSubMerchantData),
}

#[derive(Debug, serde::Deserialize, serde::Serialize, Clone)]
pub struct StripeSplitRefund {
    /// `None` when the Stripe charge id could not be resolved from the payment attempt. The
    /// refund is then issued against the payment intent instead, and the Connect routing is
    /// still derived from `transfer_account_id` and `charge_type`.
    pub charge_id: Option<String>,
    pub transfer_account_id: String,
    pub charge_type: api_models::enums::PaymentChargeType,
    pub options: ChargeRefundsOptions,
}

#[derive(Debug, serde::Deserialize, Clone)]
pub struct ChargeRefunds {
    pub charge_id: String,
    pub transfer_account_id: String,
    pub charge_type: api_models::enums::PaymentChargeType,
    pub options: ChargeRefundsOptions,
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, Serialize)]
pub enum ChargeRefundsOptions {
    Destination(DestinationChargeRefund),
    Direct(DirectChargeRefund),
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, Serialize)]
pub struct DirectChargeRefund {
    pub revert_platform_fee: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, Serialize)]
pub struct DestinationChargeRefund {
    pub revert_platform_fee: bool,
    pub revert_transfer: bool,
}

#[derive(Debug, Clone)]
pub struct AccessTokenAuthenticationRequestData {
    pub auth_creds: router_data::ConnectorAuthType,
}

impl TryFrom<router_data::ConnectorAuthType> for AccessTokenAuthenticationRequestData {
    type Error = ApiErrorResponse;
    fn try_from(connector_auth: router_data::ConnectorAuthType) -> Result<Self, Self::Error> {
        Ok(Self {
            auth_creds: connector_auth,
        })
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct AccessTokenRequestData {
    pub app_id: Secret<String>,
    pub id: Option<Secret<String>>,
    pub authentication_token: Option<AccessTokenAuthenticationResponse>,
    pub current_flow: Option<CurrentFlowInfo>,
    // Add more keys if required
}

// This is for backward compatibility
impl TryFrom<router_data::ConnectorAuthType> for AccessTokenRequestData {
    type Error = ApiErrorResponse;
    fn try_from(connector_auth: router_data::ConnectorAuthType) -> Result<Self, Self::Error> {
        match connector_auth {
            router_data::ConnectorAuthType::HeaderKey { api_key } => Ok(Self {
                app_id: api_key,
                id: None,
                authentication_token: None,
                current_flow: None,
            }),
            router_data::ConnectorAuthType::BodyKey { api_key, key1 } => Ok(Self {
                app_id: api_key,
                id: Some(key1),
                authentication_token: None,
                current_flow: None,
            }),
            router_data::ConnectorAuthType::SignatureKey { api_key, key1, .. } => Ok(Self {
                app_id: api_key,
                id: Some(key1),
                authentication_token: None,
                current_flow: None,
            }),
            router_data::ConnectorAuthType::MultiAuthKey { api_key, key1, .. } => Ok(Self {
                app_id: api_key,
                id: Some(key1),
                authentication_token: None,
                current_flow: None,
            }),
            router_data::ConnectorAuthType::CertificateAuth {
                certificate,
                private_key,
                ..
            } => Ok(Self {
                app_id: certificate,
                id: Some(private_key),
                authentication_token: None,
                current_flow: None,
            }),

            _ => Err(ApiErrorResponse::InvalidDataValue {
                field_name: "connector_account_details".into(),
            }),
        }
    }
}

impl
    TryFrom<(
        router_data::ConnectorAuthType,
        Option<AccessTokenAuthenticationResponse>,
        Option<CurrentFlowInfo>,
    )> for AccessTokenRequestData
{
    type Error = ApiErrorResponse;
    fn try_from(
        (connector_auth, authentication_token, current_flow): (
            router_data::ConnectorAuthType,
            Option<AccessTokenAuthenticationResponse>,
            Option<CurrentFlowInfo>,
        ),
    ) -> Result<Self, Self::Error> {
        let mut access_token_request_data = Self::try_from(connector_auth)?;
        access_token_request_data.authentication_token = authentication_token;
        access_token_request_data.current_flow = current_flow;
        Ok(access_token_request_data)
    }
}

#[derive(Default, Debug, Clone)]
pub struct AcceptDisputeRequestData {
    pub dispute_id: String,
    pub connector_dispute_id: String,
    pub dispute_status: storage_enums::DisputeStatus,
}

#[derive(Default, Debug, Clone)]
pub struct DefendDisputeRequestData {
    pub dispute_id: String,
    pub connector_dispute_id: String,
}

#[derive(Default, Debug, Clone)]
pub struct SubmitEvidenceRequestData {
    pub dispute_id: String,
    pub dispute_status: storage_enums::DisputeStatus,
    pub connector_dispute_id: String,
    pub access_activity_log: Option<String>,
    pub billing_address: Option<String>,
    //cancellation policy
    pub cancellation_policy: Option<Vec<u8>>,
    pub cancellation_policy_file_type: Option<String>,
    pub cancellation_policy_provider_file_id: Option<String>,
    pub cancellation_policy_disclosure: Option<String>,
    pub cancellation_rebuttal: Option<String>,
    //customer communication
    pub customer_communication: Option<Vec<u8>>,
    pub customer_communication_file_type: Option<String>,
    pub customer_communication_provider_file_id: Option<String>,
    pub customer_email_address: Option<Secret<String, pii::EmailStrategy>>,
    pub customer_name: Option<String>,
    pub customer_purchase_ip: Option<String>,
    //customer signature
    pub customer_signature: Option<Vec<u8>>,
    pub customer_signature_file_type: Option<String>,
    pub customer_signature_provider_file_id: Option<String>,
    //product description
    pub product_description: Option<String>,
    //receipts
    pub receipt: Option<Vec<u8>>,
    pub receipt_file_type: Option<String>,
    pub receipt_provider_file_id: Option<String>,
    //refund policy
    pub refund_policy: Option<Vec<u8>>,
    pub refund_policy_file_type: Option<String>,
    pub refund_policy_provider_file_id: Option<String>,
    pub refund_policy_disclosure: Option<String>,
    pub refund_refusal_explanation: Option<String>,
    //service docs
    pub service_date: Option<String>,
    pub service_documentation: Option<Vec<u8>>,
    pub service_documentation_file_type: Option<String>,
    pub service_documentation_provider_file_id: Option<String>,
    //shipping details docs
    pub shipping_address: Option<String>,
    pub shipping_carrier: Option<String>,
    pub shipping_date: Option<String>,
    pub shipping_documentation: Option<Vec<u8>>,
    pub shipping_documentation_file_type: Option<String>,
    pub shipping_documentation_provider_file_id: Option<String>,
    pub shipping_tracking_number: Option<String>,
    //invoice details
    pub invoice_showing_distinct_transactions: Option<Vec<u8>>,
    pub invoice_showing_distinct_transactions_file_type: Option<String>,
    pub invoice_showing_distinct_transactions_provider_file_id: Option<String>,
    //subscription details
    pub recurring_transaction_agreement: Option<Vec<u8>>,
    pub recurring_transaction_agreement_file_type: Option<String>,
    pub recurring_transaction_agreement_provider_file_id: Option<String>,
    //uncategorized details
    pub uncategorized_file: Option<Vec<u8>>,
    pub uncategorized_file_type: Option<String>,
    pub uncategorized_file_provider_file_id: Option<String>,
    pub uncategorized_text: Option<String>,
}

#[derive(Debug, Serialize, Clone)]
pub struct FetchDisputesRequestData {
    pub created_from: time::PrimitiveDateTime,
    pub created_till: time::PrimitiveDateTime,
}

#[derive(Clone, Debug)]
pub struct RetrieveFileRequestData {
    pub provider_file_id: String,
    pub connector_dispute_id: Option<String>,
}

#[serde_as]
#[derive(Clone, Debug, Serialize)]
pub struct UploadFileRequestData {
    pub file_key: String,
    #[serde(skip)]
    pub file: Vec<u8>,
    #[serde_as(as = "serde_with::DisplayFromStr")]
    pub file_type: mime::Mime,
    pub file_size: i32,
    pub dispute_id: String,
    pub connector_dispute_id: String,
}

#[cfg(feature = "payouts")]
#[derive(Debug, Clone, Serialize)]
pub struct PayoutsData {
    pub payout_id: id_type::PayoutId,
    pub amount: i64,
    pub connector_payout_id: Option<String>,
    pub destination_currency: storage_enums::Currency,
    pub source_currency: storage_enums::Currency,
    pub payout_type: Option<storage_enums::PayoutType>,
    pub entity_type: storage_enums::PayoutEntityType,
    pub customer_details: Option<CustomerDetails>,
    /// Payout party details converted from explicit sender input or parsed from legacy
    /// vendor metadata. Never persisted; only `sender_details` is stored on the payout row.
    pub vendor_details: Option<api_models::payouts::PayoutVendorAccountDetails>,
    /// The funding party supplied on the payout, forwarded to prism so connectors can consume
    /// the original sender identity.
    pub sender_details: Option<api_models::sender::SenderDetails>,

    // New minor amount for amount framework
    pub minor_amount: MinorUnit,
    pub priority: Option<storage_enums::PayoutSendPriority>,
    pub connector_transfer_method_id: Option<String>,
    pub webhook_url: Option<Secret<String>>,
    pub browser_info: Option<BrowserInformation>,
    /// The category of funds transfer to use when processing the payout.
    pub funds_transfer_type: Option<storage_enums::PayoutFundsTransferType>,
    /// The purpose for which the payout is being carried out.
    pub purpose: Option<storage_enums::PayoutPurpose>,
    /// Connector-generated state persisted on the payout attempt for later payout steps.
    pub payout_connector_metadata: Option<pii::SecretSerdeValue>,
    pub additional_payout_method_data: Option<payout_method_utils::AdditionalPayoutMethodData>,
    pub source_bank_data: Option<api_models::payouts::BankTransfer>,
    pub billing_descriptor: Option<common_types::payouts::PayoutsBillingDescriptor>,
    pub connector_eligibility_reference_id: Option<String>,
    /// Exclude replayable vault tokens from serialized router comparisons.
    #[serde(skip)]
    pub external_vault_pmd: Option<payouts::proxy::ExternalVaultPayoutMethodData>,
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct CustomerDetails {
    pub customer_id: Option<id_type::CustomerId>,
    pub name: Option<Secret<String, hyperswitch_masking::WithType>>,
    pub email: Option<pii::Email>,
    pub phone: Option<Secret<String, hyperswitch_masking::WithType>>,
    pub phone_country_code: Option<String>,
    pub tax_registration_id: Option<Secret<String, hyperswitch_masking::WithType>>,
    pub document_details: Option<api_models::customers::CustomerDocumentDetails>,
    pub date_of_birth: Option<Secret<time::Date>>,
}

impl CustomerDetails {
    pub fn get_customer_data(&self) -> Option<payments::payment_intent::CustomerData> {
        if self.name.is_some()
            || self.email.is_some()
            || self.phone.is_some()
            || self.phone_country_code.is_some()
            || self.tax_registration_id.is_some()
            || self.document_details.is_some()
            || self.date_of_birth.is_some()
        {
            Some(payments::payment_intent::CustomerData {
                name: self.name.clone(),
                email: self.email.clone(),
                phone: self.phone.clone(),
                phone_country_code: self.phone_country_code.clone(),
                tax_registration_id: self.tax_registration_id.clone(),
                customer_document_details: self.document_details.clone(),
                date_of_birth: self.date_of_birth.clone(),
            })
        } else {
            None
        }
    }
}

#[derive(Debug, Clone)]
pub struct VerifyWebhookSourceRequestData {
    pub webhook_headers: actix_web::http::header::HeaderMap,
    pub webhook_body: Vec<u8>,
    pub merchant_secret: api_models::webhooks::ConnectorWebhookSecrets,
    pub webhook_uri: http::Uri,
}

#[derive(Debug, Clone)]
pub struct MandateRevokeRequestData {
    pub connector_mandate_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PaymentsSessionData {
    pub amount: i64,
    pub currency: common_enums::Currency,
    pub country: Option<common_enums::CountryAlpha2>,
    pub capture_method: Option<storage_enums::CaptureMethod>,
    pub surcharge_details: Option<SurchargeDetails>,
    pub order_details: Option<Vec<OrderDetailsWithAmount>>,
    pub email: Option<pii::Email>,
    // Minor Unit amount for amount frame work
    pub minor_amount: MinorUnit,
    pub apple_pay_recurring_details: Option<api_models::payments::ApplePayRecurringPaymentRequest>,
    pub customer_name: Option<Secret<String>>,
    pub order_tax_amount: Option<MinorUnit>,
    pub shipping_cost: Option<MinorUnit>,
    pub metadata: Option<Secret<serde_json::Value>>,
    /// The specific payment method type for which the session token is being generated
    pub payment_method_type: Option<common_enums::PaymentMethodType>,
    pub payment_method: Option<common_enums::PaymentMethod>,
    pub split_payments: Option<common_types::payments::SplitPaymentsRequest>,
}

#[derive(Debug, Clone, Default)]
pub struct PaymentsTaxCalculationData {
    pub amount: MinorUnit,
    pub currency: storage_enums::Currency,
    pub shipping_cost: Option<MinorUnit>,
    pub order_details: Option<Vec<OrderDetailsWithAmount>>,
    pub shipping_address: address::Address,
}

/// Request data for calculating external surcharge
#[derive(Debug, Default, Clone)]
pub struct PaymentsSurchargeCalculationData {
    /// Amount in major units for surcharge calculation
    pub amount: MinorUnit,
    /// Currency for surcharge calculation
    pub currency: storage_enums::Currency,
    /// Billing region/postal code for regional fee calculation
    pub postal_code: Option<Secret<String>>,
    /// Card BIN (first 6-8 digits, also called nicn)
    pub card_iin: String,
    /// Previous connector surcharge ID for surcharge updates (optional, used when recalculating surcharge for an existing payment)
    pub previous_connector_surcharge_id: Option<String>,
    /// Country in ISO alpha-2 format (optional, defaults to USA)
    pub country: Option<common_enums::CountryAlpha2>,
    /// Strategy for surcharge application (optional, defaults to Apply)
    pub external_surcharge_strategy: Option<common_enums::SurchargeStrategy>,
}

#[derive(Debug, Clone)]
pub struct PaymentsCompleteSurchargeData {
    /// transaction ID from surcharge connectors
    pub external_surcharge_id: String,
    /// Merchant transaction ID (our attempt_id)
    pub merchant_transaction_id: Option<String>,
    /// Original order amount in minor units
    pub amount: Option<MinorUnit>,
}

#[derive(Clone, Debug, Serialize)]
pub struct PaymentsSurchargeRefundInitData {
    pub refund_id: String,
    pub original_surcharge_id: String,
    pub order_amount: MinorUnit,
    pub currency: common_enums::Currency,
}

#[derive(Clone, Debug, Serialize)]
pub struct PaymentsSurchargeRefundCompleteData {
    pub refund_id: String,
    pub connector_surcharge_refund_id: String,
}

#[derive(Debug, Clone)]
pub struct PaymentsCompleteRefundSurchrgeData {
    /// transaction ID from surcharge connectors
    pub external_surcharge_id: String,
    /// Currency for the refund amount
    pub currency: Option<storage_enums::Currency>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct SdkPaymentsSessionUpdateData {
    pub order_tax_amount: MinorUnit,
    // amount here would include amount, surcharge_amount, order_tax_amount and shipping_cost
    pub amount: MinorUnit,
    /// original amount sent by the merchant
    pub order_amount: MinorUnit,
    pub currency: storage_enums::Currency,
    pub session_id: Option<String>,
    pub shipping_cost: Option<MinorUnit>,
}

#[derive(Debug, Clone)]
pub struct SettlementSplitRequestData {
    pub splits: common_types::payments::SplitPaymentsRequest,
    pub currency: storage_enums::Currency,
}

impl TryFrom<PaymentsAuthorizeData> for SettlementSplitRequestData {
    type Error = error_stack::Report<ApiErrorResponse>;
    fn try_from(item: PaymentsAuthorizeData) -> Result<Self, Self::Error> {
        Ok(Self {
            splits: item
                .split_payments
                .get_required_value("split_payments")
                .change_context(ApiErrorResponse::MissingRequiredField {
                    field_name: "split_payments".into(),
                })?,
            currency: item.currency,
        })
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SetupMandateRequestData {
    pub currency: storage_enums::Currency,
    pub payment_method_data: PaymentMethodData,
    pub order_id: Option<String>,
    pub order_details: Option<Vec<OrderDetailsWithAmount>>,
    pub amount: i64,
    pub confirm: bool,
    pub customer_acceptance: Option<common_payments_types::CustomerAcceptance>,
    pub mandate_id: Option<mandates::MandateIds>,
    pub setup_future_usage: Option<storage_enums::FutureUsage>,
    pub off_session: Option<bool>,
    pub setup_mandate_details: Option<mandates::MandateData>,
    pub router_return_url: Option<Secret<String>>,
    pub webhook_url: Option<Secret<String>>,
    pub feature_metadata: Option<api_models::payments::FeatureMetadata>,
    pub browser_info: Option<BrowserInformation>,
    pub email: Option<pii::Email>,
    pub customer_name: Option<Secret<String>>,
    pub return_url: Option<String>,
    pub payment_method_type: Option<storage_enums::PaymentMethodType>,
    pub request_incremental_authorization: bool,
    pub metadata: Option<pii::SecretSerdeValue>,
    pub complete_authorize_url: Option<Secret<String>>,
    pub capture_method: Option<storage_enums::CaptureMethod>,
    pub enrolled_for_3ds: bool,
    pub related_transaction_id: Option<String>,

    // MinorUnit for amount framework
    pub minor_amount: MinorUnit,
    pub shipping_cost: Option<MinorUnit>,
    pub connector_testing_data: Option<pii::SecretSerdeValue>,
    pub customer_id: Option<id_type::CustomerId>,
    pub enable_partial_authorization:
        Option<common_types::primitive_wrappers::EnablePartialAuthorizationBool>,
    pub payment_channel: Option<storage_enums::PaymentChannel>,
    pub is_stored_credential: Option<bool>,
    pub billing_descriptor: Option<common_types::payments::BillingDescriptor>,
    pub split_payments: Option<common_types::payments::SplitPaymentsRequest>,
    pub tokenization: Option<common_enums::Tokenization>,
    pub partner_merchant_identifier_details:
        Option<common_types::payments::PartnerMerchantIdentifierDetails>,
    pub authentication_data: Option<AuthenticationData>,
    pub connector_intent_metadata: Option<ConnectorMetadata>,
    pub merchant_order_reference_id: Option<String>,
    pub mit_category: Option<common_enums::MitCategory>,
    pub is_account_funded_transaction: Option<bool>,
    pub recipient_details: Option<api_models::payments::RecipientDetails>,
    pub sender_details: Option<api_models::sender::SenderDetails>,
    /// The merchant's business country for this payment. Connectors use it for requirements that
    /// apply only to merchants in particular countries.
    pub business_country: Option<common_enums::CountryAlpha2>,
    pub enable_avs_check: Option<bool>,
    pub enable_account_name_verification: Option<bool>,
}

impl SetupMandateRequestData {
    pub fn is_connector_mandate(&self) -> bool {
        self.customer_acceptance.is_some()
            && matches!(
                self.setup_future_usage,
                Some(storage_enums::FutureUsage::OffSession)
            )
    }
}

#[derive(Debug, Clone)]
pub struct VaultRequestData {
    pub payment_method_vaulting_data: Option<PaymentMethodCustomVaultingData>,
    pub connector_vault_id: Option<String>,
    pub connector_customer_id: Option<String>,
    pub should_generate_multiple_tokens: Option<bool>,
    /// Storage type (persistent/volatile) for the vault session. `None` lets the connector apply
    /// its default. Used by the external vault (e.g. Hyperswitch Vault) session create flow.
    pub storage_type: Option<common_enums::StorageType>,
}

#[derive(Debug, Serialize, Clone)]
pub struct DisputeSyncData {
    pub dispute_id: String,
    pub connector_dispute_id: String,
}

/// Trait for request data types that carry an optional mandate_id.
/// Implemented by request types used in flows triggered after SetupMandate,
/// where the mandate_id from the SetupMandate response needs to be propagated.
pub trait MandateIdSettable {
    fn set_mandate_id(&mut self, mandate_id: mandates::MandateIds);
}

#[derive(Debug, Clone, Serialize)]
pub struct PushNotificationRequestData {
    pub payment_method_data: Option<PaymentMethodData>,
    pub feature_metadata: Option<api_models::payments::FeatureMetadata>,
    pub mandate_id: Option<mandates::MandateIds>,
    pub amount: Option<i64>,
}

impl MandateIdSettable for PushNotificationRequestData {
    fn set_mandate_id(&mut self, mandate_id: mandates::MandateIds) {
        self.mandate_id = Some(mandate_id);
    }
}

impl PushNotificationRequestData {
    pub fn get_connector_mandate_id(&self) -> Option<String> {
        self.mandate_id
            .as_ref()
            .and_then(|mandate_ids| match &mandate_ids.mandate_reference_id {
                Some(mandates::MandateReferenceId::ConnectorMandateId(connector_mandate_ids)) => {
                    connector_mandate_ids.get_connector_mandate_id()
                }
                Some(mandates::MandateReferenceId::NetworkMandateId(_))
                | Some(mandates::MandateReferenceId::NetworkTokenWithNTI(_))
                | Some(mandates::MandateReferenceId::CardWithLimitedData(_))
                | None => None,
            })
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct GenerateQrRequestData {
    pub amount: Option<i64>,
    pub mandate_id: Option<mandates::MandateIds>,
    pub feature_metadata: Option<api_models::payments::FeatureMetadata>,
}

impl MandateIdSettable for GenerateQrRequestData {
    fn set_mandate_id(&mut self, mandate_id: mandates::MandateIds) {
        self.mandate_id = Some(mandate_id);
    }
}

impl GenerateQrRequestData {
    pub fn get_connector_mandate_id(&self) -> Option<String> {
        self.mandate_id
            .as_ref()
            .and_then(|mandate_ids| match &mandate_ids.mandate_reference_id {
                Some(mandates::MandateReferenceId::ConnectorMandateId(connector_mandate_ids)) => {
                    connector_mandate_ids.get_connector_mandate_id()
                }
                Some(mandates::MandateReferenceId::NetworkMandateId(_))
                | Some(mandates::MandateReferenceId::NetworkTokenWithNTI(_))
                | Some(mandates::MandateReferenceId::CardWithLimitedData(_))
                | None => None,
            })
    }
}

impl TryFrom<SetupMandateRequestData> for GenerateQrRequestData {
    type Error = error_stack::Report<ApiErrorResponse>;

    fn try_from(data: SetupMandateRequestData) -> Result<Self, Self::Error> {
        Ok(Self {
            amount: Some(data.amount),
            mandate_id: data.mandate_id,
            feature_metadata: data.feature_metadata,
        })
    }
}

impl TryFrom<PaymentsAuthorizeData> for GenerateQrRequestData {
    type Error = error_stack::Report<ApiErrorResponse>;

    fn try_from(data: PaymentsAuthorizeData) -> Result<Self, Self::Error> {
        Ok(Self {
            amount: Some(data.amount),
            mandate_id: data.mandate_id,
            feature_metadata: data.feature_metadata,
        })
    }
}

impl TryFrom<PaymentsAuthenticateData> for GenerateQrRequestData {
    type Error = error_stack::Report<ApiErrorResponse>;

    fn try_from(_data: PaymentsAuthenticateData) -> Result<Self, Self::Error> {
        Ok(Self {
            amount: None,
            mandate_id: None,
            feature_metadata: None,
        })
    }
}

impl TryFrom<CompleteAuthorizeData> for GenerateQrRequestData {
    type Error = error_stack::Report<ApiErrorResponse>;

    fn try_from(_data: CompleteAuthorizeData) -> Result<Self, Self::Error> {
        Ok(Self {
            amount: None,
            mandate_id: None,
            feature_metadata: None,
        })
    }
}
