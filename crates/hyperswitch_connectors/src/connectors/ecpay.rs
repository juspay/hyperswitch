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

/// ECPay AIO hosted checkout. UCS-only: every payment, refund and webhook call
/// is executed by the Unified Connector Service, so this type only registers the
/// connector and declares what it supports.
#[derive(Clone)]
pub struct Ecpay {}

impl Ecpay {
    pub fn new() -> &'static Self {
        &Self {}
    }
}

impl api::Payment for Ecpay {}
impl api::PaymentSession for Ecpay {}
impl api::ConnectorAccessToken for Ecpay {}
impl api::MandateSetup for Ecpay {}
impl api::PaymentAuthorize for Ecpay {}
impl api::PaymentSync for Ecpay {}
impl api::PaymentCapture for Ecpay {}
impl api::PaymentVoid for Ecpay {}
impl api::Refund for Ecpay {}
impl api::RefundExecute for Ecpay {}
impl api::RefundSync for Ecpay {}
impl api::PaymentToken for Ecpay {}

impl api::ConnectorCommon for Ecpay {
    fn id(&self) -> &'static str {
        "ecpay"
    }

    fn get_currency_unit(&self) -> api::CurrencyUnit {
        // ECPay takes whole TWD. Never used on the HS side: UCS converts the amount.
        api::CurrencyUnit::Base
    }

    fn common_get_content_type(&self) -> &'static str {
        "application/x-www-form-urlencoded"
    }

    fn base_url<'a>(&self, connectors: &'a Connectors) -> &'a str {
        connectors.ecpay.base_url.as_ref()
    }

    fn get_auth_header(
        &self,
        _auth_type: &ConnectorAuthType,
    ) -> CustomResult<Vec<(String, hyperswitch_masking::Maskable<String>)>, errors::ConnectorError>
    {
        // ECPay sends no credentials in headers: UCS signs each form body with a
        // CheckMacValue built from the HashKey and HashIV.
        Ok(Vec::new())
    }

    fn build_error_response(
        &self,
        _res: Response,
        _event_builder: Option<&mut ConnectorEvent>,
    ) -> CustomResult<ErrorResponse, errors::ConnectorError> {
        Err(errors::ConnectorError::NotImplemented("Ecpay".to_string()).into())
    }
}

impl api::ConnectorValidation for Ecpay {}
impl api::ConnectorIntegration<Session, PaymentsSessionData, PaymentsResponseData> for Ecpay {}
impl api::ConnectorIntegration<AccessTokenAuth, AccessTokenRequestData, AccessToken> for Ecpay {}
impl api::ConnectorIntegration<SetupMandate, SetupMandateRequestData, PaymentsResponseData>
    for Ecpay
{
}
impl api::ConnectorIntegration<Authorize, PaymentsAuthorizeData, PaymentsResponseData> for Ecpay {}
impl api::ConnectorIntegration<PSync, PaymentsSyncData, PaymentsResponseData> for Ecpay {}
impl api::ConnectorIntegration<Capture, PaymentsCaptureData, PaymentsResponseData> for Ecpay {}
impl api::ConnectorIntegration<Void, PaymentsCancelData, PaymentsResponseData> for Ecpay {}
impl api::ConnectorIntegration<Execute, RefundsData, RefundsResponseData> for Ecpay {}
impl api::ConnectorIntegration<RSync, RefundsData, RefundsResponseData> for Ecpay {}
impl
    api::ConnectorIntegration<
        PaymentMethodToken,
        PaymentMethodTokenizationData,
        PaymentsResponseData,
    > for Ecpay
{
}

#[async_trait::async_trait]
impl webhooks::IncomingWebhook for Ecpay {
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

    /// ECPay counts a notification as delivered only on the exact plain-text body `1|OK`, and
    /// resends anything else (https://developers.ecpay.com.tw/?p=2878). The Unified Connector
    /// Service acknowledges the notifications it processes. Hyperswitch asks for this
    /// acknowledgement for the ones it skips: a payment simulated from ECPay's back office,
    /// which UCS reports as an unsupported event, but also a real payment notification UCS
    /// could not classify (ParseEvent failed or timed out). Only the simulated payment is
    /// acknowledged; anything else gets the default empty reply so that ECPay resends it.
    fn get_webhook_api_response(
        &self,
        request: &webhooks::IncomingWebhookRequestDetails<'_>,
        _error_kind: Option<webhooks::IncomingWebhookFlowError>,
        _connector_authentication_type: Option<
            common_utils::crypto::Encryptable<hyperswitch_masking::Secret<serde_json::Value>>,
        >,
    ) -> CustomResult<
        hyperswitch_domain_models::api::WebhookResponse<serde_json::Value>,
        errors::ConnectorError,
    > {
        // `SimulatePaid=1`: a simulated notification, not an actual payment (https://developers.ecpay.com.tw/?p=2878).
        let simulated_payment = url::form_urlencoded::parse(request.body)
            .any(|(name, value)| name == "SimulatePaid" && value == "1");
        Ok(if simulated_payment {
            hyperswitch_domain_models::api::WebhookResponse::TextPlain("1|OK".to_string())
        } else {
            hyperswitch_domain_models::api::WebhookResponse::default()
        })
    }
}

