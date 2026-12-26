//! API interface

/// authentication module
pub mod authentication;
/// authentication_v2 module
pub mod authentication_v2;
pub mod disputes;
pub mod disputes_v2;
pub mod files;
pub mod files_v2;
#[cfg(feature = "frm")]
pub mod fraud_check;
#[cfg(feature = "frm")]
pub mod fraud_check_v2;
pub mod gateway;
pub mod merchant_connector_webhook_management;
pub mod merchant_connector_webhook_management_v2;
pub mod payments;
pub mod payments_v2;
#[cfg(feature = "payouts")]
pub mod payouts;
#[cfg(feature = "payouts")]
pub mod payouts_v2;
pub mod refunds;
pub mod refunds_v2;
pub mod revenue_recovery;
pub mod revenue_recovery_v2;
pub mod subscriptions;
pub mod subscriptions_v2;
pub mod vault;
pub mod vault_v2;

use std::fmt::Debug;

use api_models::merchant_connector_webhook_management::{Scope, ScopeIdentifier};
use common_enums::{
    enums::{
        self, CallConnectorAction, CaptureMethod, EventClass, IntentStatus, PaymentAction,
        PaymentMethodType,
    },
    PaymentMethod,
};
use common_utils::{
    errors::CustomResult,
    request::{Method, Request, RequestContent},
};
use error_stack::ResultExt;
pub use hyperswitch_domain_models::router_request_types::CurrentFlowInfo;
use hyperswitch_domain_models::{
    connector_endpoints::Connectors,
    errors::api_error_response::ApiErrorResponse,
    payment_method_data::PaymentMethodData,
    router_data::{
        AccessToken, AccessTokenAuthenticationResponse, ConnectorAuthType, ErrorResponse,
        PaymentMethodToken, RouterData,
    },
    router_data_v2::{
        flow_common_types::{
            AuthenticationTokenFlowData, ConnectorWebhookConfigurationFlowData,
            WebhookSourceVerifyData,
        },
        AccessTokenFlowData, MandateRevokeFlowData, UasFlowData,
    },
    router_flow_types::{
        mandate_revoke::MandateRevoke,
        merchant_connector_webhook_management::{
            ConnectorWebhookGenerateSecret, ConnectorWebhookRegister,
        },
        AccessTokenAuth, AccessTokenAuthentication, Authenticate, AuthenticationConfirmation,
        PostAuthenticate, PreAuthenticate, ProcessIncomingWebhook, VerifyWebhookSource,
    },
    router_request_types::{
        self,
        merchant_connector_webhook_management::{
            ConnectorWebhookGenerateSecretRequest, ConnectorWebhookRegisterRequest,
        },
        unified_authentication_service::{
            UasAuthenticationRequestData, UasAuthenticationResponseData,
            UasConfirmationRequestData, UasPostAuthenticationRequestData,
            UasPreAuthenticationRequestData, UasWebhookRequestData,
        },
        AccessTokenAuthenticationRequestData, AccessTokenRequestData, MandateRevokeRequestData,
        VerifyWebhookSourceRequestData,
    },
    router_response_types::{
        self,
        merchant_connector_webhook_management::{
            ConnectorWebhookGenerateSecretResponse, ConnectorWebhookRegisterResponse,
        },
        ConnectorInfo, MandateRevokeResponseData, PaymentMethodDetails, RedirectCallback,
        RedirectForm, SupportedPaymentMethods, VerifyWebhookSourceResponseData,
    },
};
use hyperswitch_masking::Maskable;
use serde_json::json;

#[cfg(feature = "frm")]
pub use self::fraud_check::*;
#[cfg(feature = "frm")]
pub use self::fraud_check_v2::*;
#[cfg(feature = "payouts")]
pub use self::payouts::*;
#[cfg(feature = "payouts")]
pub use self::payouts_v2::*;
pub use self::{
    merchant_connector_webhook_management::*, payments::*, refunds::*, vault::*, vault_v2::*,
};
use crate::{
    api::subscriptions::Subscriptions, connector_integration_v2::ConnectorIntegrationV2, consts,
    errors, events::connector_api_logs::ConnectorEvent, metrics, types, webhooks,
};

/// Connector trait
pub trait Connector:
    Send
    + Refund
    + Payment
    + ConnectorRedirectResponse
    + webhooks::IncomingWebhook
    + ConnectorAccessToken
    + ConnectorAuthenticationToken
    + disputes::Dispute
    + files::FileUpload
    + ConnectorTransactionId
    + Payouts
    + ConnectorVerifyWebhookSource
    + FraudCheck
    + ConnectorMandateRevoke
    + authentication::ExternalAuthentication
    + TaxCalculation
    + UnifiedAuthenticationService
    + revenue_recovery::RevenueRecovery
    + ExternalVault
    + Subscriptions
    + WebhookRegister
    + WebhookGenerateSecret
{
}

