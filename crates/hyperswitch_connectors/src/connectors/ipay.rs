pub mod transformers;

use std::sync::LazyLock;

use common_utils::errors::CustomResult;
use hyperswitch_domain_models::{
    router_data::{AccessToken, ConnectorAuthType, ErrorResponse},
    router_flow_types::{
        access_token_auth::AccessTokenAuth,
        payments::{Authorize, Capture, PSync, PaymentMethodToken, Session, SetupMandate, Void},
        refunds::{Execute, RSync},
    },
    router_request_types::{
        AccessTokenRequestData, PaymentMethodTokenizationData, PaymentsAuthorizeData,
        PaymentsCancelData, PaymentsCaptureData, PaymentsSessionData, PaymentsSyncData,
        RefundsData, SetupMandateRequestData,
    },
    router_response_types::{
        ConnectorInfo, PaymentMethodDetails, PaymentsResponseData, RefundsResponseData,
        SupportedPaymentMethods, SupportedPaymentMethodsExt,
    },
};
use hyperswitch_interfaces::{
    api, configs::Connectors, errors, events::connector_api_logs::ConnectorEvent, types::Response,
    webhooks,
};

/// iPay `orderNumber` (our merchant transaction id) is limited to 32 characters.
const MAX_MERCHANT_TRANSACTION_ID_LENGTH: usize = 32;

#[derive(Clone)]
pub struct Ipay {}

impl Ipay {
    pub fn new() -> &'static Self {
        &Self {}
    }
}

impl api::Payment for Ipay {}
impl api::PaymentSession for Ipay {}
impl api::ConnectorAccessToken for Ipay {}
impl api::MandateSetup for Ipay {}
impl api::PaymentAuthorize for Ipay {}
impl api::PaymentSync for Ipay {}
impl api::PaymentCapture for Ipay {}
impl api::PaymentVoid for Ipay {}
impl api::Refund for Ipay {}
impl api::RefundExecute for Ipay {}
impl api::RefundSync for Ipay {}
impl api::PaymentToken for Ipay {}

impl api::ConnectorCommon for Ipay {
    fn id(&self) -> &'static str {
        "ipay"
    }

    fn get_currency_unit(&self) -> api::CurrencyUnit {
        api::CurrencyUnit::Minor
    }

    fn common_get_content_type(&self) -> &'static str {
        "application/x-www-form-urlencoded"
    }

    fn base_url<'a>(&self, connectors: &'a Connectors) -> &'a str {
        connectors.ipay.base_url.as_ref()
    }

    fn get_auth_header(
        &self,
        _auth_type: &ConnectorAuthType,
    ) -> CustomResult<Vec<(String, hyperswitch_masking::Maskable<String>)>, errors::ConnectorError>
    {
        Ok(Vec::new())
    }

    fn build_error_response(
        &self,
        _res: Response,
        _event_builder: Option<&mut ConnectorEvent>,
    ) -> CustomResult<ErrorResponse, errors::ConnectorError> {
        Err(errors::ConnectorError::NotImplemented("Ipay".to_string()).into())
    }
}

impl api::ConnectorValidation for Ipay {}
impl api::ConnectorIntegration<Session, PaymentsSessionData, PaymentsResponseData> for Ipay {}
impl api::ConnectorIntegration<AccessTokenAuth, AccessTokenRequestData, AccessToken> for Ipay {}
impl api::ConnectorIntegration<SetupMandate, SetupMandateRequestData, PaymentsResponseData>
    for Ipay
{
}
impl api::ConnectorIntegration<Authorize, PaymentsAuthorizeData, PaymentsResponseData> for Ipay {}
impl api::ConnectorIntegration<PSync, PaymentsSyncData, PaymentsResponseData> for Ipay {}
impl api::ConnectorIntegration<Capture, PaymentsCaptureData, PaymentsResponseData> for Ipay {}
impl api::ConnectorIntegration<Void, PaymentsCancelData, PaymentsResponseData> for Ipay {}
impl api::ConnectorIntegration<Execute, RefundsData, RefundsResponseData> for Ipay {}
impl api::ConnectorIntegration<RSync, RefundsData, RefundsResponseData> for Ipay {}
impl
    api::ConnectorIntegration<
        PaymentMethodToken,
        PaymentMethodTokenizationData,
        PaymentsResponseData,
    > for Ipay
{
}

#[async_trait::async_trait]
impl webhooks::IncomingWebhook for Ipay {
    fn get_webhook_object_reference_id(
        &self,
        _request: &webhooks::IncomingWebhookRequestDetails<'_>,
    ) -> CustomResult<api_models::webhooks::ObjectReferenceId, errors::ConnectorError> {
        Err((errors::ConnectorError::WebhooksNotImplemented).into())
    }

