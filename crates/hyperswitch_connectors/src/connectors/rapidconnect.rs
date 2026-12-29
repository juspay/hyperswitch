pub mod transformers;

use std::sync::LazyLock;

use common_enums::enums;
use common_utils::errors::CustomResult;
use error_stack::{report, ResultExt};
use hyperswitch_domain_models::{
    router_data::{AccessToken, ConnectorAuthType},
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
    api::{
        self, ConnectorCommon, ConnectorIntegration, ConnectorSpecifications, ConnectorValidation,
    },
    configs::Connectors,
    errors, webhooks,
};
use transformers as rapidconnect;

#[derive(Clone)]
pub struct Rapidconnect;

impl Rapidconnect {
    pub fn new() -> &'static Self {
        &Self
    }
}

impl api::Payment for Rapidconnect {}
impl api::PaymentSession for Rapidconnect {}
impl api::ConnectorAccessToken for Rapidconnect {}
impl api::MandateSetup for Rapidconnect {}
impl api::PaymentAuthorize for Rapidconnect {}
impl api::PaymentSync for Rapidconnect {}
impl api::PaymentCapture for Rapidconnect {}
impl api::PaymentVoid for Rapidconnect {}
impl api::Refund for Rapidconnect {}
impl api::RefundExecute for Rapidconnect {}
impl api::RefundSync for Rapidconnect {}
impl api::PaymentToken for Rapidconnect {}

impl ConnectorCommon for Rapidconnect {
    fn id(&self) -> &'static str {
        "rapidconnect"
    }

    fn base_url<'a>(&self, connectors: &'a Connectors) -> &'a str {
        connectors.rapidconnect.base_url.as_ref()
    }

    fn get_auth_header(
        &self,
        auth_type: &ConnectorAuthType,
    ) -> CustomResult<Vec<(String, hyperswitch_masking::Maskable<String>)>, errors::ConnectorError>
    {
        // Datawire carries the credentials in the request envelope, not in an HTTP header,
        // so only validate the auth type here
        rapidconnect::RapidconnectAuthType::try_from(auth_type)
            .change_context(errors::ConnectorError::FailedToObtainAuthType)?;
        Ok(vec![])
    }
}

impl ConnectorValidation for Rapidconnect {}

impl ConnectorIntegration<PaymentMethodToken, PaymentMethodTokenizationData, PaymentsResponseData>
    for Rapidconnect
{
}

impl ConnectorIntegration<Session, PaymentsSessionData, PaymentsResponseData> for Rapidconnect {}

impl ConnectorIntegration<AccessTokenAuth, AccessTokenRequestData, AccessToken> for Rapidconnect {}

impl ConnectorIntegration<SetupMandate, SetupMandateRequestData, PaymentsResponseData>
    for Rapidconnect
{
}

impl ConnectorIntegration<Authorize, PaymentsAuthorizeData, PaymentsResponseData> for Rapidconnect {}

impl ConnectorIntegration<PSync, PaymentsSyncData, PaymentsResponseData> for Rapidconnect {}

impl ConnectorIntegration<Capture, PaymentsCaptureData, PaymentsResponseData> for Rapidconnect {}

impl ConnectorIntegration<Void, PaymentsCancelData, PaymentsResponseData> for Rapidconnect {}

impl ConnectorIntegration<Execute, RefundsData, RefundsResponseData> for Rapidconnect {}

impl ConnectorIntegration<RSync, RefundsData, RefundsResponseData> for Rapidconnect {}

#[async_trait::async_trait]
impl webhooks::IncomingWebhook for Rapidconnect {
    fn get_webhook_object_reference_id(
        &self,
        _request: &webhooks::IncomingWebhookRequestDetails<'_>,
    ) -> CustomResult<api_models::webhooks::ObjectReferenceId, errors::ConnectorError> {
        Err(report!(errors::ConnectorError::WebhooksNotImplemented))
    }

    fn get_webhook_event_type(
        &self,
        _request: &webhooks::IncomingWebhookRequestDetails<'_>,
        _context: Option<&webhooks::WebhookContext>,
    ) -> CustomResult<api_models::webhooks::IncomingWebhookEvent, errors::ConnectorError> {
        Err(report!(errors::ConnectorError::WebhooksNotImplemented))
    }

    fn get_webhook_resource_object(
        &self,
        _request: &webhooks::IncomingWebhookRequestDetails<'_>,
    ) -> CustomResult<Box<dyn hyperswitch_masking::ErasedMaskSerialize>, errors::ConnectorError>
    {
        Err(report!(errors::ConnectorError::WebhooksNotImplemented))
    }
}