impl<
        T: Refund
            + Payment
            + ConnectorRedirectResponse
            + Send
            + webhooks::IncomingWebhook
            + WebhookRegister
            + WebhookGenerateSecret
            + ConnectorAccessToken
            + ConnectorAuthenticationToken
            + disputes::Dispute
            + files::FileUpload
            + ConnectorTransactionId
            + Payouts
            + ConnectorVerifyWebhookSource
            + FraudCheck
            + ConnectorMandateRevoke
            + authentication::ExternalAuthentication
            + TaxCalculation
            + UnifiedAuthenticationService
            + revenue_recovery::RevenueRecovery
            + ExternalVault
            + Subscriptions,
    > Connector for T
{
}

/// Alias for Box<&'static (dyn Connector + Sync)>
pub type BoxedConnector = Box<&'static (dyn Connector + Sync)>;

/// type BoxedConnectorIntegration
pub type BoxedConnectorIntegration<'a, T, Req, Resp> =
    Box<&'a (dyn ConnectorIntegration<T, Req, Resp> + Send + Sync)>;

/// trait ConnectorIntegrationAny
pub trait ConnectorIntegrationAny<T, Req, Resp>: Send + Sync + 'static {
    /// fn get_connector_integration
    fn get_connector_integration(&self) -> BoxedConnectorIntegration<'_, T, Req, Resp>;
}

impl<S, T, Req, Resp> ConnectorIntegrationAny<T, Req, Resp> for S
where
    S: ConnectorIntegration<T, Req, Resp> + Send + Sync,
{
    fn get_connector_integration(&self) -> BoxedConnectorIntegration<'_, T, Req, Resp> {
        Box::new(self)
    }
}