    fn get_webhook_event_type(
        &self,
        _request: &webhooks::IncomingWebhookRequestDetails<'_>,
        _context: Option<&webhooks::WebhookContext>,
    ) -> CustomResult<api_models::webhooks::IncomingWebhookEvent, errors::ConnectorError> {
        Err((errors::ConnectorError::WebhooksNotImplemented).into())
    }

    fn get_webhook_resource_object(
        &self,
        _request: &webhooks::IncomingWebhookRequestDetails<'_>,
    ) -> CustomResult<Box<dyn hyperswitch_masking::ErasedMaskSerialize>, errors::ConnectorError>
    {
        Err((errors::ConnectorError::WebhooksNotImplemented).into())
    }
}

static IPAY_SUPPORTED_PAYMENT_METHODS: LazyLock<SupportedPaymentMethods> = LazyLock::new(|| {
    let supported_capture_methods = vec![common_enums::CaptureMethod::Automatic];

    let mut ipay_supported_payment_methods = SupportedPaymentMethods::new();

    // Network token + cryptogram only, automatic capture only.
    ipay_supported_payment_methods.add(
        common_enums::PaymentMethod::NetworkToken,
        common_enums::PaymentMethodType::NetworkToken,
        PaymentMethodDetails {
            mandates: common_enums::FeatureStatus::NotSupported,
            refunds: common_enums::FeatureStatus::NotSupported,
            supported_capture_methods,
            specific_features: None,
        },
    );

    ipay_supported_payment_methods
});

static IPAY_CONNECTOR_INFO: ConnectorInfo = ConnectorInfo {
    display_name: "iPay",
    description: "iPay is the Banca Transilvania e-commerce payment gateway. Supports only automatic-capture payments with a network token and cryptogram.",
    connector_type: common_enums::HyperswitchConnectorCategory::PaymentGateway,
    integration_status: common_enums::ConnectorIntegrationStatus::Alpha,
};

static IPAY_SUPPORTED_WEBHOOK_FLOWS: [common_enums::EventClass; 0] = [];

impl api::ConnectorSpecifications for Ipay {
    fn get_connector_about(&self) -> Option<&'static ConnectorInfo> {
        Some(&IPAY_CONNECTOR_INFO)
    }

    fn get_supported_payment_methods(&self) -> Option<&'static SupportedPaymentMethods> {
        Some(&*IPAY_SUPPORTED_PAYMENT_METHODS)
    }

    fn get_supported_webhook_flows(&self) -> Option<&'static [common_enums::EventClass]> {
        Some(&IPAY_SUPPORTED_WEBHOOK_FLOWS)
    }

    /// iPay needs `register.do` (CreateOrder) before every payment: it takes our
    /// merchant transaction id as `orderNumber` and returns the iPay `orderId` that the
    /// Authorize leg sends. So the CreateOrder pre-call always runs for Authorize.
    fn is_order_create_flow_required(&self, current_flow: api::CurrentFlowInfo) -> bool {
        matches!(current_flow, api::CurrentFlowInfo::Authorize { .. })
    }

    /// The merchant transaction id (iPay `orderNumber`) must be at most 32 characters and
    #[cfg(feature = "v1")]
    fn generate_connector_request_reference_id(
        &self,
        payment_intent: &hyperswitch_domain_models::payments::PaymentIntent,
        payment_attempt: &hyperswitch_domain_models::payments::payment_attempt::PaymentAttempt,
        is_config_enabled_to_send_payment_id_as_connector_request_id: bool,
    ) -> String {
        let payment_id = payment_attempt.payment_id.get_string_repr();
        if is_config_enabled_to_send_payment_id_as_connector_request_id
            && payment_intent.is_payment_id_from_merchant.unwrap_or(false)
        {
            payment_id.to_owned()
        } else {
            common_utils::generate_id_with_len(MAX_MERCHANT_TRANSACTION_ID_LENGTH)
        }
    }

    /// See the v1 implementation for the iPay `orderNumber` rules.
    #[cfg(feature = "v2")]
    fn generate_connector_request_reference_id(
        &self,
        payment_intent: &hyperswitch_domain_models::payments::PaymentIntent,
        payment_attempt: &hyperswitch_domain_models::payments::payment_attempt::PaymentAttempt,
    ) -> String {
        let payment_id = payment_attempt.payment_id.get_string_repr();
        if payment_intent.is_payment_id_from_merchant.unwrap_or(false)
        {
            payment_id.to_owned()
        } else {
            common_utils::generate_id_with_len(MAX_MERCHANT_TRANSACTION_ID_LENGTH)
        }
    }
}