static RAPIDCONNECT_SUPPORTED_PAYMENT_METHODS: LazyLock<SupportedPaymentMethods> =
    LazyLock::new(|| {
        // Automatic is sent to Fiserv as a Sale, Manual as an Authorization
        let supported_capture_methods = vec![
            enums::CaptureMethod::Automatic,
            enums::CaptureMethod::Manual,
        ];

        let supported_card_network = vec![
            common_enums::CardNetwork::Visa,
            common_enums::CardNetwork::Mastercard,
            common_enums::CardNetwork::AmericanExpress,
            common_enums::CardNetwork::Discover,
            common_enums::CardNetwork::JCB,
        ];

        let mut rapidconnect_supported_payment_methods = SupportedPaymentMethods::new();

        for card_type in [
            enums::PaymentMethodType::Credit,
            enums::PaymentMethodType::Debit,
        ] {
            rapidconnect_supported_payment_methods.add(
                enums::PaymentMethod::Card,
                card_type,
                PaymentMethodDetails {
                    mandates: enums::FeatureStatus::Supported,
                    refunds: enums::FeatureStatus::Supported,
                    supported_capture_methods: supported_capture_methods.clone(),
                    specific_features: Some(
                        api_models::feature_matrix::PaymentMethodSpecificFeatures::Card(
                            api_models::feature_matrix::CardSpecificFeatures {
                                three_ds: enums::FeatureStatus::NotSupported,
                                no_three_ds: enums::FeatureStatus::Supported,
                                supported_card_networks: supported_card_network.clone(),
                            },
                        ),
                    ),
                },
            );
        }

        // Prism accepts decrypted wallet data only: Apple Pay is decrypted by Hyperswitch and
        // Google Pay needs the decryption key in connector_wallets_details
        for wallet_type in [
            enums::PaymentMethodType::ApplePay,
            enums::PaymentMethodType::GooglePay,
        ] {
            rapidconnect_supported_payment_methods.add(
                enums::PaymentMethod::Wallet,
                wallet_type,
                PaymentMethodDetails {
                    mandates: enums::FeatureStatus::Supported,
                    refunds: enums::FeatureStatus::Supported,
                    supported_capture_methods: supported_capture_methods.clone(),
                    specific_features: None,
                },
            );
        }

        rapidconnect_supported_payment_methods
    });

static RAPIDCONNECT_CONNECTOR_INFO: ConnectorInfo = ConnectorInfo {
    display_name: "Rapid Connect",
    description: "Fiserv Rapid Connect processes card, Apple Pay and Google Pay payments over Datawire Secure Transport",
    connector_type: enums::HyperswitchConnectorCategory::PaymentGateway,
    integration_status: enums::ConnectorIntegrationStatus::Alpha,
};

static RAPIDCONNECT_SUPPORTED_WEBHOOK_FLOWS: [enums::EventClass; 0] = [];

impl ConnectorSpecifications for Rapidconnect {
    fn get_connector_about(&self) -> Option<&'static ConnectorInfo> {
        Some(&RAPIDCONNECT_CONNECTOR_INFO)
    }

    fn get_supported_payment_methods(&self) -> Option<&'static SupportedPaymentMethods> {
        Some(&*RAPIDCONNECT_SUPPORTED_PAYMENT_METHODS)
    }

    fn get_supported_webhook_flows(&self) -> Option<&'static [enums::EventClass]> {
        Some(&RAPIDCONNECT_SUPPORTED_WEBHOOK_FLOWS)
    }

    /// Refunds are standalone Fiserv credits and need their own numeric Reference Number.
    /// When the merchant enabled `refunds.send_refund_id_as_connector_request_id`, its
    /// `refund_id` is sent as is: the merchant must send numeric refund ids of at most 12 digits,
    /// unique within a day per MID + TID, or Fiserv rejects the refund. Otherwise (the default)
    /// a Reference Number is generated.
    fn generate_refund_connector_request_reference_id(
        &self,
        refund_id: &str,
        is_config_enabled_to_send_refund_id_as_connector_request_id: bool,
    ) -> Option<String> {
        if is_config_enabled_to_send_refund_id_as_connector_request_id {
            Some(refund_id.to_owned())
        } else {
            Some(rapidconnect::generate_reference_number())
        }
    }

    /// The value is the Fiserv Reference Number / Order Number (numeric, at most 12 digits,
    /// unique within a day per MID + TID), so the payment or attempt id is never sent,
    /// whatever `is_config_enabled_to_send_payment_id_as_connector_request_id` says.
    #[cfg(not(feature = "v2"))]
    fn generate_connector_request_reference_id(
        &self,
        _payment_intent: &hyperswitch_domain_models::payments::PaymentIntent,
        _payment_attempt: &hyperswitch_domain_models::payments::payment_attempt::PaymentAttempt,
        _is_config_enabled_to_send_payment_id_as_connector_request_id: bool,
    ) -> String {
        rapidconnect::generate_reference_number()
    }

    /// See the v1 variant: the merchant reference id is not numeric-safe, so it is not used.
    #[cfg(feature = "v2")]
    fn generate_connector_request_reference_id(
        &self,
        _payment_intent: &hyperswitch_domain_models::payments::PaymentIntent,
        _payment_attempt: &hyperswitch_domain_models::payments::payment_attempt::PaymentAttempt,
    ) -> String {
        rapidconnect::generate_reference_number()
    }
}