/// trait ConnectorIntegration
pub trait ConnectorIntegration<T, Req, Resp>:
    ConnectorIntegrationAny<T, Req, Resp> + Sync + ConnectorCommon
{
    /// fn get_headers
    fn get_headers(
        &self,
        _req: &RouterData<T, Req, Resp>,
        _connectors: &Connectors,
    ) -> CustomResult<Vec<(String, Maskable<String>)>, errors::ConnectorError> {
        Ok(vec![])
    }

    /// fn get_content_type
    fn get_content_type(&self) -> &'static str {
        mime::APPLICATION_JSON.essence_str()
    }

    /// fn get_content_type
    fn get_accept_type(&self) -> &'static str {
        mime::APPLICATION_JSON.essence_str()
    }

    /// primarily used when creating signature based on request method of payment flow
    fn get_http_method(&self) -> Method {
        Method::Post
    }

    /// fn get_url
    fn get_url(
        &self,
        _req: &RouterData<T, Req, Resp>,
        _connectors: &Connectors,
    ) -> CustomResult<String, errors::ConnectorError> {
        Ok(String::new())
    }

    /// fn get_request_body
    fn get_request_body(
        &self,
        _req: &RouterData<T, Req, Resp>,
        _connectors: &Connectors,
    ) -> CustomResult<RequestContent, errors::ConnectorError> {
        Ok(RequestContent::Json(Box::new(json!(r#"{}"#))))
    }

    /// fn get_request_form_data
    fn get_request_form_data(
        &self,
        _req: &RouterData<T, Req, Resp>,
    ) -> CustomResult<Option<reqwest::multipart::Form>, errors::ConnectorError> {
        Ok(None)
    }

    /// fn build_request
    fn build_request(
        &self,
        req: &RouterData<T, Req, Resp>,
        _connectors: &Connectors,
    ) -> CustomResult<Option<Request>, errors::ConnectorError> {
        metrics::UNIMPLEMENTED_FLOW.add(
            1,
            router_env::metric_attributes!(("connector", req.connector.clone())),
        );
        Ok(None)
    }

    /// fn handle_response
    fn handle_response(
        &self,
        data: &RouterData<T, Req, Resp>,
        event_builder: Option<&mut ConnectorEvent>,
        _res: types::Response,
    ) -> CustomResult<RouterData<T, Req, Resp>, errors::ConnectorError>
    where
        T: Clone,
        Req: Clone,
        Resp: Clone,
    {
        event_builder.map(|e| e.set_error(json!({"error": "Not Implemented"})));
        Ok(data.clone())
    }

    /// fn get_error_response
    fn get_error_response(
        &self,
        res: types::Response,
        event_builder: Option<&mut ConnectorEvent>,
    ) -> CustomResult<ErrorResponse, errors::ConnectorError> {
        event_builder.map(|event| event.set_error(json!({"error": res.response.escape_ascii().to_string(), "status_code": res.status_code})));
        Ok(ErrorResponse::get_not_implemented())
    }

    /// fn get_5xx_error_response
    fn get_5xx_error_response(
        &self,
        res: types::Response,
        event_builder: Option<&mut ConnectorEvent>,
    ) -> CustomResult<ErrorResponse, errors::ConnectorError> {
        event_builder.map(|event| event.set_error(json!({"error": res.response.escape_ascii().to_string(), "status_code": res.status_code})));
        let error_message = match res.status_code {
            500 => "internal_server_error",
            501 => "not_implemented",
            502 => "bad_gateway",
            503 => "service_unavailable",
            504 => "gateway_timeout",
            505 => "http_version_not_supported",
            506 => "variant_also_negotiates",
            507 => "insufficient_storage",
            508 => "loop_detected",
            510 => "not_extended",
            511 => "network_authentication_required",
            _ => "unknown_error",
        };
        Ok(ErrorResponse {
            code: res.status_code.to_string(),
            message: error_message.to_string(),
            reason: String::from_utf8(res.response.to_vec()).ok(),
            status_code: res.status_code,
            attempt_status: None,
            connector_transaction_id: None,
            connector_response_reference_id: None,
            network_advice_code: None,
            network_decline_code: None,
            network_error_message: None,
            connector_metadata: None,
        })
    }

    /// whenever capture sync is implemented at the connector side, this method should be overridden
    fn get_multiple_capture_sync_method(
        &self,
    ) -> CustomResult<CaptureSyncMethod, errors::ConnectorError> {
        Err(errors::ConnectorError::NotImplemented("multiple capture sync".into()).into())
    }

    /// fn get_certificate
    fn get_certificate(
        &self,
        _req: &RouterData<T, Req, Resp>,
    ) -> CustomResult<Option<String>, errors::ConnectorError> {
        Ok(None)
    }

    /// fn get_certificate_key
    fn get_certificate_key(
        &self,
        _req: &RouterData<T, Req, Resp>,
    ) -> CustomResult<Option<String>, errors::ConnectorError> {
        Ok(None)
    }
}

/// Sync Methods for multiple captures
#[derive(Debug)]
pub enum CaptureSyncMethod {
    /// For syncing multiple captures individually
    Individual,
    /// For syncing multiple captures together
    Bulk,
}

/// Connector accepted currency unit as either "Base" or "Minor"
#[derive(Debug)]
pub enum CurrencyUnit {
    /// Base currency unit
    Base,
    /// Minor currency unit
    Minor,
}

/// The trait that provides the common
pub trait ConnectorCommon {
    /// Name of the connector (in lowercase).
    fn id(&self) -> &'static str;

    /// Connector accepted currency unit as either "Base" or "Minor"
    fn get_currency_unit(&self) -> CurrencyUnit {
        CurrencyUnit::Minor // Default implementation should be remove once it is implemented in all connectors
    }

    /// HTTP header used for authorization.
    fn get_auth_header(
        &self,
        _auth_type: &ConnectorAuthType,
    ) -> CustomResult<Vec<(String, Maskable<String>)>, errors::ConnectorError> {
        Ok(Vec::new())
    }

    /// HTTP `Content-Type` to be used for POST requests.
    /// Defaults to `application/json`.
    fn common_get_content_type(&self) -> &'static str {
        "application/json"
    }

    // FIXME write doc - think about this
    // fn headers(&self) -> Vec<(&str, &str)>;

    /// The base URL for interacting with the connector's API.
    fn base_url<'a>(&self, connectors: &'a Connectors) -> &'a str;

    /// common error response for a connector if it is same in all case
    fn build_error_response(
        &self,
        res: types::Response,
        _event_builder: Option<&mut ConnectorEvent>,
    ) -> CustomResult<ErrorResponse, errors::ConnectorError> {
        Ok(ErrorResponse {
            status_code: res.status_code,
            code: consts::NO_ERROR_CODE.to_string(),
            message: consts::NO_ERROR_MESSAGE.to_string(),
            reason: None,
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

/// Alternate API flow that must be made instead of the current flow.
/// For example, PreAuthenticate flow must be made instead of Authorize flow.
#[derive(Debug, Clone, Copy)]
pub enum AlternateFlow {
    /// Pre-authentication flow
    PreAuthenticate,
}

/// Single-use token support of the connector for a payment
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SingleUseTokenSupport {
    /// The payment can be made only via a single-use token
    Required,
    /// The payment can be made either via a single-use token or directly
    Supported,
    /// The payment can be made only directly, without a single-use token
    NotSupported,
}

/// The Preprocessing flow that must be made before the current flow.
///
/// For example, PreProcessing flow must be made before Authorize flow.
/// Or PostAuthenticate flow must be made before CompleteAuthorize flow for cybersource.
#[derive(Debug, Clone, Copy)]
pub enum PreProcessingFlowName {
    /// Authentication flow
    Authenticate,
    /// Post-authentication flow
    PostAuthenticate,
}

/// Response of the preprocessing flow
#[derive(Debug)]
pub struct PreProcessingFlowResponse<'a> {
    /// Payment response data from the preprocessing flow
    pub response: &'a Result<router_response_types::PaymentsResponseData, ErrorResponse>,
    /// Attempt status after the preprocessing flow
    pub attempt_status: enums::AttemptStatus,
}

/// Action to be taken for connector customer creation
#[derive(Debug, Clone, Default)]
pub enum ConnectorCustomerAction {
    /// Call the connector to create a customer
    CallConnectorCustomer,
    /// Use a customer ID generated at connector layer
    GeneratedCustomerId(String),
    /// No action required
    #[default]
    NoAction,
}

/// The trait that provides specifications about the connector
pub trait ConnectorSpecifications {
    /// Whether this connector consumes merchant-supplied multi-currency settlement details.
    fn is_multi_currency_processing_supported(&self) -> bool {
        false
    }

    /// Check if pre-authentication flow is required
    fn is_balance_check_flow_required(&self, _current_flow: CurrentFlowInfo) -> bool {
        false
    }
    /// Check if pre-authentication flow is required
    fn is_order_create_flow_required(&self, _current_flow: CurrentFlowInfo) -> bool {
        false
    }
    /// Check if pre-authentication flow is required
    fn is_pre_authentication_flow_required(&self, _current_flow: CurrentFlowInfo) -> bool {
        false
    }
    /// Check if authentication flow is required
    fn is_authentication_flow_required(&self, _current_flow: CurrentFlowInfo) -> bool {
        false
    }
    /// Check if post-authentication flow is required
    fn is_post_authentication_flow_required(&self, _current_flow: CurrentFlowInfo) -> bool {
        false
    }
    /// Check if pre-authenticate cancel flow is supported
    fn is_pre_authorize_cancel_supported(&self, _current_flow: CurrentFlowInfo) -> bool {
        false
    }
    /// Check if the connector supports revoking a payment-method-scoped connector token.
    fn is_connector_mandate_revoke_supported(&self, _current_flow: CurrentFlowInfo) -> bool {
        false
    }
    /// Check if connector should be called for UpdatePostConfirm
    fn should_call_connector_for_update_post_confirm(
        &self,
        _payment_method_type: Option<PaymentMethodType>,
        _intent_status: IntentStatus,
    ) -> bool {
        false
    }
    /// Check if settlement split flow is required
    fn is_settlement_split_call_required(&self, _current_flow: CurrentFlowInfo) -> bool {
        false
    }
    /// Check if payment trigger flow is required
    fn is_push_notification_flow_required(&self, _current_flow: CurrentFlowInfo) -> bool {
        false
    }
    /// Check if generate QR flow is required
    fn is_generate_qr_flow_required(&self, _current_flow: CurrentFlowInfo) -> bool {
        false
    }
    /// Preprocessing flow name if any, that must be made before the current flow.
    fn get_preprocessing_flow_if_needed(
        &self,
        _current_flow: CurrentFlowInfo,
    ) -> Option<PreProcessingFlowName> {
        None
    }
    /// If Some is returned, the returned api flow must be made instead of the current flow.
    fn get_alternate_flow_if_needed(
        &self,
        _current_flow: CurrentFlowInfo,
    ) -> Option<AlternateFlow> {
        None
    }
    /// Details related to payment method supported by the connector
    fn get_supported_payment_methods(&self) -> Option<&'static SupportedPaymentMethods> {
        None
    }

    /// Supported webhooks flows
    fn get_supported_webhook_flows(&self) -> Option<&'static [EventClass]> {
        None
    }

    /// Whether incoming webhooks must be received over a verified mTLS connection.
    fn is_webhook_mtls_required(&self) -> bool {
        false
    }

    /// Whether incoming webhook source IPs must be checked against allowed IP ranges.
    fn is_webhook_ip_verification_required(&self) -> bool {
        false
    }

    /// About the connector
    fn get_connector_about(&self) -> Option<&'static ConnectorInfo> {
        None
    }

    /// Check if connector should make another request to create an access token
    /// Connectors should override this method if they require an authentication token to create a new access token
    fn authentication_token_for_token_creation(&self) -> bool {
        false
    }

    /// Check if connector should make another request to create an customer
    /// Connectors should override this method if they require to create a connector customer
    fn should_call_connector_customer(
        &self,
        #[cfg(feature = "v1")]
        _payment_attempt: &hyperswitch_domain_models::payments::payment_attempt::PaymentAttempt,
    ) -> ConnectorCustomerAction {
        ConnectorCustomerAction::NoAction
    }

    /// Gateway specific metadata required for payment FRM requests.
    /// Connectors should override this method if they need to send connector specific metadata as part of the FRM request.
    #[cfg(feature = "frm")]
    fn get_payment_frm_metadata(
        &self,
        _payment_attempt: &hyperswitch_domain_models::payments::payment_attempt::PaymentAttempt,
    ) -> CustomResult<Option<common_utils::pii::SecretSerdeValue>, errors::ConnectorError> {
        Ok(None)
    }

    /// Gateway specific metadata required for payout FRM requests.
    /// Connectors should override this method if they need to send connector specific metadata as part of the FRM request.
    #[cfg(feature = "frm")]
    fn get_payout_frm_metadata(
        &self,
        _payout_attempt: &hyperswitch_domain_models::payouts::payout_attempt::PayoutAttempt,
    ) -> CustomResult<Option<common_utils::pii::SecretSerdeValue>, errors::ConnectorError> {
        Ok(None)
    }

    /// Validate if another operation is required
    fn is_payment_recurrence_operation_needed(
        &self,
        _setup_future_usage: Option<common_enums::FutureUsage>,
        _current_flow: Option<CurrentFlowInfo>,
    ) -> Option<bool> {
        Some(false)
    }

    /// Whether MIT payments may proceed for the selected connector-mandate status.
    /// `None` keeps the existing permissive behaviour for connectors that have not opted in to
    /// connector-mandate-status validation.
    fn should_allow_mit(
        &self,
        _mandate_status: enums::ConnectorMandateStatus,
        _current_flow: CurrentFlowInfo,
    ) -> Option<bool> {
        None
    }

    /// Whether SDK session token generation is enabled for this connector
    fn is_sdk_client_token_generation_enabled(&self) -> bool {
        false
    }

    /// Payment method types that support SDK session token generation
    fn supported_payment_method_types_for_sdk_client_token_generation(
        &self,
    ) -> Vec<PaymentMethodType> {
        vec![]
    }

    /// Validate if SDK session token generation is allowed for given payment method type
    fn validate_sdk_session_token_for_payment_method(
        &self,
        current_core_payment_method_type: &PaymentMethodType,
    ) -> bool {
        self.is_sdk_client_token_generation_enabled()
            && self
                .supported_payment_method_types_for_sdk_client_token_generation()
                .contains(current_core_payment_method_type)
    }

    /// Generate the connector request reference ID for a refund, once, when the refund is
    /// created. The value is stored on the refund and sent instead of `refund_id`.
    /// `None` (the default) keeps sending `refund_id`.
    ///
    /// `is_config_enabled_to_send_refund_id_as_connector_request_id` is the Superposition config
    /// `refunds.send_refund_id_as_connector_request_id`: the merchant asks for its own `refund_id`
    /// to be sent. Connectors with format rules decide whether `refund_id` satisfies them.
    fn generate_refund_connector_request_reference_id(
        &self,
        _refund_id: &str,
        _is_config_enabled_to_send_refund_id_as_connector_request_id: bool,
    ) -> Option<String> {
        None
    }

    #[cfg(not(feature = "v2"))]
    /// Generate connector request reference ID
    fn generate_connector_request_reference_id(
        &self,
        _payment_intent: &hyperswitch_domain_models::payments::PaymentIntent,
        payment_attempt: &hyperswitch_domain_models::payments::payment_attempt::PaymentAttempt,
        is_config_enabled_to_send_payment_id_as_connector_request_id: bool,
    ) -> String {
        // Send payment_id if config is enabled for a merchant, else send attempt_id
        if is_config_enabled_to_send_payment_id_as_connector_request_id {
            payment_attempt.payment_id.get_string_repr().to_owned()
        } else {
            payment_attempt.attempt_id.to_owned()
        }
    }

    #[cfg(feature = "v2")]
    /// Generate connector request reference ID
    fn generate_connector_request_reference_id(
        &self,
        payment_intent: &hyperswitch_domain_models::payments::PaymentIntent,
        payment_attempt: &hyperswitch_domain_models::payments::payment_attempt::PaymentAttempt,
    ) -> String {
        payment_intent
            .merchant_reference_id
            .as_ref()
            .map(|id| id.get_string_repr().to_owned())
            .unwrap_or_else(|| payment_attempt.id.get_string_repr().to_owned())
    }

    #[cfg(feature = "payouts")]
    /// Generate connector request reference ID for payout flows
    fn generate_payout_connector_request_reference_id(
        &self,
        payout_attempt: &hyperswitch_domain_models::payouts::payout_attempt::PayoutAttempt,
    ) -> String {
        // send payout_attempt_id as connector_request_reference_id for payout flows by default
        payout_attempt.payout_attempt_id.to_owned()
    }

    /// Is Authorize session token required before authorize
    fn is_authorize_session_token_call_required(
        &self,
        _current_flow: Option<CurrentFlowInfo>,
    ) -> bool {
        false
    }

    #[cfg(feature = "v1")]
    /// Generate connector customer reference ID for payments
    fn generate_connector_customer_id(
        &self,
        _customer_id: &Option<common_utils::id_type::CustomerId>,
        _merchant_id: &common_utils::id_type::MerchantId,
    ) -> Option<String> {
        None
    }

    #[cfg(feature = "v2")]
    /// Generate connector customer reference ID for payments
    fn generate_connector_customer_id(
        &self,
        _customer_id: &Option<common_utils::id_type::CustomerId>,
        _merchant_id: &common_utils::id_type::MerchantId,
    ) -> Option<String> {
        todo!()
    }

    /// Check if connector needs tokenization call before setup mandate flow
    fn should_call_tokenization_before_setup_mandate(&self) -> bool {
        true
    }

    /// Single-use token support of the connector in the authorize flow for the given payment method data and payment
    /// method token (e.g. pre-decrypted wallet token). The single-use token is created at the connector right before
    /// authorization and is used only for that payment, it is not stored at the connector and is unrelated to mandates.
    /// `None` means it is not implemented for the connector, and the default behaviour is followed.
    fn get_single_use_token_support(
        &self,
        _payment_method_data: &PaymentMethodData,
        _payment_method_token: Option<&PaymentMethodToken>,
    ) -> Option<SingleUseTokenSupport> {
        None
    }

    /// Single-use token support of the connector in the setup mandate flow for the given payment method data and
    /// payment method token (e.g. pre-decrypted wallet token). The single-use token is created at the connector right
    /// before the setup mandate call and is used only for that call.
    /// `None` means it is not implemented for the connector, and the default behaviour is followed.
    fn get_single_use_token_support_for_setup_mandate(
        &self,
        _payment_method_data: &PaymentMethodData,
        _payment_method_token: Option<&PaymentMethodToken>,
    ) -> Option<SingleUseTokenSupport> {
        None
    }

    /// Check if connector should trigger handle response without initiating a call to the connector
    fn should_trigger_handle_response_without_body(&self) -> bool {
        false
    }

    /// Returns the webhook registration plan for this connector.
    /// Given the requested scope returns a list of (identifier, webhook_url)` tuples. Each tuple corresponds to one connector integration call.
    fn get_webhook_registration_plan(
        &self,
        _scope: &Scope,
        _connectors: &Connectors,
    ) -> CustomResult<Vec<(ScopeIdentifier, String)>, errors::ConnectorError> {
        Ok(Vec::new())
    }

    /// Whether a verified payout webhook should trigger retrieval for the stored status.
    /// Connectors can opt in for terminal or non-terminal statuses.
    #[cfg(feature = "payouts")]
    fn should_sync_payout_webhook(&self, _status: common_enums::PayoutStatus) -> bool {
        false
    }
}

/// Extended trait for connector common to allow functions with generic type
pub trait ConnectorCommonExt<Flow, Req, Resp>:
    ConnectorCommon + ConnectorIntegration<Flow, Req, Resp>
{
    /// common header builder when every request for the connector have same headers
    fn build_headers(
        &self,
        _req: &RouterData<Flow, Req, Resp>,
        _connectors: &Connectors,
    ) -> CustomResult<Vec<(String, Maskable<String>)>, errors::ConnectorError> {
        Ok(Vec::new())
    }
}

/// trait ConnectorMandateRevoke
pub trait ConnectorMandateRevoke:
    ConnectorIntegration<MandateRevoke, MandateRevokeRequestData, MandateRevokeResponseData>
{
}

/// trait ConnectorMandateRevokeV2
pub trait ConnectorMandateRevokeV2:
    ConnectorIntegrationV2<
    MandateRevoke,
    MandateRevokeFlowData,
    MandateRevokeRequestData,
    MandateRevokeResponseData,
>
{
}

/// trait ConnectorAuthenticationToken
pub trait ConnectorAuthenticationToken:
    ConnectorIntegration<
    AccessTokenAuthentication,
    AccessTokenAuthenticationRequestData,
    AccessTokenAuthenticationResponse,
>
{
}

/// trait ConnectorAuthenticationTokenV2
pub trait ConnectorAuthenticationTokenV2:
    ConnectorIntegrationV2<
    AccessTokenAuthentication,
    AuthenticationTokenFlowData,
    AccessTokenAuthenticationRequestData,
    AccessTokenAuthenticationResponse,
>
{
}

/// trait ConnectorAccessToken
pub trait ConnectorAccessToken:
    ConnectorIntegration<AccessTokenAuth, AccessTokenRequestData, AccessToken>
{
}

/// trait ConnectorAccessTokenV2
pub trait ConnectorAccessTokenV2:
    ConnectorIntegrationV2<AccessTokenAuth, AccessTokenFlowData, AccessTokenRequestData, AccessToken>
{
}

/// trait ConnectorVerifyWebhookSource
pub trait ConnectorVerifyWebhookSource:
    ConnectorIntegration<
    VerifyWebhookSource,
    VerifyWebhookSourceRequestData,
    VerifyWebhookSourceResponseData,
>
{
}

/// trait ConnectorVerifyWebhookSourceV2
pub trait ConnectorVerifyWebhookSourceV2:
    ConnectorIntegrationV2<
    VerifyWebhookSource,
    WebhookSourceVerifyData,
    VerifyWebhookSourceRequestData,
    VerifyWebhookSourceResponseData,
>
{
}

/// trait UnifiedAuthenticationService
pub trait UnifiedAuthenticationService:
    ConnectorCommon
    + UasPreAuthentication
    + UasPostAuthentication
    + UasAuthenticationConfirmation
    + UasAuthentication
    + UasProcessWebhook
{
}

///trait UasProcessWebhook
pub trait UasProcessWebhook:
    ConnectorIntegration<ProcessIncomingWebhook, UasWebhookRequestData, UasAuthenticationResponseData>
{
}

/// trait UasPreAuthentication
pub trait UasPreAuthentication:
    ConnectorIntegration<
    PreAuthenticate,
    UasPreAuthenticationRequestData,
    UasAuthenticationResponseData,
>
{
}

/// trait UasPostAuthentication
pub trait UasPostAuthentication:
    ConnectorIntegration<
    PostAuthenticate,
    UasPostAuthenticationRequestData,
    UasAuthenticationResponseData,
>
{
}

/// trait UasAuthenticationConfirmation
pub trait UasAuthenticationConfirmation:
    ConnectorIntegration<
    AuthenticationConfirmation,
    UasConfirmationRequestData,
    UasAuthenticationResponseData,
>
{
}

/// trait UasAuthentication
pub trait UasAuthentication:
    ConnectorIntegration<Authenticate, UasAuthenticationRequestData, UasAuthenticationResponseData>
{
}

/// trait UnifiedAuthenticationServiceV2
pub trait UnifiedAuthenticationServiceV2:
    ConnectorCommon
    + UasPreAuthenticationV2
    + UasPostAuthenticationV2
    + UasAuthenticationV2
    + UasAuthenticationConfirmationV2
    + UasProcessWebhookV2
{
}

///trait UasPreAuthenticationV2
pub trait UasPreAuthenticationV2:
    ConnectorIntegrationV2<
    PreAuthenticate,
    UasFlowData,
    UasPreAuthenticationRequestData,
    UasAuthenticationResponseData,
>
{
}

/// trait UasPostAuthenticationV2
pub trait UasPostAuthenticationV2:
    ConnectorIntegrationV2<
    PostAuthenticate,
    UasFlowData,
    UasPostAuthenticationRequestData,
    UasAuthenticationResponseData,
>
{
}

/// trait UasAuthenticationConfirmationV2
pub trait UasAuthenticationConfirmationV2:
    ConnectorIntegrationV2<
    AuthenticationConfirmation,
    UasFlowData,
    UasConfirmationRequestData,
    UasAuthenticationResponseData,
>
{
}

///trait UasProcessWebhookV2
pub trait UasProcessWebhookV2:
    ConnectorIntegrationV2<
    ProcessIncomingWebhook,
    UasFlowData,
    UasWebhookRequestData,
    UasAuthenticationResponseData,
>
{
}

/// trait ConnectorVerifyWebhookSource
pub trait WebhookRegisterV2:
    ConnectorIntegrationV2<
    ConnectorWebhookRegister,
    ConnectorWebhookConfigurationFlowData,
    ConnectorWebhookRegisterRequest,
    ConnectorWebhookRegisterResponse,
>
{
}

/// trait WebhookGenerateSecretV2
pub trait WebhookGenerateSecretV2:
    ConnectorIntegrationV2<
    ConnectorWebhookGenerateSecret,
    ConnectorWebhookConfigurationFlowData,
    ConnectorWebhookGenerateSecretRequest,
    ConnectorWebhookGenerateSecretResponse,
>
{
}

/// trait UasAuthenticationV2
pub trait UasAuthenticationV2:
    ConnectorIntegrationV2<
    Authenticate,
    UasFlowData,
    UasAuthenticationRequestData,
    UasAuthenticationResponseData,
>
{
}

/// Connector-driven decision for the payment-method pre-call tokenization step.
///
/// `enabled` controls whether the connector tokenization flow (e.g. Datatrans
/// `POST /v1/aliases/tokenize`) runs before Authorize / SetupMandate, and
/// `long_lived_token` controls whether the resulting connector token is stored for
/// later reuse. This governs the pre-call token only; persisting a mandate alias
/// returned by a successful payment / setup is a separate flow.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ConnectorTokenizationDecision {
    /// Store the resulting connector token for future use when enabled.
    pub long_lived_token: bool,
    /// Call the connector's tokenization flow. An explicit `enabled: false` skips
    /// the connector tokenization call.
    pub enabled: bool,
}