static ECPAY_SUPPORTED_PAYMENT_METHODS: LazyLock<SupportedPaymentMethods> = LazyLock::new(|| {
    // Manual only. ECPay's checkout form has no capture field, so a paid order is
    // authorized and then settled by an explicit Capture. If the merchant's ECPay account
    // captures orders by itself (its daily auto-close), a payment sync reports it.
    let supported_capture_methods = vec![common_enums::CaptureMethod::Manual];

    let mut ecpay_supported_payment_methods = SupportedPaymentMethods::new();

    // The shopper enters the card on ECPay's hosted page, so Hyperswitch never sees
    // card data: the generic card redirect is the only payment method.
    ecpay_supported_payment_methods.add(
        common_enums::PaymentMethod::CardRedirect,
        common_enums::PaymentMethodType::CardRedirect,
        PaymentMethodDetails {
            mandates: common_enums::FeatureStatus::NotSupported,
            // `validate_for_valid_refunds` reads this, so `NotSupported` would reject
            // every refund before UCS is called.
            refunds: common_enums::FeatureStatus::Supported,
            supported_capture_methods,
            specific_features: None,
        },
    );

    ecpay_supported_payment_methods
});

static ECPAY_CONNECTOR_INFO: ConnectorInfo = ConnectorInfo {
    display_name: "ECPay",
    description: "ECPay is a Taiwanese payment gateway. The customer is redirected to ECPay's hosted AIO checkout page to pay by card, so no card data passes through Hyperswitch. Taiwan only, TWD.",
    connector_type: common_enums::HyperswitchConnectorCategory::PaymentGateway,
    integration_status: common_enums::ConnectorIntegrationStatus::Beta,
};

static ECPAY_SUPPORTED_WEBHOOK_FLOWS: [common_enums::EventClass; 1] =
    [common_enums::EventClass::Payments];

impl api::ConnectorSpecifications for Ecpay {
    fn get_connector_about(&self) -> Option<&'static ConnectorInfo> {
        Some(&ECPAY_CONNECTOR_INFO)
    }

    fn get_supported_payment_methods(&self) -> Option<&'static SupportedPaymentMethods> {
        Some(&*ECPAY_SUPPORTED_PAYMENT_METHODS)
    }

    fn get_supported_webhook_flows(&self) -> Option<&'static [common_enums::EventClass]> {
        Some(&ECPAY_SUPPORTED_WEBHOOK_FLOWS)
    }
}

#[cfg(test)]
mod tests {
    use common_enums::{CaptureMethod, PaymentMethod, PaymentMethodType};
    use hyperswitch_domain_models::api::WebhookResponse;
    use hyperswitch_interfaces::{
        api::ConnectorSpecifications,
        webhooks::{IncomingWebhook, IncomingWebhookRequestDetails},
    };

    use super::Ecpay;

    fn ack_for(body: &[u8]) -> WebhookResponse<serde_json::Value> {
        let headers = actix_web::http::header::HeaderMap::new();
        let request = IncomingWebhookRequestDetails {
            method: http::Method::POST,
            uri: http::Uri::from_static("/webhooks"),
            headers: &headers,
            body,
            query_params: String::new(),
        };
        Ecpay::new()
            .get_webhook_api_response(&request, None, None)
            .expect("ECPay acknowledgement")
    }

    fn is_ecpay_ack(response: &WebhookResponse<serde_json::Value>) -> bool {
        matches!(response, WebhookResponse::TextPlain(body) if body == "1|OK")
    }

    /// The feature matrix publishes this list. UCS rejects a payment with any other capture
    /// method.
    #[test]
    fn only_manual_capture_is_supported() {
        let payment_methods = Ecpay::new()
            .get_supported_payment_methods()
            .expect("ECPay payment methods");
        let card_redirect = payment_methods
            .get(&PaymentMethod::CardRedirect)
            .and_then(|types| types.get(&PaymentMethodType::CardRedirect))
            .expect("ECPay card redirect");

        assert_eq!(
            card_redirect.supported_capture_methods,
            vec![CaptureMethod::Manual]
        );
    }

    /// A payment simulated from ECPay's back office is not a payment, so Hyperswitch skips it
    /// and acknowledges it here. ECPay counts only the exact body `1|OK` as delivered.
    #[test]
    fn simulated_payments_are_acknowledged_with_1_ok() {
        let ack = ack_for(b"MerchantTradeNo=fdc6b67491bf140ce457&RtnCode=1&SimulatePaid=1");

        assert!(is_ecpay_ack(&ack), "ECPay needs the plain-text body 1|OK");
    }

    /// Hyperswitch also skips a real payment notification when UCS could not classify it
    /// (ParseEvent failed or timed out). It must not be acknowledged, so ECPay resends it.
    #[test]
    fn other_skipped_notifications_are_left_for_ecpay_to_resend() {
        let real_payment = b"MerchantTradeNo=fdc6b67491bf140ce457&RtnCode=1&RtnMsg=%E4%BA%A4%E6%98%93%E6%88%90%E5%8A%9F&SimulatePaid=0&TradeAmt=100";

        for body in [&real_payment[..], b"", b"not a form"] {
            let ack = ack_for(body);
            assert!(!is_ecpay_ack(&ack), "{}", String::from_utf8_lossy(body));
            assert!(matches!(ack, WebhookResponse::StatusCode(200)));
        }
    }
}
