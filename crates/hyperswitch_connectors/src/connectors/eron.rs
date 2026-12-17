pub mod transformers;

use std::sync::LazyLock;

use common_enums::enums;
use common_utils::{
    errors::CustomResult,
    ext_traits::BytesExt,
    request::{Method, Request, RequestBuilder, RequestContent},
    types::{AmountConvertor, FloatMajorUnit, FloatMajorUnitForConnector},
};
use error_stack::{report, ResultExt};
use hyperswitch_domain_models::{
    router_data::{AccessToken, ConnectorAuthType, ErrorResponse, RouterData},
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
    types::{PaymentsAuthorizeRouterData, PaymentsSyncRouterData},
};
use hyperswitch_interfaces::{
    api::{
        self, ConnectorCommon, ConnectorCommonExt, ConnectorIntegration, ConnectorSpecifications,
        ConnectorValidation,
    },
    configs::Connectors,
    errors,
    events::connector_api_logs::ConnectorEvent,
    types::{self, Response},
    webhooks,
};
use hyperswitch_masking::{ExposeInterface, Mask};
use transformers as eron;

use crate::{constants::headers, types::ResponseRouterData, utils};

#[derive(Clone)]
pub struct Eron {
    amount_converter: &'static (dyn AmountConvertor<Output = FloatMajorUnit> + Sync),
}

impl Eron {
    pub fn new() -> &'static Self {
        &Self {
            amount_converter: &FloatMajorUnitForConnector,
        }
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

impl ConnectorIntegration<PaymentMethodToken, PaymentMethodTokenizationData, PaymentsResponseData>
    for Eron
{
    // Not Implemented (R)
}

impl<Flow, Request, Response> ConnectorCommonExt<Flow, Request, Response> for Eron
where
    Self: ConnectorIntegration<Flow, Request, Response>,
{
    fn build_headers(
        &self,
        req: &RouterData<Flow, Request, Response>,
        _connectors: &Connectors,
    ) -> CustomResult<Vec<(String, hyperswitch_masking::Maskable<String>)>, errors::ConnectorError>
    {
        let mut header = vec![(
            headers::CONTENT_TYPE.to_string(),
            self.get_content_type().to_string().into(),
        )];
        let mut api_key = self.get_auth_header(&req.connector_auth_type)?;
        header.append(&mut api_key);
        Ok(header)
    }
}

impl ConnectorCommon for Eron {
    fn id(&self) -> &'static str {
        "eron"
    }

    fn get_currency_unit(&self) -> api::CurrencyUnit {
        // Eron takes `amount` as a JSON number in major units. Never invoked on the
        // HS side for this UCS-only connector, but must return a valid value (no todo!()).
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
        auth_type: &ConnectorAuthType,
    ) -> CustomResult<Vec<(String, hyperswitch_masking::Maskable<String>)>, errors::ConnectorError>
    {
        // Eron's real authentication is `X-Login` + `X-Date` + an HMAC-SHA256
        // `Authorization` header, all of which are assembled by the Unified Connector
        // Service. This HS-side header set is never sent.
        let auth = eron::EronAuthType::try_from(auth_type)
            .change_context(errors::ConnectorError::FailedToObtainAuthType)?;
        Ok(vec![(
            headers::AUTHORIZATION.to_string(),
            auth.api_key.expose().into_masked(),
        )])
    }

    fn build_error_response(
        &self,
        res: Response,
        event_builder: Option<&mut ConnectorEvent>,
    ) -> CustomResult<ErrorResponse, errors::ConnectorError> {
        let response: eron::EronErrorResponse = res
            .response
            .parse_struct("EronErrorResponse")
            .change_context(errors::ConnectorError::ResponseDeserializationFailed)?;

        event_builder.map(|i| i.set_response_body(&response));
        router_env::logger::info!(connector_response=?response);

        Ok(ErrorResponse {
            status_code: res.status_code,
            code: response.code,
            message: response.message,
            reason: response.reason,
            attempt_status: None,
            connector_transaction_id: None,
            connector_response_reference_id: None,
            network_advice_code: None,
            network_decline_code: None,
            network_error_message: None,
            connector_metadata: None,
        })
    }
}