/// trait ConnectorValidation
pub trait ConnectorValidation: ConnectorCommon + ConnectorSpecifications {
    /// Override connector tokenization eligibility (and pre-call token lifetime) for
    /// this request, based on the payment-method data.
    ///
    /// The TOML-based `[tokenization]` rules will be deprecated as connectors migrate
    /// to this hook. Return `None` to use those rules during migration. Return `Some`
    /// to override eligibility and token lifetime for the request. An explicit
    /// `enabled: false` skips the connector tokenization call.
    fn get_connector_tokenization_override(
        &self,
        _payment_method: PaymentMethod,
        _payment_method_type: Option<PaymentMethodType>,
        _payment_method_data: Option<&PaymentMethodData>,
    ) -> Option<ConnectorTokenizationDecision> {
        None
    }

    /// Validate, the payment request against the connector supported features
    fn validate_connector_against_payment_request(
        &self,
        capture_method: Option<CaptureMethod>,
        payment_method: PaymentMethod,
        pmt: Option<PaymentMethodType>,
    ) -> CustomResult<(), errors::ConnectorError> {
        let capture_method = capture_method.unwrap_or_default();
        let is_default_capture_method =
            [CaptureMethod::Automatic, CaptureMethod::SequentialAutomatic]
                .contains(&capture_method);
        let is_feature_supported = match self.get_supported_payment_methods() {
            Some(supported_payment_methods) => {
                let connector_payment_method_type_info = get_connector_payment_method_type_info(
                    supported_payment_methods,
                    payment_method,
                    pmt,
                    self.id(),
                )?;

                connector_payment_method_type_info
                    .map(|payment_method_type_info| {
                        payment_method_type_info
                            .supported_capture_methods
                            .contains(&capture_method)
                    })
                    .unwrap_or(true)
            }
            None => is_default_capture_method,
        };

        if is_feature_supported {
            Ok(())
        } else {
            Err(errors::ConnectorError::NotSupported {
                message: capture_method.to_string(),
                connector: self.id().into(),
            }
            .into())
        }
    }

