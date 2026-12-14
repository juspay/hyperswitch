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

#[derive(Clone)]
pub struct Eron {}

impl Eron {
    pub fn new() -> &'static Self {
        &Self {}
    }
}

impl api::Payment for Eron {}
impl api::PaymentSession for Eron {}
impl api::ConnectorAccessToken for Eron {}
impl api::MandateSetup for Eron {}
impl api::PaymentAuthorize for Eron {}
impl api::PaymentSync for Eron {}
impl api::PaymentCapture for Eron {}
impl api::PaymentVoid for Eron {}
impl api::Refund for Eron {}
impl api::RefundExecute for Eron {}
impl api::RefundSync for Eron {}
impl api::PaymentToken for Eron {}

impl api::ConnectorCommon for Eron {
    fn id(&self) -> &'static str {
        "eron"
    }

    fn get_currency_unit(&self) -> api::CurrencyUnit {
        api::CurrencyUnit::Base
    }

    fn common_get_content_type(&self) -> &'static str {
        "application/json"
    }

    fn base_url<'a>(&self, connectors: &'a Connectors) -> &'a str {
        connectors.eron.base_url.as_ref()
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
        Err(errors::ConnectorError::NotImplemented("Eron".to_string()).into())
    }
}

impl api::ConnectorValidation for Eron {}
impl api::ConnectorIntegration<Session, PaymentsSessionData, PaymentsResponseData> for Eron {}
impl api::ConnectorIntegration<AccessTokenAuth, AccessTokenRequestData, AccessToken> for Eron {}
impl api::ConnectorIntegration<SetupMandate, SetupMandateRequestData, PaymentsResponseData>
    for Eron
{
}
impl api::ConnectorIntegration<Authorize, PaymentsAuthorizeData, PaymentsResponseData> for Eron {}
impl api::ConnectorIntegration<PSync, PaymentsSyncData, PaymentsResponseData> for Eron {}
impl api::ConnectorIntegration<Capture, PaymentsCaptureData, PaymentsResponseData> for Eron {}
impl api::ConnectorIntegration<Void, PaymentsCancelData, PaymentsResponseData> for Eron {}
impl api::ConnectorIntegration<Execute, RefundsData, RefundsResponseData> for Eron {}
impl api::ConnectorIntegration<RSync, RefundsData, RefundsResponseData> for Eron {}
impl
    api::ConnectorIntegration<
        PaymentMethodToken,
        PaymentMethodTokenizationData,
        PaymentsResponseData,
    > for Eron
{
}

#[async_trait::async_trait]
impl webhooks::IncomingWebhook for Eron {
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

static ERON_SUPPORTED_PAYMENT_METHODS: LazyLock<SupportedPaymentMethods> = LazyLock::new(|| {
    let supported_capture_methods = vec![];

    let mut eron_supported_payment_methods = SupportedPaymentMethods::new();

    eron_supported_payment_methods.add(
        common_enums::PaymentMethod::BankTransfer,
        common_enums::PaymentMethodType::Tes,
        PaymentMethodDetails {
            mandates: common_enums::FeatureStatus::NotSupported,
            refunds: common_enums::FeatureStatus::NotSupported,
            supported_capture_methods,
            specific_features: None,
        },
    );

    eron_supported_payment_methods
});

static ERON_CONNECTOR_INFO: ConnectorInfo = ConnectorInfo {
    display_name: "Eron",
    description:
        "Eron cashouts for Chile TES bank transfers in CLP or USD, executed through Prism.",
    connector_type: common_enums::HyperswitchConnectorCategory::PayoutProcessor,
    integration_status: common_enums::ConnectorIntegrationStatus::Beta,
};

static ERON_SUPPORTED_WEBHOOK_FLOWS: [common_enums::EventClass; 1] =
    [common_enums::EventClass::Payouts];

impl api::ConnectorSpecifications for Eron {
    fn get_connector_about(&self) -> Option<&'static ConnectorInfo> {
        Some(&ERON_CONNECTOR_INFO)
    }

    fn get_supported_payment_methods(&self) -> Option<&'static SupportedPaymentMethods> {
        Some(&*ERON_SUPPORTED_PAYMENT_METHODS)
    }

    fn get_supported_webhook_flows(&self) -> Option<&'static [common_enums::EventClass]> {
        Some(&ERON_SUPPORTED_WEBHOOK_FLOWS)
    }

    #[cfg(feature = "payouts")]
    fn should_sync_payout_webhook(&self, status: common_enums::PayoutStatus) -> bool {
        matches!(status, common_enums::PayoutStatus::Success)
    }
}