impl ConnectorValidation for Eron {
    fn validate_psync_reference_id(
        &self,
        _data: &PaymentsSyncData,
        _is_three_ds: bool,
        _status: enums::AttemptStatus,
        _connector_meta_data: Option<common_utils::pii::SecretSerdeValue>,
    ) -> CustomResult<(), errors::ConnectorError> {
        Ok(())
    }
}

impl ConnectorIntegration<Session, PaymentsSessionData, PaymentsResponseData> for Eron {}

impl ConnectorIntegration<AccessTokenAuth, AccessTokenRequestData, AccessToken> for Eron {}

impl ConnectorIntegration<SetupMandate, SetupMandateRequestData, PaymentsResponseData> for Eron {}

impl ConnectorIntegration<Authorize, PaymentsAuthorizeData, PaymentsResponseData> for Eron {
    fn get_headers(
        &self,
        req: &PaymentsAuthorizeRouterData,
        connectors: &Connectors,
    ) -> CustomResult<Vec<(String, hyperswitch_masking::Maskable<String>)>, errors::ConnectorError>
    {
        self.build_headers(req, connectors)
    }

    fn get_content_type(&self) -> &'static str {
        self.common_get_content_type()
    }

    fn get_url(
        &self,
        _req: &PaymentsAuthorizeRouterData,
        _connectors: &Connectors,
    ) -> CustomResult<String, errors::ConnectorError> {
        Err(errors::ConnectorError::NotImplemented("get_url method".to_string()).into())
    }

    fn get_request_body(
        &self,
        req: &PaymentsAuthorizeRouterData,
        _connectors: &Connectors,
    ) -> CustomResult<RequestContent, errors::ConnectorError> {
        let amount = utils::convert_amount(
            self.amount_converter,
            req.request.minor_amount,
            req.request.currency,
        )?;

        let connector_router_data = eron::EronRouterData::from((amount, req));
        let connector_req = eron::EronPaymentsRequest::try_from(&connector_router_data)?;
        Ok(RequestContent::Json(Box::new(connector_req)))
    }

    fn build_request(
        &self,
        req: &PaymentsAuthorizeRouterData,
        connectors: &Connectors,
    ) -> CustomResult<Option<Request>, errors::ConnectorError> {
        Ok(Some(
            RequestBuilder::new()
                .method(Method::Post)
                .url(&types::PaymentsAuthorizeType::get_url(
                    self, req, connectors,
                )?)
                .attach_default_headers()
                .headers(types::PaymentsAuthorizeType::get_headers(
                    self, req, connectors,
                )?)
                .set_body(types::PaymentsAuthorizeType::get_request_body(
                    self, req, connectors,
                )?)
                .build(),
        ))
    }

    fn handle_response(
        &self,
        data: &PaymentsAuthorizeRouterData,
        event_builder: Option<&mut ConnectorEvent>,
        res: Response,
    ) -> CustomResult<PaymentsAuthorizeRouterData, errors::ConnectorError> {
        let response: eron::EronPaymentsResponse = res
            .response
            .parse_struct("Eron PaymentsAuthorizeResponse")
            .change_context(errors::ConnectorError::ResponseDeserializationFailed)?;
        event_builder.map(|i| i.set_response_body(&response));
        router_env::logger::info!(connector_response=?response);
        RouterData::try_from(ResponseRouterData {
            response,
            data: data.clone(),
            http_code: res.status_code,
        })
    }

    fn get_error_response(
        &self,
        res: Response,
        event_builder: Option<&mut ConnectorEvent>,
    ) -> CustomResult<ErrorResponse, errors::ConnectorError> {
        self.build_error_response(res, event_builder)
    }
}

impl ConnectorIntegration<PSync, PaymentsSyncData, PaymentsResponseData> for Eron {
    fn get_headers(
        &self,
        req: &PaymentsSyncRouterData,
        connectors: &Connectors,
    ) -> CustomResult<Vec<(String, hyperswitch_masking::Maskable<String>)>, errors::ConnectorError>
    {
        self.build_headers(req, connectors)
    }