    /// Validate setup requirements before creating a connector order.
    fn validate_setup_mandate_request(
        &self,
        _request: &router_request_types::SetupMandateRequestData,
    ) -> CustomResult<(), errors::ConnectorError> {
        Ok(())
    }

    /// fn validate_psync_reference_id
    fn validate_psync_reference_id(
        &self,
        data: &router_request_types::PaymentsSyncData,
        _is_three_ds: bool,
        _status: enums::AttemptStatus,
        _connector_meta_data: Option<common_utils::pii::SecretSerdeValue>,
    ) -> CustomResult<(), errors::ConnectorError> {
        data.connector_transaction_id
            .get_connector_transaction_id()
            .change_context(errors::ConnectorError::MissingConnectorTransactionID)
            .map(|_| ())
    }

    /// fn is_webhook_source_verification_mandatory
    fn is_webhook_source_verification_mandatory(&self) -> bool {
        false
    }

    /// Function to get dynamic access token key suffix from Connector
    fn get_access_token_key(
        &self,
        merchant_id: &common_utils::id_type::MerchantId,
        merchant_connector_id_or_connector_name: String,
        _current_flow: Option<CurrentFlowInfo>,
        _payment_method_type: Option<PaymentMethodType>,
        _is_mit_payment: Option<bool>,
    ) -> CustomResult<String, errors::ConnectorError> {
        Ok(common_utils::access_token::get_default_access_token_key(
            merchant_id,
            merchant_connector_id_or_connector_name,
        ))
    }
}

/// trait ConnectorRedirectResponse
pub trait ConnectorRedirectResponse {
    /// Callback endpoint required by this connector's browser redirect form.
    fn get_redirect_callback(&self, _form: &RedirectForm) -> Option<RedirectCallback> {
        None
    }

    /// Callback endpoint for connector notifications, separate from browser callbacks.
    fn get_notification_callback(&self) -> Option<RedirectCallback> {
        None
    }

    /// fn get_flow_type
    fn get_flow_type(
        &self,
        _query_params: &str,
        _json_payload: Option<serde_json::Value>,
        _action: PaymentAction,
    ) -> CustomResult<CallConnectorAction, errors::ConnectorError> {
        Ok(CallConnectorAction::Avoid)
    }
}

/// Empty trait for when payouts feature is disabled
#[cfg(not(feature = "payouts"))]
pub trait Payouts {}
/// Empty trait for when payouts feature is disabled
#[cfg(not(feature = "payouts"))]
pub trait PayoutsV2 {}

/// Empty trait for when frm feature is disabled
#[cfg(not(feature = "frm"))]
pub trait FraudCheck {}
/// Empty trait for when frm feature is disabled
#[cfg(not(feature = "frm"))]
pub trait FraudCheckV2 {}

fn get_connector_payment_method_type_info(
    supported_payment_method: &SupportedPaymentMethods,
    payment_method: PaymentMethod,
    payment_method_type: Option<PaymentMethodType>,
    connector: &'static str,
) -> CustomResult<Option<PaymentMethodDetails>, errors::ConnectorError> {
    let payment_method_details =
        supported_payment_method
            .get(&payment_method)
            .ok_or_else(|| errors::ConnectorError::NotSupported {
                message: payment_method.to_string(),
                connector: connector.into(),
            })?;

    payment_method_type
        .map(|pmt| {
            payment_method_details.get(&pmt).cloned().ok_or_else(|| {
                errors::ConnectorError::NotSupported {
                    message: format!("{payment_method} {pmt}"),
                    connector: connector.into(),
                }
                .into()
            })
        })
        .transpose()
}

/// ConnectorTransactionId trait
pub trait ConnectorTransactionId: ConnectorCommon + Sync {
    /// fn connector_transaction_id
    fn connector_transaction_id(
        &self,
        payment_attempt: &hyperswitch_domain_models::payments::payment_attempt::PaymentAttempt,
    ) -> Result<Option<String>, ApiErrorResponse> {
        Ok(payment_attempt
            .get_connector_payment_id()
            .map(ToString::to_string))
    }
}