    fn get_content_type(&self) -> &'static str {
        self.common_get_content_type()
    }

    fn get_url(
        &self,
        _req: &PaymentsSyncRouterData,
        _connectors: &Connectors,
    ) -> CustomResult<String, errors::ConnectorError> {
        Err(errors::ConnectorError::NotImplemented("get_url method".to_string()).into())
    }

    fn build_request(
        &self,
        req: &PaymentsSyncRouterData,
        connectors: &Connectors,
    ) -> CustomResult<Option<Request>, errors::ConnectorError> {
        Ok(Some(
            RequestBuilder::new()
                .method(Method::Get)
                .url(&types::PaymentsSyncType::get_url(self, req, connectors)?)
                .attach_default_headers()
                .headers(types::PaymentsSyncType::get_headers(self, req, connectors)?)
                .build(),
        ))
    }

    fn handle_response(
        &self,
        data: &PaymentsSyncRouterData,
        event_builder: Option<&mut ConnectorEvent>,
        res: Response,
    ) -> CustomResult<PaymentsSyncRouterData, errors::ConnectorError> {
        let response: eron::EronPaymentsResponse = res
            .response
            .parse_struct("Eron PaymentsSyncResponse")
            .change_context(errors::ConnectorError::ResponseDeserializationFailed)?;
        event_builder.map(|i| i.set_response_body(&response));
        router_env::logger::info!(connector_response=?response);
        RouterData::try_from(ResponseRouterData {
            response,
            data: data.clone(),
            http_code: res.status_code,
        })
    }

    fn get_error_response(
        &self,
        res: Response,
        event_builder: Option<&mut ConnectorEvent>,
    ) -> CustomResult<ErrorResponse, errors::ConnectorError> {
        self.build_error_response(res, event_builder)
    }
}

// WebPay is auto-capture only: Eron documents no separate capture endpoint.
impl ConnectorIntegration<Capture, PaymentsCaptureData, PaymentsResponseData> for Eron {}

impl ConnectorIntegration<Void, PaymentsCancelData, PaymentsResponseData> for Eron {}

// Refunds are implemented in the unified connector service (`POST /v3/refunds` and
// `GET /v3/refunds/{refund_id}`), which is where every `eron` call is executed —
// `eron` is a member of `ucs_only_connectors`. No supported payment method is
// refundable today (see `ERON_SUPPORTED_PAYMENT_METHODS`), so refunds are rejected
// before reaching UCS. These stubs exist only to satisfy the `ConnectorIntegration`
// bounds on this side and are never invoked.
impl ConnectorIntegration<Execute, RefundsData, RefundsResponseData> for Eron {}

impl ConnectorIntegration<RSync, RefundsData, RefundsResponseData> for Eron {}

#[async_trait::async_trait]
impl webhooks::IncomingWebhook for Eron {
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

static ERON_SUPPORTED_PAYMENT_METHODS: LazyLock<SupportedPaymentMethods> = LazyLock::new(|| {
    // WebPay is redirect-only and auto-capture only. There are deliberately no card
    // networks and no 3DS toggle here: Hyperswitch never sees card data, and Transbank
    // performs any authentication on its own page.
    let supported_capture_methods = vec![enums::CaptureMethod::Automatic];

    let mut eron_supported_payment_methods = SupportedPaymentMethods::new();

    eron_supported_payment_methods.add(
        enums::PaymentMethod::CardRedirect,
        enums::PaymentMethodType::CardRedirect,
        PaymentMethodDetails {
            mandates: enums::FeatureStatus::NotSupported,
            // Eron supports no refunds for any Chile payment method, WebPay
            // included. Load-bearing: `validate_for_valid_refunds` reads this
            // through `PaymentMethodDetails::supports_refund()`, so every
            // `POST /refunds` is rejected before the connector is called.
            refunds: enums::FeatureStatus::NotSupported,
            supported_capture_methods,
            specific_features: None,
        },
    );

    // Local bank transfer — Chile (All Banks, `TR`), Mexico (SPEI, CoDi, Banamex,
    // Santander SuperNet, Afirme, Banorte) and Brazil (Pix, Itaú, Nubank, MercadoPago). UCS resolves the Eron
    // method code from `bank_code` and the billing country. The customer pushes the
    // transfer from their own bank, so it is auto-capture only. Refunds stay
    // unsupported: a Eron bank-transfer refund needs the customer's bank account,
    // which UCS does not send.
    eron_supported_payment_methods.add(
        enums::PaymentMethod::BankTransfer,
        enums::PaymentMethodType::LocalBankTransfer,
        PaymentMethodDetails {
            mandates: enums::FeatureStatus::NotSupported,
            refunds: enums::FeatureStatus::NotSupported,
            supported_capture_methods: vec![enums::CaptureMethod::Automatic],
            specific_features: None,
        },
    );

    eron_supported_payment_methods.add(
        enums::PaymentMethod::BankTransfer,
        enums::PaymentMethodType::Tes,
        PaymentMethodDetails {
            mandates: enums::FeatureStatus::NotSupported,
            refunds: enums::FeatureStatus::NotSupported,
            supported_capture_methods: vec![],
            specific_features: None,
        },
    );

    eron_supported_payment_methods
});

static ERON_CONNECTOR_INFO: ConnectorInfo = ConnectorInfo {
    display_name: "Eron",
    description: "Eron — Latin American payments: WebPay, Transbank's Chilean card redirect (Chile only, CLP and USD), and local bank transfers in Chile (CLP and USD), Mexico (MXN and USD) and Brazil (BRL and USD). No card data passes through Hyperswitch.",
    connector_type: enums::HyperswitchConnectorCategory::PaymentGateway,
    integration_status: enums::ConnectorIntegrationStatus::Beta,
};

static ERON_SUPPORTED_WEBHOOK_FLOWS: [enums::EventClass; 1] = [enums::EventClass::Payouts];

impl ConnectorSpecifications for Eron {
    fn get_connector_about(&self) -> Option<&'static ConnectorInfo> {
        Some(&ERON_CONNECTOR_INFO)
    }

    fn get_supported_payment_methods(&self) -> Option<&'static SupportedPaymentMethods> {
        Some(&*ERON_SUPPORTED_PAYMENT_METHODS)
    }

    fn get_supported_webhook_flows(&self) -> Option<&'static [enums::EventClass]> {
        Some(&ERON_SUPPORTED_WEBHOOK_FLOWS)
    }

    #[cfg(feature = "payouts")]
    fn should_sync_payout_webhook(&self, _status: enums::PayoutStatus) -> bool {
        true
    }
}

#[cfg(all(test, feature = "payouts"))]
mod tests {
    use super::*;

    #[test]
    fn shared_eron_connector_retains_payments_and_payout_capabilities() {
        let connector = Eron::new();
        let methods = connector.get_supported_payment_methods();
        for (method, method_type) in [
            (
                enums::PaymentMethod::CardRedirect,
                enums::PaymentMethodType::CardRedirect,
            ),
            (
                enums::PaymentMethod::BankTransfer,
                enums::PaymentMethodType::LocalBankTransfer,
            ),
            (
                enums::PaymentMethod::BankTransfer,
                enums::PaymentMethodType::Tes,
            ),
        ] {
            let details = methods
                .and_then(|methods| methods.get(&method))
                .and_then(|types| types.get(&method_type));
            assert!(
                matches!(details, Some(details) if details.refunds == enums::FeatureStatus::NotSupported)
            );
        }
        assert_eq!(
            connector.get_supported_webhook_flows(),
            Some([enums::EventClass::Payouts].as_slice())
        );
        for status in [
            enums::PayoutStatus::Pending,
            enums::PayoutStatus::Success,
            enums::PayoutStatus::Reversed,
        ] {
            assert!(connector.should_sync_payout_webhook(status));
        }
    }
}
