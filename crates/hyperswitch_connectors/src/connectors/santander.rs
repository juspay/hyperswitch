pub mod requests;
pub mod responses;
pub mod transformers;

use std::sync::LazyLock;

use api_models::{
    merchant_connector_webhook_management::{Scope, ScopeIdentifier},
    payments::PaymentIdType,
    webhooks::{IncomingWebhookEvent, ObjectReferenceId},
};
use common_enums::enums;
use common_utils::{
    crypto,
    errors::CustomResult,
    ext_traits::{ByteSliceExt, BytesExt, ValueExt},
    request::{Method, Request, RequestBuilder, RequestContent},
    types::{AmountConvertor, MinorUnit, StringMajorUnit, StringMajorUnitForConnector},
};
use error_stack::ResultExt;
use hyperswitch_domain_models::{
    router_data::{AccessToken, ErrorResponse, RouterData},
    router_flow_types::{
        access_token_auth::AccessTokenAuth,
        mandate_revoke::MandateRevoke,
        merchant_connector_webhook_management::{
            ConnectorWebhookGenerateSecret, ConnectorWebhookRegister,
        },
        payments::{
            Authorize, AuthorizeRetry, Capture, GenerateQr, PSync, PaymentMethodToken,
            PreAuthorizeVoid, PushNotification, Session, SetupMandate, Void,
        },
        refunds::{Execute, RSync},
        AuthorizeSessionToken, UpdatePostConfirm,
    },
    router_request_types::{
        merchant_connector_webhook_management::{
            ConnectorWebhookGenerateSecretRequest, ConnectorWebhookRegisterRequest,
        },
        AccessTokenRequestData, AuthorizeSessionTokenData, GenerateQrRequestData,
        MandateRevokeRequestData, PaymentMethodTokenizationData, PaymentsAuthorizeData,
        PaymentsAuthorizeRetryData, PaymentsCancelData, PaymentsCaptureData,
        PaymentsPreAuthorizeCancelData, PaymentsSessionData, PaymentsSyncData,
        PaymentsUpdatePostConfirmData, PushNotificationRequestData, RefundsData, ResponseId,
        SetupMandateRequestData,
    },
    router_response_types::{
        merchant_connector_webhook_management::{
            ConnectorWebhookGenerateSecretResponse, ConnectorWebhookRegisterResponse,
        },
        ConnectorInfo, MandateRevokeResponseData, PaymentMethodDetails, PaymentsResponseData,
        RefundsResponseData, SupportedPaymentMethods, SupportedPaymentMethodsExt,
    },
    types::{
        ConnectorWebhookRegisterRouterData, MandateRevokeRouterData, PaymentsAuthorizeRouterData,
        PaymentsAuthorizeSessionTokenRouterData, PaymentsCancelRouterData,
        PaymentsCaptureRouterData, PaymentsGenerateQrRouterData,
        PaymentsPreAuthorizeCancelRouterData, PaymentsPushNotificationRouterData,
        PaymentsSyncRouterData, PaymentsUpdatePostConfirmRouterData, RefundSyncRouterData,
        RefundsRouterData,
    },
};
use hyperswitch_interfaces::{
    api::{
        self, ConnectorCommon, ConnectorCommonExt, ConnectorIntegration, ConnectorSpecifications,
        ConnectorValidation, CurrentFlowInfo, GenerateConnectorWebhookSecret,
        WebhookGenerateSecret, WebhookRegister,
    },
    configs::Connectors,
    consts::{NO_ERROR_CODE, NO_ERROR_MESSAGE},
    errors,
    events::connector_api_logs::ConnectorEvent,
    types::{self, ConnectorWebhookRegisterType, RefreshTokenType, Response},
    webhooks,
};
use hyperswitch_masking::{Maskable, PeekInterface, Secret};

use crate::{
    connectors::santander::{
        requests::{
            AccessTokenUrlPath, SantanderAuthRequest, SantanderAuthType,
            SantanderBoletoWebhookRegisterRequest, SantanderCancelRecurrenceRequest,
            SantanderMetadataObject, SantanderPaymentRequest, SantanderPaymentsCancelRequest,
            SantanderPixAutomaticSolicitationRequest, SantanderRefundRequest, SantanderRouterData,
            SantanderSetupMandateRequest, SantanderWebhookRegisterRequest,
        },
        responses::{
            SanatanderAccessTokenResponse, SantanderBoletoWebhookRegisterResponse,
            SantanderCreatePixPayloadLocationResponse, SantanderEmptyResponse,
            SantanderErrorResponse, SantanderGenericErrorResponse, SantanderPaymentsResponse,
            SantanderPaymentsSyncResponse, SantanderPixAutomaticRecResponse,
            SantanderPixAutomaticSolicitationResponse, SantanderPixAutomaticoRecWebhookBody,
            SantanderPixQrWebhookBody, SantanderPixWebhookRegisterResponse,
            SantanderPreAuthorizeVoidResponse, SantanderRefundResponse, SantanderUpdateResponse,
            SantanderWebhookBody,
        },
    },
    constants::headers,
    types::{RefreshTokenRouterData, ResponseRouterData},
    utils::{
        self as connector_utils, convert_amount, PaymentsAuthorizeRequestData,
        RevokeMandateRequestData,
    },
};

#[derive(Clone)]
pub struct Santander {
    amount_converter: &'static (dyn AmountConvertor<Output = StringMajorUnit> + Sync),
}

impl Santander {
    pub fn new() -> &'static Self {
        &Self {
            amount_converter: &StringMajorUnitForConnector,
        }
    }
}

pub mod santander_constants {
    pub const SANTANDER_VERSION: &str = "v2";
    pub const PIX_MIN_LEN_PAYMENT_ID: usize = 26;
    pub const PIX_MAX_LEN_PAYMENT_ID: usize = 35;
    pub const BOLETO_MIN_LEN_PAYMENT_ID: usize = 13;
    pub const BOLETO_MAX_LEN_PAYMENT_ID: usize = 13;
}

impl api::Payment for Santander {}
impl api::PaymentSession for Santander {}
impl api::ConnectorAccessToken for Santander {}
impl api::MandateSetup for Santander {}
impl api::ConnectorMandateRevoke for Santander {}
impl api::PaymentAuthorize for Santander {}
impl api::PaymentAuthorizeRetry for Santander {}
impl api::PaymentAuthorizeSessionToken for Santander {}
impl api::PaymentSync for Santander {}
impl api::PaymentCapture for Santander {}
impl api::PaymentVoid for Santander {}
impl api::Refund for Santander {}
impl api::RefundExecute for Santander {}
impl api::RefundSync for Santander {}
impl api::PaymentToken for Santander {}
impl api::PaymentsPushNotification for Santander {}
impl api::PaymentsGenerateQr for Santander {}
impl api::PaymentPreAuthorizeVoid for Santander {}
impl api::PaymentUpdate for Santander {}
impl WebhookRegister for Santander {}
impl WebhookGenerateSecret for Santander {}
impl GenerateConnectorWebhookSecret for Santander {}
impl
    ConnectorIntegration<
        ConnectorWebhookGenerateSecret,
        ConnectorWebhookGenerateSecretRequest,
        ConnectorWebhookGenerateSecretResponse,
    > for Santander
{
}

impl ConnectorIntegration<PaymentMethodToken, PaymentMethodTokenizationData, PaymentsResponseData>
    for Santander
{
    // Not Implemented (R)
}

impl ConnectorIntegration<AuthorizeSessionToken, AuthorizeSessionTokenData, PaymentsResponseData>
    for Santander
{
    fn get_headers(
        &self,
        req: &PaymentsAuthorizeSessionTokenRouterData,
        connectors: &Connectors,
    ) -> CustomResult<Vec<(String, Maskable<String>)>, errors::ConnectorError> {
        self.build_headers(req, connectors)
    }

    fn get_content_type(&self) -> &'static str {
        self.common_get_content_type()
    }

    fn get_url(
        &self,
        req: &PaymentsAuthorizeSessionTokenRouterData,
        connectors: &Connectors,
    ) -> CustomResult<String, errors::ConnectorError> {
        match req.payment_method_type {
            Some(enums::PaymentMethodType::PixAutomaticoPush)
            | Some(enums::PaymentMethodType::PixAutomaticoQr) => {
                Ok(format!("{}api/v1/locrec", self.base_url(connectors)))
            }
            _ => Err(errors::ConnectorError::NotSupported {
                message: req.payment_method.to_string(),
                connector: "Santander".into(),
            }
            .into()),
        }
    }

    fn build_request(
        &self,
        req: &PaymentsAuthorizeSessionTokenRouterData,
        connectors: &Connectors,
    ) -> CustomResult<Option<Request>, errors::ConnectorError> {
        let auth_details = SantanderAuthType::try_from(&req.connector_auth_type)?;

        Ok(Some(
            RequestBuilder::new()
                .method(Method::Post)
                .url(&types::PaymentsPreAuthorizeType::get_url(
                    self, req, connectors,
                )?)
                .add_certificate(Some(auth_details.client_id))
                .add_certificate_key(Some(auth_details.client_secret))
                .attach_default_headers()
                .headers(types::PaymentsPreAuthorizeType::get_headers(
                    self, req, connectors,
                )?)
                .build(),
        ))
    }

    fn handle_response(
        &self,
        data: &PaymentsAuthorizeSessionTokenRouterData,
        event_builder: Option<&mut ConnectorEvent>,
        res: Response,
    ) -> CustomResult<PaymentsAuthorizeSessionTokenRouterData, errors::ConnectorError> {
        let response: SantanderCreatePixPayloadLocationResponse = res
            .response
            .parse_struct("SantanderCreatePixPayloadLocationResponse")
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

    fn get_5xx_error_response(
        &self,
        res: Response,
        event_builder: Option<&mut ConnectorEvent>,
    ) -> CustomResult<ErrorResponse, errors::ConnectorError> {
        self.build_error_response(res, event_builder)
    }
}

impl ConnectorIntegration<UpdatePostConfirm, PaymentsUpdatePostConfirmData, PaymentsResponseData>
    for Santander
{
    fn get_headers(
        &self,
        req: &RouterData<UpdatePostConfirm, PaymentsUpdatePostConfirmData, PaymentsResponseData>,
        connectors: &Connectors,
    ) -> CustomResult<Vec<(String, Maskable<String>)>, errors::ConnectorError> {
        self.build_headers(req, connectors)
    }

    fn get_content_type(&self) -> &'static str {
        self.common_get_content_type()
    }

    fn get_url(
        &self,
        req: &PaymentsUpdatePostConfirmRouterData,
        connectors: &Connectors,
    ) -> CustomResult<String, errors::ConnectorError> {
        let santander_mca_metadata = SantanderMetadataObject::try_from(&req.connector_meta_data)?;

        match req.payment_method {
            enums::PaymentMethod::BankTransfer => match req.payment_method_type {
                Some(enums::PaymentMethodType::PixQr) => {
                    let santander_variant = transformers::get_qr_code_type(
                        req.request.connector_attempt_metadata.clone(),
                    )
                    .ok_or(errors::ConnectorError::MissingRequiredField {
                        field_name: "metadata".into(),
                    })?;

                    match santander_variant {
                        enums::ExpiryType::Immediate => Ok(format!(
                            "{}api/v1/cob/{}",
                            self.base_url(connectors),
                            req.request.connector_transaction_id
                        )),
                        enums::ExpiryType::Scheduled => Ok(format!(
                            "{}api/v1/cobv/{}",
                            self.base_url(connectors),
                            req.request.connector_transaction_id
                        )),
                    }
                }
                _ => Err(errors::ConnectorError::NotSupported {
                    message: req.payment_method.to_string(),
                    connector: "Santander".into(),
                }
                .into()),
            },
            enums::PaymentMethod::Voucher => match req.payment_method_type {
                Some(enums::PaymentMethodType::Boleto) => {
                    let base_url = connectors
                        .santander
                        .secondary_base_url
                        .clone()
                        .ok_or(errors::ConnectorError::FailedToObtainIntegrationUrl)?;
                    let version = santander_constants::SANTANDER_VERSION;
                    let boleto_mca_metadata = santander_mca_metadata
                        .boleto
                        .ok_or(errors::ConnectorError::NoConnectorMetaData)?;
                    let workspace_id = boleto_mca_metadata
                        .workspace_id
                        .ok_or(errors::ConnectorError::MissingRequiredField {
                            field_name: "workspace_id".into(),
                        })?
                        .peek()
                        .to_string();
                    Ok(format!("{base_url}collection_bill_management/{version}/workspaces/{workspace_id}/bank_slips"))
                }
                _ => Err(errors::ConnectorError::NotSupported {
                    message: req.payment_method.to_string(),
                    connector: "Santander".into(),
                }
                .into()),
            },
            _ => Err(errors::ConnectorError::NotSupported {
                message: req.payment_method.to_string(),
                connector: "Santander".into(),
            }
            .into()),
        }
    }

    fn get_request_body(
        &self,
        req: &PaymentsUpdatePostConfirmRouterData,
        _connectors: &Connectors,
    ) -> CustomResult<RequestContent, errors::ConnectorError> {
        let connector_req = SantanderPaymentRequest::try_from(req)?;
        Ok(RequestContent::Json(Box::new(connector_req)))
    }

    fn build_request(
        &self,
        req: &PaymentsUpdatePostConfirmRouterData,
        connectors: &Connectors,
    ) -> CustomResult<Option<Request>, errors::ConnectorError> {
        let auth_details = SantanderAuthType::try_from(&req.connector_auth_type)?;
        Ok(Some(
            RequestBuilder::new()
                .method(Method::Patch)
                .url(&types::PaymentsUpdatePostConfirmType::get_url(
                    self, req, connectors,
                )?)
                .add_certificate(Some(auth_details.client_id))
                .add_certificate_key(Some(auth_details.client_secret))
                .attach_default_headers()
                .headers(types::PaymentsUpdatePostConfirmType::get_headers(
                    self, req, connectors,
                )?)
                .set_body(types::PaymentsUpdatePostConfirmType::get_request_body(
                    self, req, connectors,
                )?)
                .build(),
        ))
    }

    fn handle_response(
        &self,
        data: &PaymentsUpdatePostConfirmRouterData,
        event_builder: Option<&mut ConnectorEvent>,
        res: Response,
    ) -> CustomResult<PaymentsUpdatePostConfirmRouterData, errors::ConnectorError> {
        let response: SantanderUpdateResponse = res
            .response
            .parse_struct("SantanderUpdateResponse")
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

    fn get_5xx_error_response(
        &self,
        res: Response,
        event_builder: Option<&mut ConnectorEvent>,
    ) -> CustomResult<ErrorResponse, errors::ConnectorError> {
        self.build_error_response(res, event_builder)
    }
}

impl<Flow, Request, Response> ConnectorCommonExt<Flow, Request, Response> for Santander
where
    Self: ConnectorIntegration<Flow, Request, Response>,
{
    fn build_headers(
        &self,
        req: &RouterData<Flow, Request, Response>,
        _connectors: &Connectors,
    ) -> CustomResult<Vec<(String, Maskable<String>)>, errors::ConnectorError> {
        let access_token =
            req.access_token
                .clone()
                .ok_or(errors::ConnectorError::MissingRequiredField {
                    field_name: "access_token".into(),
                })?;
        let santander_mca_metadata = SantanderMetadataObject::try_from(&req.connector_meta_data)?;

        let client_id = match req.payment_method_type {
            Some(enums::PaymentMethodType::PixQr) => santander_mca_metadata
                .pix_qr
                .ok_or(errors::ConnectorError::NoConnectorMetaData)?
                .client_id
                .clone(),
            Some(enums::PaymentMethodType::PixAutomaticoPush) => {
                santander_mca_metadata
                    .pix_automatico_push
                    .ok_or(errors::ConnectorError::NoConnectorMetaData)?
                    .client_id
            }
            Some(enums::PaymentMethodType::PixAutomaticoQr) => {
                santander_mca_metadata
                    .pix_automatico_qr
                    .ok_or(errors::ConnectorError::NoConnectorMetaData)?
                    .client_id
            }
            Some(enums::PaymentMethodType::Boleto) => {
                santander_mca_metadata
                    .boleto
                    .ok_or(errors::ConnectorError::NoConnectorMetaData)?
                    .client_id
            }
            _ => {
                return Err(errors::ConnectorError::NotSupported {
                    message: req.payment_method.to_string(),
                    connector: "Santander".into(),
                }
                .into());
            }
        };

        let header = vec![
            (
                headers::AUTHORIZATION.to_string(),
                format!("Bearer {}", access_token.token.peek()).into(),
            ),
            (
                headers::CONTENT_TYPE.to_string(),
                self.common_get_content_type().to_string().into(),
            ),
            (
                headers::X_APPLICATION_KEY.to_string(),
                client_id.peek().to_owned().into(),
            ),
        ];

        Ok(header)
    }
}

impl ConnectorCommon for Santander {
    fn id(&self) -> &'static str {
        "santander"
    }

    fn get_currency_unit(&self) -> api::CurrencyUnit {
        api::CurrencyUnit::Minor
    }

    fn common_get_content_type(&self) -> &'static str {
        "application/json"
    }

    fn base_url<'a>(&self, connectors: &'a Connectors) -> &'a str {
        connectors.santander.base_url.as_ref()
    }

    fn build_error_response(
        &self,
        res: Response,
        event_builder: Option<&mut ConnectorEvent>,
    ) -> CustomResult<ErrorResponse, errors::ConnectorError> {
        let attempt_status = (400..500)
            .contains(&res.status_code)
            .then_some(enums::AttemptStatus::Failure);

        let response: SantanderErrorResponse =
            match res.response.parse_struct("SantanderErrorResponse") {
                Ok(response) => response,
                Err(error_msg) => {
                    event_builder.map(|event| {
                        event.set_error(serde_json::json!({
                            "error": res.response.escape_ascii().to_string(),
                            "status_code": res.status_code,
                        }))
                    });
                    router_env::logger::error!(deserialization_error =? error_msg);
                    let response_data = String::from_utf8(res.response.to_vec())
                        .change_context(errors::ConnectorError::ResponseDeserializationFailed)?;

                    return Ok(ErrorResponse {
                        status_code: res.status_code,
                        code: res.status_code.to_string(),
                        message: NO_ERROR_MESSAGE.to_string(),
                        reason: Some(response_data),
                        attempt_status,
                        connector_transaction_id: None,
                        connector_response_reference_id: None,
                        network_advice_code: None,
                        network_decline_code: None,
                        network_error_message: None,
                        connector_metadata: None,
                    });
                }
            };

        event_builder.map(|i| i.set_response_body(&response));
        router_env::logger::info!(connector_response=?response);

        match response {
            SantanderErrorResponse::PixQrCode(response) => {
                let message = response
                    .detail
                    .as_ref()
                    .cloned()
                    .unwrap_or_else(|| NO_ERROR_MESSAGE.to_string());

                let reason = response
                    .violacoes
                    .first()
                    .and_then(|v| match (&v.propriedade, &v.razao) {
                        (Some(prop), Some(raz)) => Some(format!("{}: {}", prop, raz)),
                        (Some(prop), None) => Some(prop.clone()),
                        (None, Some(raz)) => Some(raz.clone()),
                        (None, None) => None,
                    })
                    .or_else(|| Some(message.clone()));

                Ok(ErrorResponse {
                    status_code: res.status_code,
                    code: response.status.to_string(),
                    message,
                    reason,
                    attempt_status,
                    connector_transaction_id: None,
                    connector_response_reference_id: None,
                    network_advice_code: None,
                    network_decline_code: None,
                    network_error_message: None,
                    connector_metadata: None,
                })
            }
            SantanderErrorResponse::PixAutomatico(response) => {
                let (code, message, description) = match response {
                    responses::SantanderPixAutomaticoErrorResponse::PixAutomaticoVariant1(err) => {
                        let first_error = err.errors.first();
                        (
                            first_error
                                .map(|e| e.code.to_string())
                                .unwrap_or_else(|| NO_ERROR_CODE.to_string()),
                            first_error
                                .map(|e| e.message.clone())
                                .unwrap_or_else(|| NO_ERROR_MESSAGE.to_string()),
                            first_error
                                .map(|e| e.description.clone())
                                .unwrap_or_else(|| NO_ERROR_MESSAGE.to_string()),
                        )
                    }
                    responses::SantanderPixAutomaticoErrorResponse::PixAutomaticoVariant2(err) => (
                        err.code.to_string(),
                        err.message.clone(),
                        err.description.clone(),
                    ),
                };
                Ok(ErrorResponse {
                    status_code: res.status_code,
                    code,
                    message,
                    reason: Some(description),
                    attempt_status,
                    connector_transaction_id: None,
                    connector_response_reference_id: None,
                    network_advice_code: None,
                    network_decline_code: None,
                    network_error_message: None,
                    connector_metadata: None,
                })
            }
            SantanderErrorResponse::Boleto(response) => Ok(ErrorResponse {
                status_code: res.status_code,
                code: response.error_code.to_string(),
                message: response.error_message.clone(),
                reason: Some(
                    response
                        .errors
                        .as_ref()
                        .and_then(|v| v.first())
                        .map(|e| e.message.clone())
                        .unwrap_or_else(|| NO_ERROR_MESSAGE.to_string()),
                ),
                attempt_status,
                connector_transaction_id: None,
                connector_response_reference_id: None,
                network_advice_code: None,
                network_decline_code: None,
                network_error_message: None,
                connector_metadata: None,
            }),
            SantanderErrorResponse::Generic(error_response) => match error_response {
                SantanderGenericErrorResponse::Pattern1(response) => {
                    let message = response
                        .detail
                        .clone()
                        .unwrap_or_else(|| NO_ERROR_MESSAGE.to_string());

                    Ok(ErrorResponse {
                        status_code: res.status_code,
                        code: response
                            .status
                            .as_str()
                            .unwrap_or(NO_ERROR_CODE)
                            .to_string(),
                        message,
                        reason: response.detail.clone(),
                        attempt_status,
                        connector_transaction_id: None,
                        network_advice_code: None,
                        network_decline_code: None,
                        network_error_message: None,
                        connector_metadata: None,
                        connector_response_reference_id: None,
                    })
                }
                SantanderGenericErrorResponse::Pattern2(response) => {
                    let message = response
                        .details
                        .unwrap_or_else(|| NO_ERROR_MESSAGE.to_string());

                    Ok(ErrorResponse {
                        status_code: res.status_code,
                        code: NO_ERROR_CODE.to_string(),
                        message: message.clone(),
                        reason: Some(message),
                        attempt_status,
                        connector_transaction_id: None,
                        network_advice_code: None,
                        network_decline_code: None,
                        network_error_message: None,
                        connector_metadata: None,
                        connector_response_reference_id: None,
                    })
                }
                SantanderGenericErrorResponse::Pattern3(response) => {
                    let detail = response.fault.detail.error_code;

                    Ok(ErrorResponse {
                        status_code: res.status_code,
                        code: detail.clone(),
                        message: response.fault.fault_string,
                        reason: Some(detail),
                        attempt_status,
                        connector_transaction_id: None,
                        network_advice_code: None,
                        network_decline_code: None,
                        network_error_message: None,
                        connector_metadata: None,
                        connector_response_reference_id: None,
                    })
                }
                SantanderGenericErrorResponse::Pattern4(response) => {
                    let detail = response.detail;

                    Ok(ErrorResponse {
                        status_code: res.status_code,
                        code: detail.clone().unwrap_or(NO_ERROR_CODE.to_string()),
                        message: detail.unwrap_or(NO_ERROR_MESSAGE.to_string()),
                        reason: None,
                        attempt_status,
                        connector_transaction_id: None,
                        network_advice_code: None,
                        network_decline_code: None,
                        network_error_message: None,
                        connector_metadata: None,
                        connector_response_reference_id: None,
                    })
                }
            },
        }
    }
}

impl ConnectorValidation for Santander {
    fn get_access_token_key(
        &self,
        merchant_id: &common_utils::id_type::MerchantId,
        merchant_connector_id_or_connector_name: String,
        current_flow: Option<CurrentFlowInfo>,
        payment_method_type: Option<enums::PaymentMethodType>,
        is_mit_payment: Option<bool>,
    ) -> CustomResult<String, errors::ConnectorError> {
        let url_path = transformers::decide_access_token_key_suffix(
            current_flow.clone(),
            payment_method_type,
            is_mit_payment.unwrap_or(false),
        );

        let suffix = url_path.map(|path| match path {
            AccessTokenUrlPath::Leg1 => "pix",
            AccessTokenUrlPath::Leg2 => "pix_automatico",
            AccessTokenUrlPath::Boleto => "boleto",
        });

        match suffix {
            Some(suffix) => Ok(format!(
                "access_token_{}_{}_{}",
                merchant_id.get_string_repr(),
                merchant_connector_id_or_connector_name,
                suffix,
            )),
            None => Ok(common_utils::access_token::get_default_access_token_key(
                merchant_id,
                merchant_connector_id_or_connector_name,
            )),
        }
    }
}

impl ConnectorIntegration<Session, PaymentsSessionData, PaymentsResponseData> for Santander {
    //TODO: implement sessions flow
}

impl ConnectorIntegration<AccessTokenAuth, AccessTokenRequestData, AccessToken> for Santander {
    fn get_headers(
        &self,
        _req: &RefreshTokenRouterData,
        _connectors: &Connectors,
    ) -> CustomResult<Vec<(String, Maskable<String>)>, errors::ConnectorError> {
        Ok(vec![])
    }

    fn get_content_type(&self) -> &'static str {
        "application/x-www-form-urlencoded"
    }

    fn get_url(
        &self,
        req: &RefreshTokenRouterData,
        connectors: &Connectors,
    ) -> CustomResult<String, errors::ConnectorError> {
        let path = transformers::decide_access_token_key_suffix(
            req.request.current_flow.clone(),
            req.payment_method_type,
            req.recurring_mandate_payment_data.is_some(),
        )
        .ok_or(errors::ConnectorError::GenericError {
            error_message: "AccessToken URL decision".to_string(),
            error_object: serde_json::Value::Null,
        })?;

        match path {
            AccessTokenUrlPath::Leg1 => Ok(format!(
                "{}oauth/token?grant_type=client_credentials",
                connectors.santander.base_url
            )),
            AccessTokenUrlPath::Leg2 => Ok(format!(
                "{}auth/oauth/v2/token",
                connectors.santander.base_url
            )),
            AccessTokenUrlPath::Boleto => {
                let secondary_base_url = connectors.santander.secondary_base_url.clone().ok_or(
                    errors::ConnectorError::MissingRequiredField {
                        field_name: "secondary_base_url for Santander".into(),
                    },
                )?;
                Ok(format!("{}auth/oauth/v2/token", secondary_base_url))
            }
        }
    }

    fn get_request_body(
        &self,
        req: &RefreshTokenRouterData,
        _connectors: &Connectors,
    ) -> CustomResult<RequestContent, errors::ConnectorError> {
        let santander_mca_metadata = SantanderMetadataObject::try_from(&req.connector_meta_data)?;
        let connector_req = SantanderAuthRequest::try_from((req, &santander_mca_metadata))?;

        Ok(RequestContent::FormUrlEncoded(Box::new(connector_req)))
    }

    fn build_request(
        &self,
        req: &RefreshTokenRouterData,
        connectors: &Connectors,
    ) -> CustomResult<Option<Request>, errors::ConnectorError> {
        let auth_details = SantanderAuthType::try_from(&req.connector_auth_type)?;
        let req = Some(
            RequestBuilder::new()
                .method(Method::Post)
                .attach_default_headers()
                .headers(RefreshTokenType::get_headers(self, req, connectors)?)
                .url(&RefreshTokenType::get_url(self, req, connectors)?)
                .add_certificate(Some(auth_details.client_id))
                .add_certificate_key(Some(auth_details.client_secret))
                .set_body(RefreshTokenType::get_request_body(self, req, connectors)?)
                .build(),
        );
        Ok(req)
    }

    fn handle_response(
        &self,
        data: &RefreshTokenRouterData,
        event_builder: Option<&mut ConnectorEvent>,
        res: Response,
    ) -> CustomResult<RefreshTokenRouterData, errors::ConnectorError> {
        let response: SanatanderAccessTokenResponse = res
            .response
            .parse_struct("santander SanatanderAccessTokenResponse")
            .change_context(errors::ConnectorError::ResponseDeserializationFailed)?;

        event_builder.map(|i| i.set_response_body(&response));
        router_env::logger::info!(connector_response=?response);

        RouterData::try_from(ResponseRouterData {
            response,
            data: data.clone(),
            http_code: res.status_code,
        })
        .change_context(errors::ConnectorError::ResponseHandlingFailed)
    }

    fn get_error_response(
        &self,
        res: Response,
        event_builder: Option<&mut ConnectorEvent>,
    ) -> CustomResult<ErrorResponse, errors::ConnectorError> {
        self.build_error_response(res, event_builder)
    }

    fn get_5xx_error_response(
        &self,
        res: Response,
        event_builder: Option<&mut ConnectorEvent>,
    ) -> CustomResult<ErrorResponse, errors::ConnectorError> {
        self.build_error_response(res, event_builder)
    }
}

impl ConnectorIntegration<SetupMandate, SetupMandateRequestData, PaymentsResponseData>
    for Santander
{
    fn get_headers(
        &self,
        req: &RouterData<SetupMandate, SetupMandateRequestData, PaymentsResponseData>,
        connectors: &Connectors,
    ) -> CustomResult<Vec<(String, Maskable<String>)>, errors::ConnectorError> {
        self.build_headers(req, connectors)
    }

    fn get_content_type(&self) -> &'static str {
        self.common_get_content_type()
    }

    fn get_url(
        &self,
        _req: &RouterData<SetupMandate, SetupMandateRequestData, PaymentsResponseData>,
        connectors: &Connectors,
    ) -> CustomResult<String, errors::ConnectorError> {
        Ok(format!("{}api/v1/rec", self.base_url(connectors)))
    }

    fn get_request_body(
        &self,
        req: &RouterData<SetupMandate, SetupMandateRequestData, PaymentsResponseData>,
        _connectors: &Connectors,
    ) -> CustomResult<RequestContent, errors::ConnectorError> {
        let feature_metadata = req.request.feature_metadata.clone().ok_or(
            errors::ConnectorError::MissingRequiredField {
                field_name: "feature_metadata".into(),
            },
        )?;
        let fixed_rec_amount_in_minor = feature_metadata
            .get_optional_fixed_recurring_mit_amount_for_pix_automatico()
            .change_context(errors::ConnectorError::InvalidDataFormat {
                field_name: "feature_metadata.pix_automatico_additional_details".into(),
            })?;
        let min_rec_amount_in_minor = feature_metadata
            .get_optional_min_recurring_amount_for_pix_automatico()
            .change_context(errors::ConnectorError::InvalidDataFormat {
                field_name: "feature_metadata.pix_automatico_additional_details".into(),
            })?;
        let fixed_rec_amount = fixed_rec_amount_in_minor
            .map(|amount| convert_amount(self.amount_converter, amount, req.request.currency))
            .transpose()?;
        let min_rec_amount = min_rec_amount_in_minor
            .map(|amount| convert_amount(self.amount_converter, amount, req.request.currency))
            .transpose()?;
        let amount = convert_amount(
            self.amount_converter,
            req.request.minor_amount,
            req.request.currency,
        )?;

        let connector_router_data = SantanderRouterData::from((amount, req));
        let connector_req = SantanderSetupMandateRequest::try_from((
            &connector_router_data,
            fixed_rec_amount,
            min_rec_amount,
        ))?;
        Ok(RequestContent::Json(Box::new(connector_req)))
    }

    fn build_request(
        &self,
        req: &RouterData<SetupMandate, SetupMandateRequestData, PaymentsResponseData>,
        connectors: &Connectors,
    ) -> CustomResult<Option<Request>, errors::ConnectorError> {
        let auth_details = SantanderAuthType::try_from(&req.connector_auth_type)?;

        let request = Some(
            RequestBuilder::new()
                .method(Method::Post)
                .attach_default_headers()
                .headers(self.get_headers(req, connectors)?)
                .url(&self.get_url(req, connectors)?)
                .add_certificate(Some(auth_details.client_id))
                .add_certificate_key(Some(auth_details.client_secret))
                .set_body(self.get_request_body(req, connectors)?)
                .build(),
        );
        Ok(request)
    }

    fn handle_response(
        &self,
        data: &RouterData<SetupMandate, SetupMandateRequestData, PaymentsResponseData>,
        event_builder: Option<&mut ConnectorEvent>,
        res: Response,
    ) -> CustomResult<
        RouterData<SetupMandate, SetupMandateRequestData, PaymentsResponseData>,
        errors::ConnectorError,
    > {
        let response: responses::SantanderSetupMandateResponse = res
            .response
            .parse_struct("santander SantanderSetupMandateResponse")
            .change_context(errors::ConnectorError::ResponseDeserializationFailed)?;

        event_builder.map(|i| i.set_response_body(&response));
        router_env::logger::info!(connector_response=?response);

        RouterData::try_from(ResponseRouterData {
            response,
            data: data.clone(),
            http_code: res.status_code,
        })
        .change_context(errors::ConnectorError::ResponseHandlingFailed)
    }

    fn get_error_response(
        &self,
        res: Response,
        event_builder: Option<&mut ConnectorEvent>,
    ) -> CustomResult<ErrorResponse, errors::ConnectorError> {
        self.build_error_response(res, event_builder)
    }

    fn get_5xx_error_response(
        &self,
        res: Response,
        event_builder: Option<&mut ConnectorEvent>,
    ) -> CustomResult<ErrorResponse, errors::ConnectorError> {
        self.build_error_response(res, event_builder)
    }
}

impl ConnectorIntegration<MandateRevoke, MandateRevokeRequestData, MandateRevokeResponseData>
    for Santander
{
    fn get_headers(
        &self,
        req: &MandateRevokeRouterData,
        connectors: &Connectors,
    ) -> CustomResult<Vec<(String, Maskable<String>)>, errors::ConnectorError> {
        self.build_headers(req, connectors)
    }

    fn get_content_type(&self) -> &'static str {
        self.common_get_content_type()
    }

    fn get_url(
        &self,
        req: &MandateRevokeRouterData,
        connectors: &Connectors,
    ) -> CustomResult<String, errors::ConnectorError> {
        let id_rec = req.request.get_connector_mandate_id()?;
        Ok(format!(
            "{}api/v1/rec/{}",
            self.base_url(connectors),
            id_rec
        ))
    }

    fn get_request_body(
        &self,
        req: &MandateRevokeRouterData,
        _connectors: &Connectors,
    ) -> CustomResult<RequestContent, errors::ConnectorError> {
        let connector_req = SantanderCancelRecurrenceRequest::try_from(req)?;
        Ok(RequestContent::Json(Box::new(connector_req)))
    }

    fn build_request(
        &self,
        req: &MandateRevokeRouterData,
        connectors: &Connectors,
    ) -> CustomResult<Option<Request>, errors::ConnectorError> {
        let auth_details = SantanderAuthType::try_from(&req.connector_auth_type)?;
        Ok(Some(
            RequestBuilder::new()
                .method(Method::Patch)
                .url(&self.get_url(req, connectors)?)
                .add_certificate(Some(auth_details.client_id))
                .add_certificate_key(Some(auth_details.client_secret))
                .attach_default_headers()
                .headers(self.get_headers(req, connectors)?)
                .set_body(self.get_request_body(req, connectors)?)
                .build(),
        ))
    }

    fn handle_response(
        &self,
        data: &MandateRevokeRouterData,
        event_builder: Option<&mut ConnectorEvent>,
        res: Response,
    ) -> CustomResult<MandateRevokeRouterData, errors::ConnectorError> {
        let response: SantanderPixAutomaticRecResponse = res
            .response
            .parse_struct("santander SantanderPixAutomaticRecResponse")
            .change_context(errors::ConnectorError::ResponseDeserializationFailed)?;

        event_builder.map(|i| i.set_response_body(&response));
        router_env::logger::info!(connector_response=?response);

        RouterData::try_from(ResponseRouterData {
            response,
            data: data.clone(),
            http_code: res.status_code,
        })
        .change_context(errors::ConnectorError::ResponseHandlingFailed)
    }

    fn get_error_response(
        &self,
        res: Response,
        event_builder: Option<&mut ConnectorEvent>,
    ) -> CustomResult<ErrorResponse, errors::ConnectorError> {
        self.build_error_response(res, event_builder)
    }

    fn get_5xx_error_response(
        &self,
        res: Response,
        event_builder: Option<&mut ConnectorEvent>,
    ) -> CustomResult<ErrorResponse, errors::ConnectorError> {
        self.build_error_response(res, event_builder)
    }
}

impl ConnectorIntegration<PushNotification, PushNotificationRequestData, PaymentsResponseData>
    for Santander
{
    fn get_headers(
        &self,
        req: &PaymentsPushNotificationRouterData,
        connectors: &Connectors,
    ) -> CustomResult<Vec<(String, Maskable<String>)>, errors::ConnectorError> {
        self.build_headers(req, connectors)
    }

    fn get_content_type(&self) -> &'static str {
        self.common_get_content_type()
    }

    fn get_url(
        &self,
        _req: &PaymentsPushNotificationRouterData,
        connectors: &Connectors,
    ) -> CustomResult<String, errors::ConnectorError> {
        Ok(format!("{}api/v1/solicrec", self.base_url(connectors)))
    }

    fn get_request_body(
        &self,
        req: &PaymentsPushNotificationRouterData,
        _connectors: &Connectors,
    ) -> CustomResult<RequestContent, errors::ConnectorError> {
        let connector_req = SantanderPixAutomaticSolicitationRequest::try_from(req)?;
        Ok(RequestContent::Json(Box::new(connector_req)))
    }

    fn build_request(
        &self,
        req: &PaymentsPushNotificationRouterData,
        connectors: &Connectors,
    ) -> CustomResult<Option<Request>, errors::ConnectorError> {
        let auth_details = SantanderAuthType::try_from(&req.connector_auth_type)?;

        let builder = RequestBuilder::new()
            .method(Method::Post)
            .url(&types::PaymentsPushNotificationType::get_url(
                self, req, connectors,
            )?)
            .add_certificate(Some(auth_details.client_id))
            .add_certificate_key(Some(auth_details.client_secret))
            .attach_default_headers()
            .headers(types::PaymentsPushNotificationType::get_headers(
                self, req, connectors,
            )?)
            .set_body(types::PaymentsPushNotificationType::get_request_body(
                self, req, connectors,
            )?);

        Ok(Some(builder.build()))
    }

    fn handle_response(
        &self,
        data: &PaymentsPushNotificationRouterData,
        event_builder: Option<&mut ConnectorEvent>,
        res: Response,
    ) -> CustomResult<PaymentsPushNotificationRouterData, errors::ConnectorError> {
        let response: SantanderPixAutomaticSolicitationResponse = res
            .response
            .parse_struct("SantanderPixAutomaticSolicitationResponse")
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

    fn get_5xx_error_response(
        &self,
        res: Response,
        event_builder: Option<&mut ConnectorEvent>,
    ) -> CustomResult<ErrorResponse, errors::ConnectorError> {
        self.build_error_response(res, event_builder)
    }
}

impl ConnectorIntegration<Authorize, PaymentsAuthorizeData, PaymentsResponseData> for Santander {
    fn get_headers(
        &self,
        req: &PaymentsAuthorizeRouterData,
        connectors: &Connectors,
    ) -> CustomResult<Vec<(String, Maskable<String>)>, errors::ConnectorError> {
        self.build_headers(req, connectors)
    }

    fn get_content_type(&self) -> &'static str {
        self.common_get_content_type()
    }

    fn get_url(
        &self,
        req: &PaymentsAuthorizeRouterData,
        connectors: &Connectors,
    ) -> CustomResult<String, errors::ConnectorError> {
        let santander_mca_metadata = SantanderMetadataObject::try_from(&req.connector_meta_data)?;

        match req.payment_method {
            enums::PaymentMethod::BankTransfer => match req.request.payment_method_type {
                Some(enums::PaymentMethodType::PixQr)
                | Some(enums::PaymentMethodType::PixAutomaticoQr) => {
                    // Check if this is a MIT (Merchant Initiated Transaction) for PixAutomaticoPush or PixAutomaticoQr
                    if req.request.is_mit_payment() {
                        // For MIT payments, use cobr endpoint (recurring charge endpoint)
                        return Ok(format!(
                            "{}api/v1/cobr/{}",
                            self.base_url(connectors),
                            req.connector_request_reference_id,
                        ));
                    }
                    match &req
                        .request
                        .feature_metadata
                        .as_ref()
                        .and_then(|f| f.pix_additional_details.as_ref())
                    {
                        Some(api_models::payments::PixAdditionalDetails::Immediate(_immediate)) => {
                            Ok(format!(
                                "{}api/v1/cob/{}",
                                self.base_url(connectors),
                                req.connector_request_reference_id
                            ))
                        }
                        Some(api_models::payments::PixAdditionalDetails::Scheduled(_scheduled)) => {
                            Ok(format!(
                                "{}api/v1/cobv/{}",
                                self.base_url(connectors),
                                req.connector_request_reference_id
                            ))
                        }
                        None => Err(errors::ConnectorError::MissingRequiredField {
                            field_name: "pix_additional_details".into(),
                        }
                        .into()),
                    }
                }
                Some(enums::PaymentMethodType::PixAutomaticoPush) => {
                    // For PixAutomaticoPush MIT, use cobr endpoint
                    if req.request.is_mit_payment() {
                        Ok(format!(
                            "{}api/v1/cobr/{}",
                            self.base_url(connectors),
                            req.connector_request_reference_id,
                        ))
                    } else {
                        Err(errors::ConnectorError::NotSupported {
                            message: req.payment_method.to_string(),
                            connector: "Santander".into(),
                        }
                        .into())
                    }
                }
                _ => Err(errors::ConnectorError::NotSupported {
                    message: req.payment_method.to_string(),
                    connector: "Santander".into(),
                }
                .into()),
            },
            enums::PaymentMethod::Voucher => match req.request.payment_method_type {
                Some(enums::PaymentMethodType::Boleto) => {
                    let boleto_mca_metadata = santander_mca_metadata
                        .boleto
                        .ok_or(errors::ConnectorError::NoConnectorMetaData)?;
                    let secondary_base_url =
                        connectors.santander.secondary_base_url.clone().ok_or(
                            errors::ConnectorError::MissingRequiredField {
                                field_name: "secondary_base_url for Santander".into(),
                            },
                        )?;
                    let workspace_id = boleto_mca_metadata
                        .workspace_id
                        .ok_or(errors::ConnectorError::MissingRequiredField {
                            field_name: "workspace_id".into(),
                        })?
                        .peek()
                        .to_string();

                    Ok(format!(
                        "{}collection_bill_management/{}/workspaces/{}/bank_slips",
                        secondary_base_url,
                        santander_constants::SANTANDER_VERSION,
                        workspace_id,
                    ))
                }
                _ => Err(errors::ConnectorError::NotSupported {
                    message: req.payment_method.to_string(),
                    connector: "Santander".into(),
                }
                .into()),
            },
            _ => Err(errors::ConnectorError::NotSupported {
                message: req.payment_method.to_string(),
                connector: "Santander".into(),
            }
            .into()),
        }
    }

    fn get_request_body(
        &self,
        req: &PaymentsAuthorizeRouterData,
        _connectors: &Connectors,
    ) -> CustomResult<RequestContent, errors::ConnectorError> {
        let amount = convert_amount(
            self.amount_converter,
            req.request.minor_amount,
            req.request.currency,
        )?;

        let connector_router_data = SantanderRouterData::from((amount, req));
        let connector_req = SantanderPaymentRequest::try_from(&connector_router_data)?;
        Ok(RequestContent::Json(Box::new(connector_req)))
    }

    fn build_request(
        &self,
        req: &PaymentsAuthorizeRouterData,
        connectors: &Connectors,
    ) -> CustomResult<Option<Request>, errors::ConnectorError> {
        let auth_details = SantanderAuthType::try_from(&req.connector_auth_type)?;
        let method: Result<Method, error_stack::Report<errors::ConnectorError>> =
            match req.payment_method_type {
                Some(enums::PaymentMethodType::PixQr)
                | Some(enums::PaymentMethodType::PixAutomaticoQr)
                | Some(enums::PaymentMethodType::PixAutomaticoPush) => Ok(Method::Put),
                Some(enums::PaymentMethodType::Boleto) => Ok(Method::Post),
                _ => Err(errors::ConnectorError::NotSupported {
                    message: req.payment_method.to_string(),
                    connector: "Santander".into(),
                }
                .into()),
            };
        Ok(Some(
            RequestBuilder::new()
                .method(method?)
                .url(&types::PaymentsAuthorizeType::get_url(
                    self, req, connectors,
                )?)
                .add_certificate(Some(auth_details.client_id))
                .add_certificate_key(Some(auth_details.client_secret))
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
        let response: SantanderPaymentsResponse = res
            .response
            .parse_struct("Santander PaymentsAuthorizeResponse")
            .change_context(errors::ConnectorError::ResponseDeserializationFailed)?;

        let original_amount = match response {
            SantanderPaymentsResponse::PixQRCode(ref pix_data) => pix_data.valor.original.clone(),
            SantanderPaymentsResponse::Boleto(ref boleto_data) => boleto_data.nominal_value.clone(),
            SantanderPaymentsResponse::PixAutomaticoCobr(ref automatico_data) => {
                automatico_data.valor.original.clone()
            }
        };

        event_builder.map(|i| i.set_response_body(&response));
        router_env::logger::info!(connector_response=?response);

        let response_integrity_object = connector_utils::get_authorise_integrity_object(
            self.amount_converter,
            original_amount,
            enums::Currency::BRL.to_string(),
        )?;

        let new_router_data = RouterData::try_from(ResponseRouterData {
            response,
            data: data.clone(),
            http_code: res.status_code,
        });

        new_router_data
            .change_context(errors::ConnectorError::ResponseHandlingFailed)
            .map(|mut router_data| {
                router_data.request.integrity_object = Some(response_integrity_object);
                router_data
            })
    }

    fn get_error_response(
        &self,
        res: Response,
        event_builder: Option<&mut ConnectorEvent>,
    ) -> CustomResult<ErrorResponse, errors::ConnectorError> {
        self.build_error_response(res, event_builder)
    }

    fn get_5xx_error_response(
        &self,
        res: Response,
        event_builder: Option<&mut ConnectorEvent>,
    ) -> CustomResult<ErrorResponse, errors::ConnectorError> {
        self.build_error_response(res, event_builder)
    }
}

type SantanderRetryRouterData =
    RouterData<AuthorizeRetry, PaymentsAuthorizeRetryData, PaymentsResponseData>;

fn pix_retry_dates(metadata: Option<&api_models::payments::FeatureMetadata>) -> &[String] {
    match metadata.and_then(|metadata| metadata.pix_automatico_additional_details.as_ref()) {
        Some(api_models::payments::PixAutomaticoAdditionalDetails::PixAutomaticoMit(mit)) => {
            &mit.retry_dates
        }
        _ => &[],
    }
}

fn pix_retry_settlement_date(
    metadata: Option<&api_models::payments::FeatureMetadata>,
    attempt_count: i16,
) -> Option<time::Date> {
    // The original charge is attempt 1. The three retries use attempts 2 through 4.
    if !(2..=4).contains(&attempt_count) {
        return None;
    }
    let retry_index = usize::try_from(attempt_count - 2).ok()?;
    let date = pix_retry_dates(metadata).get(retry_index)?;
    time::Date::parse(
        date,
        time::macros::format_description!("[year]-[month]-[day]"),
    )
    .ok()
}

struct CobrAttempt<'a> {
    kind: &'a str,
    date: Option<&'a str>,
    status: &'a str,
    rejection: Option<&'a responses::SantanderCobrAttemptRejection>,
}

fn reconcile_cobr_attempt(
    request: &PaymentsSyncData,
    response: &SantanderPaymentsSyncResponse,
    status_code: u16,
) -> Option<Result<enums::AttemptStatus, ErrorResponse>> {
    let retry_date = request
        .connector_meta
        .as_ref()
        .and_then(|metadata| metadata.get("pix_native_retry_date"))
        .and_then(serde_json::Value::as_str);
    if retry_date.is_none() && pix_retry_dates(request.feature_metadata.as_ref()).is_empty() {
        return None;
    }

    let (txid, status, attempts) = match response {
        SantanderPaymentsSyncResponse::PixAutomaticoCobrSync(charge) => (
            &charge.txid,
            match charge.status {
                responses::SantanderPixAutomaticoCobrStatus::Criada => "CRIADA",
                responses::SantanderPixAutomaticoCobrStatus::Ativa => "ATIVA",
                responses::SantanderPixAutomaticoCobrStatus::Concluida => "CONCLUIDA",
                responses::SantanderPixAutomaticoCobrStatus::Expirada => "EXPIRADA",
                responses::SantanderPixAutomaticoCobrStatus::Rejeitada => "REJEITADA",
                responses::SantanderPixAutomaticoCobrStatus::Cancelada => "CANCELADA",
            },
            charge
                .tentativas
                .iter()
                .flatten()
                .map(|attempt| CobrAttempt {
                    kind: &attempt.tipo,
                    date: attempt.data_liquidacao.as_deref(),
                    status: &attempt.status,
                    rejection: attempt.rejeicao.as_ref(),
                })
                .collect::<Vec<_>>(),
        ),
        SantanderPaymentsSyncResponse::PixAutomaticoCobrWebhook(charge) => {
            let charge = charge.cobsr.first()?;
            (
                &charge.txid,
                match charge.status {
                    responses::SantanderPixAutomaticoCobrWebhookStatus::Criada => "CRIADA",
                    responses::SantanderPixAutomaticoCobrWebhookStatus::Ativa => "ATIVA",
                    responses::SantanderPixAutomaticoCobrWebhookStatus::Concluida => "CONCLUIDA",
                    responses::SantanderPixAutomaticoCobrWebhookStatus::Expirada => "EXPIRADA",
                    responses::SantanderPixAutomaticoCobrWebhookStatus::Rejeitada => "REJEITADA",
                    responses::SantanderPixAutomaticoCobrWebhookStatus::Cancelada => "CANCELADA",
                    responses::SantanderPixAutomaticoCobrWebhookStatus::Unknown => return None,
                },
                charge
                    .tentativas
                    .iter()
                    .flatten()
                    .map(|attempt| CobrAttempt {
                        kind: &attempt.tipo,
                        date: attempt.data_liquidacao.as_deref(),
                        status: &attempt.status,
                        rejection: attempt.rejeicao.as_ref(),
                    })
                    .collect(),
            )
        }
        _ => return None,
    };
    if matches!(status, "CONCLUIDA" | "CANCELADA") {
        return None;
    }

    let expected_attempt = attempts.iter().rev().find(|attempt| match retry_date {
        Some(date) => attempt.kind == "NTAG" && attempt.date == Some(date),
        None => attempt.kind == "AGND",
    });
    let (failure_status, rejection) = match expected_attempt {
        Some(attempt) if matches!(attempt.status, "REJEITADA" | "EXPIRADA" | "CANCELADA") => {
            (attempt.status, attempt.rejection)
        }
        // Let a fresh, terminal charge response reconcile an attempt if history is omitted.
        // Without a matching failure, that response cannot trigger another native retry.
        None if retry_date.is_some()
            && attempts.is_empty()
            && matches!(status, "REJEITADA" | "EXPIRADA")
            && matches!(
                response,
                SantanderPaymentsSyncResponse::PixAutomaticoCobrSync(_)
            ) =>
        {
            return None;
        }
        // Shared TXIDs can have several old failures. Wait for evidence about this retry.
        _ if retry_date.is_some() => return Some(Ok(enums::AttemptStatus::Pending)),
        None if matches!(status, "REJEITADA" | "EXPIRADA") => (status, None),
        _ => return None,
    };

    Some(Err(ErrorResponse {
        code: rejection
            .map_or(failure_status, |reason| &reason.codigo)
            .to_owned(),
        message: rejection
            .map_or(failure_status, |reason| &reason.descricao)
            .to_owned(),
        reason: rejection.map(|reason| reason.descricao.clone()),
        status_code,
        attempt_status: Some(enums::AttemptStatus::Failure),
        connector_transaction_id: Some(txid.clone()),
        ..ErrorResponse::default()
    }))
}

#[cfg(test)]
mod native_retry_tests {
    use api_models::payments::{
        FeatureMetadata, PixAutomaticoAdditionalDetails, PixAutomaticoMitData,
    };

    use super::*;

    fn mit_retry_metadata(retry_dates: &[&str]) -> FeatureMetadata {
        FeatureMetadata {
            pix_automatico_additional_details: Some(
                PixAutomaticoAdditionalDetails::PixAutomaticoMit(PixAutomaticoMitData {
                    receiver_details: None,
                    mandate_execution_date: None,
                    retry_dates: retry_dates.iter().map(|date| (*date).to_owned()).collect(),
                    auto_adjust_date: None,
                }),
            ),
            ..Default::default()
        }
    }

    #[test]
    fn gsm_retry_requires_a_configured_date_for_the_attempt() {
        let connector = Santander::new();
        let psync = |payment_method_type, feature_metadata, off_session| CurrentFlowInfo::Psync {
            request_data: Box::new(PaymentsSyncData {
                payment_method_type: Some(payment_method_type),
                feature_metadata,
                off_session,
                ..Default::default()
            }),
        };
        let retry_dates = ["2026-12-16", "2027-01-15", "2027-02-20", "2027-03-18"];
        let mit_metadata = mit_retry_metadata(&retry_dates);
        for payment_method_type in [
            enums::PaymentMethodType::PixAutomaticoPush,
            enums::PaymentMethodType::PixAutomaticoQr,
        ] {
            let mit_sync = psync(payment_method_type, Some(mit_metadata.clone()), Some(true));
            for attempt_count in 2..=4 {
                assert!(connector.should_do_gsm_retry(&mit_sync, attempt_count));
            }
            assert!(!connector.should_do_gsm_retry(&mit_sync, 1));
            assert!(!connector.should_do_gsm_retry(&mit_sync, 5));
            let sync_without_metadata = psync(payment_method_type, None, Some(true));
            assert!(!connector.should_do_gsm_retry(&sync_without_metadata, 2));
            let sync_with_one_date = psync(
                payment_method_type,
                Some(mit_retry_metadata(&["2026-12-16"])),
                Some(true),
            );
            assert!(!connector.should_do_gsm_retry(&sync_with_one_date, 3));
            for off_session in [Some(false), None] {
                let sync = psync(payment_method_type, Some(mit_metadata.clone()), off_session);
                assert!(!connector.should_do_gsm_retry(&sync, 2));
            }
        }
        let pix_qr_sync = psync(
            enums::PaymentMethodType::PixQr,
            Some(mit_metadata),
            Some(true),
        );
        assert!(!connector.should_do_gsm_retry(&pix_qr_sync, 2));
        assert!(!connector.should_do_gsm_retry(&CurrentFlowInfo::Execute, 2));
    }

    #[test]
    fn native_retry_attempt_metadata_contains_the_requested_date() {
        let connector = Santander::new();
        let mut request = PaymentsAuthorizeRetryData {
            connector_transaction_id: "abcdefghijklmnopqrstuvwxzy".to_owned(),
            attempt_count: 2,
            feature_metadata: Some(mit_retry_metadata(&[
                "2026-12-16",
                "2027-01-15",
                "2027-02-20",
            ])),
        };
        for (attempt_count, date) in [(2, "2026-12-16"), (3, "2027-01-15"), (4, "2027-02-20")] {
            request.attempt_count = attempt_count;
            assert_eq!(
                connector.get_native_retry_attempt_metadata(&request),
                Some(serde_json::json!({ "pix_native_retry_date": date })),
            );
        }
    }

    #[test]
    fn original_webhook_failure_is_available_for_gsm_without_retry_metadata() {
        let request = PaymentsSyncData {
            feature_metadata: Some(mit_retry_metadata(&["2026-12-16"])),
            ..Default::default()
        };
        let response = serde_json::from_value(serde_json::json!({
            "cobsr": [{
                "idRec": "recurrence",
                "txid": "abcdefghijklmnopqrstuvwxzy",
                "status": "ATIVA",
                "tentativas": [{
                    "tipo": "AGND",
                    "status": "REJEITADA",
                    "rejeicao": {"codigo": "AM02", "descricao": "Limite excedido"}
                }]
            }]
        }))
        .unwrap();

        let error = reconcile_cobr_attempt(&request, &response, 200)
            .unwrap()
            .unwrap_err();
        assert_eq!(error.code, "AM02");
        assert!(error.connector_metadata.is_none());
    }

    #[test]
    fn failure_for_an_older_attempt_does_not_fail_the_active_retry() {
        let request = PaymentsSyncData {
            connector_meta: Some(serde_json::json!({
                "pix_native_retry_date": "2026-12-16"
            })),
            ..Default::default()
        };
        let mut body = serde_json::json!({
            "cobsr": [{
                "idRec": "recurrence",
                "txid": "abcdefghijklmnopqrstuvwxzy",
                "status": "ATIVA",
                "tentativas": [{
                    "dataLiquidacao": "2026-12-14",
                    "tipo": "NTAG",
                    "status": "EXPIRADA"
                }]
            }]
        });
        let response = serde_json::from_value(body.clone()).unwrap();
        assert!(matches!(
            reconcile_cobr_attempt(&request, &response, 200),
            Some(Ok(enums::AttemptStatus::Pending))
        ));

        body["cobsr"][0]["tentativas"][0] = serde_json::json!({
            "dataLiquidacao": "2026-12-16",
            "tipo": "NTAG",
            "status": "REJEITADA",
            "rejeicao": {"codigo": "AM02", "descricao": "Limite excedido"}
        });
        let response = serde_json::from_value(body).unwrap();
        let error = reconcile_cobr_attempt(&request, &response, 200)
            .unwrap()
            .unwrap_err();
        assert_eq!(error.code, "AM02");
        assert_eq!(error.message, "Limite excedido");
        assert!(error.connector_metadata.is_none());
    }

    #[test]
    fn terminal_charge_sync_without_attempt_history_uses_normal_status_mapping() {
        let request = PaymentsSyncData {
            connector_meta: Some(serde_json::json!({
                "pix_native_retry_date": "2026-12-16"
            })),
            ..Default::default()
        };
        let charge = serde_json::from_value(serde_json::json!({
            "idRec": "recurrence",
            "txid": "abcdefghijklmnopqrstuvwxzy",
            "status": "EXPIRADA",
            "calendario": {
                "dataDeVencimento": "2026-12-12",
                "criacao": "2026-12-11"
            },
            "valor": {"original": "10.00"},
            "ajusteDiaUtil": false,
            "recebedor": {},
            "politicaRetentativa": "PERMITE_3R_7D"
        }))
        .unwrap();
        let response = SantanderPaymentsSyncResponse::PixAutomaticoCobrSync(Box::new(charge));

        assert!(reconcile_cobr_attempt(&request, &response, 200).is_none());
    }
}

impl ConnectorIntegration<AuthorizeRetry, PaymentsAuthorizeRetryData, PaymentsResponseData>
    for Santander
{
    fn build_request(
        &self,
        req: &SantanderRetryRouterData,
        connectors: &Connectors,
    ) -> CustomResult<Option<Request>, errors::ConnectorError> {
        let txid = &req.request.connector_transaction_id;
        if !(santander_constants::PIX_MIN_LEN_PAYMENT_ID
            ..=santander_constants::PIX_MAX_LEN_PAYMENT_ID)
            .contains(&txid.len())
            || !txid.bytes().all(|byte| byte.is_ascii_alphanumeric())
        {
            return Err(errors::ConnectorError::InvalidDataFormat {
                field_name: "connector_transaction_id".into(),
            }
            .into());
        }

        let auth = SantanderAuthType::try_from(&req.connector_auth_type)?;
        let settlement_date = pix_retry_settlement_date(
            req.request.feature_metadata.as_ref(),
            req.request.attempt_count,
        )
        .ok_or(errors::ConnectorError::InvalidDataFormat {
            field_name: "feature_metadata.pix_automatico_additional_details.retry_dates".into(),
        })?;
        Ok(Some(
            RequestBuilder::new()
                .method(Method::Post)
                .url(&format!(
                    "{}api/v1/cobr/{txid}/retentativa/{settlement_date}",
                    self.base_url(connectors),
                ))
                .add_certificate(Some(auth.client_id))
                .add_certificate_key(Some(auth.client_secret))
                .attach_default_headers()
                .headers(self.build_headers(req, connectors)?)
                .build(),
        ))
    }

    fn handle_response(
        &self,
        data: &SantanderRetryRouterData,
        event_builder: Option<&mut ConnectorEvent>,
        res: Response,
    ) -> CustomResult<SantanderRetryRouterData, errors::ConnectorError> {
        let response: responses::SantanderPixAutomaticoCobrSyncResponse = res
            .response
            .parse_struct("Santander native retry response")
            .change_context(errors::ConnectorError::ResponseDeserializationFailed)?;
        event_builder.map(|event| event.set_response_body(&response));
        if response.txid != data.request.connector_transaction_id {
            return Err(errors::ConnectorError::ResponseHandlingFailed.into());
        }

        // Santander can adjust the settlement date to a business day. Remember the date it
        // returned so later webhooks can identify this attempt using the shared TXID.
        let mut result = data.clone();
        let requested_date = pix_retry_settlement_date(
            data.request.feature_metadata.as_ref(),
            data.request.attempt_count,
        )
        .ok_or(errors::ConnectorError::ResponseHandlingFailed)?
        .to_string();
        if let Some(actual_date) = response
            .tentativas
            .iter()
            .flatten()
            .filter(|attempt| attempt.tipo == "NTAG")
            .filter_map(|attempt| attempt.data_liquidacao.as_deref())
            .filter(|date| *date >= requested_date.as_str())
            .min()
        {
            if let Ok(PaymentsResponseData::TransactionResponse {
                connector_metadata: Some(serde_json::Value::Object(metadata)),
                ..
            }) = &mut result.response
            {
                metadata.insert("pix_native_retry_date".to_owned(), actual_date.into());
            }
        }
        result.status = enums::AttemptStatus::Pending;
        Ok(result)
    }

    fn get_error_response(
        &self,
        res: Response,
        event_builder: Option<&mut ConnectorEvent>,
    ) -> CustomResult<ErrorResponse, errors::ConnectorError> {
        let status = res.status_code;
        let mut error = self
            .build_error_response(res, event_builder)
            .unwrap_or_else(|error| {
                router_env::logger::warn!(?error, "Failed to parse Santander native retry error");
                ErrorResponse {
                    code: status.to_string(),
                    message: "Santander rejected or could not confirm the native retry".to_owned(),
                    status_code: status,
                    ..ErrorResponse::default()
                }
            });
        error.attempt_status = Some(if matches!(status, 408 | 409 | 500..=599) {
            enums::AttemptStatus::Pending
        } else {
            enums::AttemptStatus::Failure
        });
        Ok(error)
    }

    fn get_5xx_error_response(
        &self,
        res: Response,
        event_builder: Option<&mut ConnectorEvent>,
    ) -> CustomResult<ErrorResponse, errors::ConnectorError> {
        <Self as ConnectorIntegration<
            AuthorizeRetry,
            PaymentsAuthorizeRetryData,
            PaymentsResponseData,
        >>::get_error_response(self, res, event_builder)
    }
}

impl ConnectorIntegration<PSync, PaymentsSyncData, PaymentsResponseData> for Santander {
    fn get_headers(
        &self,
        req: &PaymentsSyncRouterData,
        connectors: &Connectors,
    ) -> CustomResult<Vec<(String, Maskable<String>)>, errors::ConnectorError> {
        self.build_headers(req, connectors)
    }

    fn get_content_type(&self) -> &'static str {
        self.common_get_content_type()
    }

    fn get_url(
        &self,
        req: &PaymentsSyncRouterData,
        connectors: &Connectors,
    ) -> CustomResult<String, errors::ConnectorError> {
        let santander_mca_metadata = SantanderMetadataObject::try_from(&req.connector_meta_data)?;

        let connector_transaction_id = match req.request.connector_transaction_id {
            ResponseId::ConnectorTransactionId(ref id) => Some(id.clone()),
            _ => None,
        };

        // MIT recurring charge sync - use cobr endpoint
        if (req.request.connector_meta.is_none()
            || req.request.connector_meta.as_ref().is_some_and(|metadata| {
                metadata.get("pix_native_retry_date").is_some()
                    // Older original charges stored their due date in connector metadata.
                    || metadata.get("pix_native_retry_due_date").is_some()
            }))
            && matches!(
                req.payment_method_type,
                Some(enums::PaymentMethodType::PixAutomaticoPush)
                    | Some(enums::PaymentMethodType::PixAutomaticoQr)
            )
        {
            let txid =
                connector_transaction_id.ok_or(errors::ConnectorError::MissingRequiredField {
                    field_name: "connector_transaction_id".into(),
                })?;
            return Ok(format!("{}api/v1/cobr/{}", self.base_url(connectors), txid,));
        }

        let is_journey_2_cit = req.request.amount.get_amount_as_i64() == 0
            && matches!(
                req.payment_method_type,
                Some(enums::PaymentMethodType::PixAutomaticoQr)
            );

        if is_journey_2_cit {
            let mandate_id = req
                .request
                .connector_mandate_id
                .clone()
                .ok_or(errors::ConnectorError::MissingConnectorMandateID)?;
            // Journey 2 CIT flow
            Ok(format!(
                "{}api/v1/rec/{}",
                self.base_url(connectors),
                mandate_id,
            ))
        } else {
            match req.payment_method {
                enums::PaymentMethod::BankTransfer => match req.request.payment_method_type {
                    Some(enums::PaymentMethodType::PixQr)
                    | Some(enums::PaymentMethodType::PixAutomaticoQr) => {
                        let santander_variant =
                            transformers::get_qr_code_type(req.request.connector_meta.clone());
                        match santander_variant {
                            // Pix One-off Immediate type or Journey 3 CIT Flow
                            Some(enums::ExpiryType::Immediate) => Ok(format!(
                                "{}api/v1/cob/{}",
                                self.base_url(connectors),
                                connector_transaction_id.ok_or(
                                    errors::ConnectorError::MissingRequiredField {
                                        field_name: "connector_transaction_id".into()
                                    }
                                )?
                            )),
                            // Pix One-off Scheduled type or Journey 4 CIT flow
                            Some(enums::ExpiryType::Scheduled) => Ok(format!(
                                "{}api/v1/cobv/{}",
                                self.base_url(connectors),
                                connector_transaction_id.ok_or(
                                    errors::ConnectorError::MissingRequiredField {
                                        field_name: "connector_transaction_id".into()
                                    }
                                )?
                            )),
                            // Journey 1/2 CIT flow (no QR code type found)
                            None => {
                                let mandate_id = req
                                    .request
                                    .connector_mandate_id
                                    .clone()
                                    .ok_or(errors::ConnectorError::MissingConnectorMandateID)?;
                                Ok(format!(
                                    "{}api/v1/rec/{}",
                                    self.base_url(connectors),
                                    mandate_id,
                                ))
                            }
                        }
                    }
                    // Journey 1 CIT flow
                    Some(enums::PaymentMethodType::PixAutomaticoPush) => {
                        let mandate_id = req
                            .request
                            .connector_mandate_id
                            .clone()
                            .ok_or(errors::ConnectorError::MissingConnectorMandateID)?;
                        Ok(format!(
                            "{}api/v1/rec/{}",
                            self.base_url(connectors),
                            mandate_id,
                        ))
                    }
                    _ => Err(errors::ConnectorError::NotSupported {
                        message: req.payment_method.to_string(),
                        connector: "Santander".into(),
                    }
                    .into()),
                },
                enums::PaymentMethod::Voucher => match req.request.payment_method_type {
                    Some(enums::PaymentMethodType::Boleto) => {
                        let boleto_mca_metadata = santander_mca_metadata
                            .boleto
                            .ok_or(errors::ConnectorError::NoConnectorMetaData)?;
                        let boleto_base_url = connectors
                            .santander
                            .secondary_base_url
                            .clone()
                            .ok_or(errors::ConnectorError::FailedToObtainIntegrationUrl)?;
                        let connector_transaction_id = connector_transaction_id.ok_or(
                            errors::ConnectorError::MissingRequiredField {
                                field_name: "connector_transaction_id".into(),
                            },
                        )?;
                        let workspace_id = boleto_mca_metadata
                            .workspace_id
                            .ok_or(errors::ConnectorError::MissingRequiredField {
                                field_name: "workspace_id".into(),
                            })?
                            .peek()
                            .to_string();
                        let version = santander_constants::SANTANDER_VERSION;
                        let voucher_data = req
                            .request
                            .connector_meta
                            .clone()
                            .map(|data| {
                                data.parse_value::<api_models::payments::VoucherNextStepData>(
                                    "VoucherNextStepData",
                                )
                                .change_context(errors::ConnectorError::ParsingFailed)
                            })
                            .transpose()?;

                        let (_, issue_date) = voucher_data
                            .as_ref()
                            .and_then(|data| data.expiry_date.zip(data.entry_date.clone()))
                            .ok_or(errors::ConnectorError::MissingRequiredField {
                                field_name: "issue_date/due_date".into(),
                            })?;
                        let payment_date_final = common_utils::date_time::now()
                            .date()
                            .format(&time::macros::format_description!("[year]-[month]-[day]"))
                            .change_context(errors::ConnectorError::DateFormattingFailed)?;

                        Ok(format!(
    "{boleto_base_url}collection_bill_management/{version}/workspaces/{workspace_id}/bank_slips?\
    paymentDateFinal={payment_date_final}&\
    paymentDateInitial={issue_date}&\
    status=LIQUIDADO&\
    bankNumber={connector_transaction_id}",
    boleto_base_url = boleto_base_url,
    version = version,
    workspace_id = workspace_id,
    payment_date_final = payment_date_final,
    issue_date = issue_date,
    connector_transaction_id = connector_transaction_id
))
                    }
                    _ => Err(errors::ConnectorError::NotSupported {
                        message: req.payment_method.to_string(),
                        connector: "Santander".into(),
                    }
                    .into()),
                },
                _ => Err(errors::ConnectorError::NotSupported {
                    message: req.payment_method.to_string(),
                    connector: "Santander".into(),
                }
                .into()),
            }
        }
    }

    fn build_request(
        &self,
        req: &PaymentsSyncRouterData,
        connectors: &Connectors,
    ) -> CustomResult<Option<Request>, errors::ConnectorError> {
        let auth_details = SantanderAuthType::try_from(&req.connector_auth_type)?;

        Ok(Some(
            RequestBuilder::new()
                .method(Method::Get)
                .url(&types::PaymentsSyncType::get_url(self, req, connectors)?)
                .add_certificate(Some(auth_details.client_id))
                .add_certificate_key(Some(auth_details.client_secret))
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
        let response: SantanderPaymentsSyncResponse = res
            .response
            .parse_struct("santander SantanderPaymentsSyncResponse")
            .change_context(errors::ConnectorError::ResponseDeserializationFailed)?;

        let reconciled_attempt = reconcile_cobr_attempt(&data.request, &response, res.status_code);

        event_builder.map(|i| i.set_response_body(&response));
        router_env::logger::info!(connector_response=?response);

        let original_amount = match response {
            SantanderPaymentsSyncResponse::PixQRCode(ref pix_data) => {
                pix_data.valor.original.clone()
            }
            // No amount is sent back in Boleto response
            SantanderPaymentsSyncResponse::Boleto(_)
            | SantanderPaymentsSyncResponse::BoletoWebhook(_)
            | SantanderPaymentsSyncResponse::PixAutomaticoCobrWebhook(_)
            | SantanderPaymentsSyncResponse::PixQrWebhook(_)
            | SantanderPaymentsSyncResponse::PixAutomaticoRecWebhook(_)
            | SantanderPaymentsSyncResponse::PixAutomaticoConsultAndActivateJourney(_) => {
                convert_amount(
                    self.amount_converter,
                    data.request.amount,
                    data.request.currency,
                )?
            }
            SantanderPaymentsSyncResponse::PixAutomaticoCobrSync(ref cobr_data) => {
                cobr_data.valor.original.clone()
            }
        };

        let response_integrity_object = connector_utils::get_sync_integrity_object(
            self.amount_converter,
            original_amount,
            enums::Currency::BRL.to_string(),
        )?;

        let new_router_data = RouterData::try_from(ResponseRouterData {
            response,
            data: data.clone(),
            http_code: res.status_code,
        });

        new_router_data
            .change_context(errors::ConnectorError::ResponseHandlingFailed)
            .map(|mut router_data| {
                router_data.request.integrity_object = Some(response_integrity_object);
                if let Some(outcome) = reconciled_attempt {
                    match outcome {
                        Ok(status) => router_data.status = status,
                        Err(error) => {
                            router_data.status = enums::AttemptStatus::Failure;
                            router_data.response = Err(error);
                        }
                    }
                }
                router_data
            })
    }

    fn get_error_response(
        &self,
        res: Response,
        event_builder: Option<&mut ConnectorEvent>,
    ) -> CustomResult<ErrorResponse, errors::ConnectorError> {
        self.build_error_response(res, event_builder)
    }

    fn get_5xx_error_response(
        &self,
        res: Response,
        event_builder: Option<&mut ConnectorEvent>,
    ) -> CustomResult<ErrorResponse, errors::ConnectorError> {
        self.build_error_response(res, event_builder)
    }
}

impl ConnectorIntegration<Capture, PaymentsCaptureData, PaymentsResponseData> for Santander {
    fn get_headers(
        &self,
        req: &PaymentsCaptureRouterData,
        connectors: &Connectors,
    ) -> CustomResult<Vec<(String, Maskable<String>)>, errors::ConnectorError> {
        self.build_headers(req, connectors)
    }

    fn get_content_type(&self) -> &'static str {
        self.common_get_content_type()
    }

    fn get_url(
        &self,
        _req: &PaymentsCaptureRouterData,
        _connectors: &Connectors,
    ) -> CustomResult<String, errors::ConnectorError> {
        Err(errors::ConnectorError::FlowNotSupported {
            flow: "Capture".to_string(),
            connector: "Santander".to_string(),
        }
        .into())
    }

    fn get_request_body(
        &self,
        _req: &PaymentsCaptureRouterData,
        _connectors: &Connectors,
    ) -> CustomResult<RequestContent, errors::ConnectorError> {
        Err(errors::ConnectorError::FlowNotSupported {
            flow: "Capture".to_string(),
            connector: "Santander".to_string(),
        }
        .into())
    }

    fn build_request(
        &self,
        req: &PaymentsCaptureRouterData,
        connectors: &Connectors,
    ) -> CustomResult<Option<Request>, errors::ConnectorError> {
        Ok(Some(
            RequestBuilder::new()
                .method(Method::Post)
                .url(&types::PaymentsCaptureType::get_url(self, req, connectors)?)
                .attach_default_headers()
                .headers(types::PaymentsCaptureType::get_headers(
                    self, req, connectors,
                )?)
                .set_body(types::PaymentsCaptureType::get_request_body(
                    self, req, connectors,
                )?)
                .build(),
        ))
    }

    fn handle_response(
        &self,
        data: &PaymentsCaptureRouterData,
        event_builder: Option<&mut ConnectorEvent>,
        res: Response,
    ) -> CustomResult<PaymentsCaptureRouterData, errors::ConnectorError> {
        let response: SantanderPaymentsResponse = res
            .response
            .parse_struct("Santander PaymentsCaptureResponse")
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

impl ConnectorIntegration<PreAuthorizeVoid, PaymentsPreAuthorizeCancelData, PaymentsResponseData>
    for Santander
{
    fn get_headers(
        &self,
        req: &PaymentsPreAuthorizeCancelRouterData,
        connectors: &Connectors,
    ) -> CustomResult<Vec<(String, Maskable<String>)>, errors::ConnectorError> {
        self.build_headers(req, connectors)
    }

    fn get_content_type(&self) -> &'static str {
        self.common_get_content_type()
    }

    fn get_url(
        &self,
        req: &PaymentsPreAuthorizeCancelRouterData,
        connectors: &Connectors,
    ) -> CustomResult<String, errors::ConnectorError> {
        let santander_mca_metadata = SantanderMetadataObject::try_from(&req.connector_meta_data)?;

        match req.payment_method {
            enums::PaymentMethod::BankTransfer => match req.payment_method_type {
                Some(enums::PaymentMethodType::PixQr) => {
                    let santander_variant = transformers::get_qr_code_type(
                        req.request.connector_meta.clone(),
                    )
                    .ok_or(errors::ConnectorError::MissingRequiredField {
                        field_name: "connector_meta".into(),
                    })?;

                    match santander_variant {
                        common_enums::ExpiryType::Immediate => Ok(format!(
                            "{}api/v1/cob/{}",
                            self.base_url(connectors),
                            req.request.connector_transaction_id
                        )),
                        common_enums::ExpiryType::Scheduled => Ok(format!(
                            "{}api/v1/cobv/{}",
                            self.base_url(connectors),
                            req.request.connector_transaction_id
                        )),
                    }
                }
                Some(enums::PaymentMethodType::PixAutomaticoPush)
                | Some(enums::PaymentMethodType::PixAutomaticoQr)
                    if req.recurring_mandate_payment_data.is_some() =>
                {
                    Ok(format!(
                        "{}api/v1/cobr/{}",
                        self.base_url(connectors),
                        req.request.connector_transaction_id
                    ))
                }
                // TODO: else handler, recurrence revoke api to be called
                _ => Err(errors::ConnectorError::NotSupported {
                    message: req.payment_method.to_string(),
                    connector: "Santander".into(),
                }
                .into()),
            },
            enums::PaymentMethod::Voucher => match req.payment_method_type {
                Some(enums::PaymentMethodType::Boleto) => {
                    let base_url = connectors
                        .santander
                        .secondary_base_url
                        .clone()
                        .ok_or(errors::ConnectorError::FailedToObtainIntegrationUrl)?;

                    let version = santander_constants::SANTANDER_VERSION;

                    let boleto_mca_metadata = santander_mca_metadata
                        .boleto
                        .ok_or(errors::ConnectorError::NoConnectorMetaData)?;

                    let workspace_id = boleto_mca_metadata
                        .workspace_id
                        .ok_or(errors::ConnectorError::MissingRequiredField {
                            field_name: "workspace_id".into(),
                        })?
                        .peek()
                        .to_string();

                    Ok(format!(
                        "{base_url}collection_bill_management/{version}/workspaces/{workspace_id}/bank_slips",
                    ))
                }
                _ => Err(errors::ConnectorError::NotSupported {
                    message: req.payment_method.to_string(),
                    connector: "Santander".into(),
                }
                .into()),
            },
            _ => Err(errors::ConnectorError::NotSupported {
                message: req.payment_method.to_string(),
                connector: "Santander".into(),
            }
            .into()),
        }
    }

    fn get_request_body(
        &self,
        req: &PaymentsPreAuthorizeCancelRouterData,
        _connectors: &Connectors,
    ) -> CustomResult<RequestContent, errors::ConnectorError> {
        let connector_req = SantanderPaymentsCancelRequest::try_from(req)?;
        Ok(RequestContent::Json(Box::new(connector_req)))
    }

    fn build_request(
        &self,
        req: &PaymentsPreAuthorizeCancelRouterData,
        connectors: &Connectors,
    ) -> CustomResult<Option<Request>, errors::ConnectorError> {
        let auth_details = SantanderAuthType::try_from(&req.connector_auth_type)?;
        Ok(Some(
            RequestBuilder::new()
                .method(Method::Patch)
                .url(&types::PaymentsPreAuthorizeVoidType::get_url(
                    self, req, connectors,
                )?)
                .add_certificate(Some(auth_details.client_id))
                .add_certificate_key(Some(auth_details.client_secret))
                .attach_default_headers()
                .headers(types::PaymentsPreAuthorizeVoidType::get_headers(
                    self, req, connectors,
                )?)
                .set_body(types::PaymentsPreAuthorizeVoidType::get_request_body(
                    self, req, connectors,
                )?)
                .build(),
        ))
    }

    fn handle_response(
        &self,
        data: &PaymentsPreAuthorizeCancelRouterData,
        event_builder: Option<&mut ConnectorEvent>,
        res: Response,
    ) -> CustomResult<PaymentsPreAuthorizeCancelRouterData, errors::ConnectorError> {
        let response: SantanderPreAuthorizeVoidResponse = res
            .response
            .parse_struct("Santander VoidResponse")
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

    fn get_5xx_error_response(
        &self,
        res: Response,
        event_builder: Option<&mut ConnectorEvent>,
    ) -> CustomResult<ErrorResponse, errors::ConnectorError> {
        self.build_error_response(res, event_builder)
    }
}

impl ConnectorIntegration<Void, PaymentsCancelData, PaymentsResponseData> for Santander {
    fn build_request(
        &self,
        _req: &PaymentsCancelRouterData,
        _connectors: &Connectors,
    ) -> CustomResult<Option<Request>, errors::ConnectorError> {
        Err(errors::ConnectorError::NotImplemented("Santander".to_string()).into())
    }
}

impl ConnectorIntegration<Execute, RefundsData, RefundsResponseData> for Santander {
    fn get_headers(
        &self,
        req: &RefundsRouterData<Execute>,
        connectors: &Connectors,
    ) -> CustomResult<Vec<(String, Maskable<String>)>, errors::ConnectorError> {
        self.build_headers(req, connectors)
    }

    fn get_content_type(&self) -> &'static str {
        self.common_get_content_type()
    }

    fn get_url(
        &self,
        req: &RefundsRouterData<Execute>,
        connectors: &Connectors,
    ) -> CustomResult<String, errors::ConnectorError> {
        match req.payment_method {
            enums::PaymentMethod::BankTransfer => match req.payment_method_type {
                Some(enums::PaymentMethodType::PixQr)
                | Some(enums::PaymentMethodType::PixAutomaticoQr)
                | Some(enums::PaymentMethodType::PixAutomaticoPush) => {
                    let end_to_end_id = req
                        .request
                        .connector_metadata
                        .as_ref()
                        .and_then(|metadata| metadata.get("end_to_end_id"))
                        .and_then(|val| val.as_str().map(|id| id.to_string()))
                        .ok_or_else(|| errors::ConnectorError::MissingRequiredField {
                            field_name: "end_to_end_id".into(),
                        })?;
                    let refund_id = req.request.refund_id.clone();
                    let base_url = self.base_url(connectors);
                    Ok(format!(
                        "{base_url}api/v1/pix/{end_to_end_id}/devolucao/{refund_id}"
                    ))
                }
                _ => Err(errors::ConnectorError::NotSupported {
                    message: req.payment_method.to_string(),
                    connector: "Santander".into(),
                }
                .into()),
            },
            _ => Err(errors::ConnectorError::NotSupported {
                message: req.payment_method.to_string(),
                connector: "Santander".into(),
            }
            .into()),
        }
    }

    fn get_request_body(
        &self,
        req: &RefundsRouterData<Execute>,
        _connectors: &Connectors,
    ) -> CustomResult<RequestContent, errors::ConnectorError> {
        let refund_amount = convert_amount(
            self.amount_converter,
            req.request.minor_refund_amount,
            req.request.currency,
        )?;

        let connector_router_data = SantanderRouterData::from((refund_amount, req));
        let connector_req = SantanderRefundRequest::try_from(&connector_router_data)?;
        Ok(RequestContent::Json(Box::new(connector_req)))
    }

    fn build_request(
        &self,
        req: &RefundsRouterData<Execute>,
        connectors: &Connectors,
    ) -> CustomResult<Option<Request>, errors::ConnectorError> {
        let auth_details = SantanderAuthType::try_from(&req.connector_auth_type)?;
        let method: Result<Method, error_stack::Report<errors::ConnectorError>> =
            match req.payment_method_type {
                Some(enums::PaymentMethodType::PixQr)
                | Some(enums::PaymentMethodType::PixAutomaticoQr)
                | Some(enums::PaymentMethodType::PixAutomaticoPush) => Ok(Method::Put),
                _ => Err(errors::ConnectorError::NotSupported {
                    message: req.payment_method.to_string(),
                    connector: "Santander".into(),
                }
                .into()),
            };
        let request = RequestBuilder::new()
            .method(method?)
            .url(&types::RefundExecuteType::get_url(self, req, connectors)?)
            .add_certificate(Some(auth_details.client_id))
            .add_certificate_key(Some(auth_details.client_secret))
            .attach_default_headers()
            .headers(types::RefundExecuteType::get_headers(
                self, req, connectors,
            )?)
            .set_body(types::RefundExecuteType::get_request_body(
                self, req, connectors,
            )?)
            .build();
        Ok(Some(request))
    }

    fn handle_response(
        &self,
        data: &RefundsRouterData<Execute>,
        event_builder: Option<&mut ConnectorEvent>,
        res: Response,
    ) -> CustomResult<RefundsRouterData<Execute>, errors::ConnectorError> {
        let response: SantanderRefundResponse = res
            .response
            .parse_struct("santander RefundResponse")
            .change_context(errors::ConnectorError::ResponseDeserializationFailed)?;

        let original_amount = response.valor.clone();

        event_builder.map(|i| i.set_response_body(&response));
        router_env::logger::info!(connector_response=?response);

        let response_integrity_object = connector_utils::get_refund_integrity_object(
            self.amount_converter,
            original_amount,
            enums::Currency::BRL.to_string(),
        )?;

        let new_router_data = RouterData::try_from(ResponseRouterData {
            response,
            data: data.clone(),
            http_code: res.status_code,
        });

        new_router_data
            .change_context(errors::ConnectorError::ResponseHandlingFailed)
            .map(|mut router_data| {
                router_data.request.integrity_object = Some(response_integrity_object);
                router_data
            })
    }

    fn get_error_response(
        &self,
        res: Response,
        event_builder: Option<&mut ConnectorEvent>,
    ) -> CustomResult<ErrorResponse, errors::ConnectorError> {
        self.build_error_response(res, event_builder)
    }

    fn get_5xx_error_response(
        &self,
        res: Response,
        event_builder: Option<&mut ConnectorEvent>,
    ) -> CustomResult<ErrorResponse, errors::ConnectorError> {
        self.build_error_response(res, event_builder)
    }
}

impl ConnectorIntegration<RSync, RefundsData, RefundsResponseData> for Santander {
    fn get_headers(
        &self,
        req: &RefundSyncRouterData,
        connectors: &Connectors,
    ) -> CustomResult<Vec<(String, Maskable<String>)>, errors::ConnectorError> {
        self.build_headers(req, connectors)
    }

    fn get_content_type(&self) -> &'static str {
        self.common_get_content_type()
    }

    fn get_url(
        &self,
        req: &RefundSyncRouterData,
        connectors: &Connectors,
    ) -> CustomResult<String, errors::ConnectorError> {
        let connector_metadata = req.request.connector_metadata.clone();
        let end_to_end_id = match &connector_metadata {
            Some(metadata) => match metadata.get("end_to_end_id") {
                Some(val) => val.as_str().map(|id| id.to_string()),
                None => None,
            },
            None => None,
        }
        .ok_or_else(|| errors::ConnectorError::MissingRequiredField {
            field_name: "end_to_end_id".into(),
        })?;
        let base_url = self.base_url(connectors);
        let refund_id = &req.request.refund_id;

        Ok(format!(
            "{base_url}api/v1/pix/{end_to_end_id}/devolucao/{refund_id}"
        ))
    }

    fn build_request(
        &self,
        req: &RefundSyncRouterData,
        connectors: &Connectors,
    ) -> CustomResult<Option<Request>, errors::ConnectorError> {
        let auth_details = SantanderAuthType::try_from(&req.connector_auth_type)?;
        Ok(Some(
            RequestBuilder::new()
                .method(Method::Get)
                .url(&types::RefundSyncType::get_url(self, req, connectors)?)
                .add_certificate(Some(auth_details.client_id))
                .add_certificate_key(Some(auth_details.client_secret))
                .attach_default_headers()
                .headers(types::RefundSyncType::get_headers(self, req, connectors)?)
                .set_body(types::RefundSyncType::get_request_body(
                    self, req, connectors,
                )?)
                .build(),
        ))
    }

    fn handle_response(
        &self,
        data: &RefundSyncRouterData,
        event_builder: Option<&mut ConnectorEvent>,
        res: Response,
    ) -> CustomResult<RefundSyncRouterData, errors::ConnectorError> {
        let response: SantanderRefundResponse = res
            .response
            .parse_struct("santander RefundSyncResponse")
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

    fn get_5xx_error_response(
        &self,
        res: Response,
        event_builder: Option<&mut ConnectorEvent>,
    ) -> CustomResult<ErrorResponse, errors::ConnectorError> {
        self.build_error_response(res, event_builder)
    }
}

#[async_trait::async_trait]
impl webhooks::IncomingWebhook for Santander {
    async fn verify_webhook_source(
        &self,
        _request: &webhooks::IncomingWebhookRequestDetails<'_>,
        _merchant_id: &common_utils::id_type::MerchantId,
        _connector_webhook_details: Option<common_utils::pii::SecretSerdeValue>,
        _connector_account_details: crypto::Encryptable<Secret<serde_json::Value>>,
        _connector_name: &str,
    ) -> CustomResult<bool, errors::ConnectorError> {
        // The router establishes source verification only after successful mTLS validation.
        Ok(!matches!(
            router_env::env::which(),
            router_env::env::Env::Production
        ))
    }

    fn get_webhook_object_reference_id(
        &self,
        request: &webhooks::IncomingWebhookRequestDetails<'_>,
    ) -> CustomResult<ObjectReferenceId, errors::ConnectorError> {
        // Santander sends an empty-body request (typically GET) to validate the
        // webhook URL during registration. There is no object reference in such probe requests
        if request.body.is_empty() {
            return Err(errors::ConnectorError::WebhookReferenceIdNotFound.into());
        }

        let body: SantanderWebhookBody = request
            .body
            .parse_struct("SantanderWebhookBody")
            .change_context(errors::ConnectorError::WebhookReferenceIdNotFound)?;

        match body {
            SantanderWebhookBody::PixQr(SantanderPixQrWebhookBody { pix }) => {
                let txid = pix
                    .first()
                    .map(|entry| entry.txid.peek().to_owned())
                    .ok_or(errors::ConnectorError::WebhookReferenceIdNotFound)?;
                Ok(ObjectReferenceId::PaymentId(
                    PaymentIdType::ConnectorTransactionId(txid),
                ))
            }
            SantanderWebhookBody::Recurrence(SantanderPixAutomaticoRecWebhookBody { recs }) => {
                let entry = recs
                    .first()
                    .ok_or(errors::ConnectorError::WebhookReferenceIdNotFound)?;

                // Santander sends a dummy webhook with "TESTE" in idRec during
                // webhook registration, skip DB lookups for these
                if transformers::is_dummy_webhook(&entry.id_rec) {
                    return Err(errors::ConnectorError::WebhookReferenceIdNotFound.into());
                }

                if matches!(&entry.status, responses::RecurrenceStatus::Criada) {
                    return Err(errors::ConnectorError::WebhookReferenceIdNotFound.into());
                }

                match transformers::get_pix_automatico_journey_type(entry) {
                    Some(
                        responses::SantanderJourneyType::Jornada1
                        | responses::SantanderJourneyType::Jornada2,
                    ) => Ok(ObjectReferenceId::PaymentId(
                        PaymentIdType::ConnectorTransactionId(entry.id_rec.clone()),
                    )),
                    Some(
                        responses::SantanderJourneyType::Jornada3
                        | responses::SantanderJourneyType::Jornada4,
                    ) => {
                        let connector_transaction_id = entry
                            .ativacao
                            .as_ref()
                            .and_then(|activation| activation.dados_jornada.as_ref())
                            .and_then(|journey| journey.txid.clone())
                            .ok_or(errors::ConnectorError::WebhookReferenceIdNotFound)?;

                        Ok(ObjectReferenceId::PaymentId(
                            PaymentIdType::ConnectorTransactionId(connector_transaction_id),
                        ))
                    }
                    _ => Err(errors::ConnectorError::WebhookReferenceIdNotFound.into()),
                }
            }
            SantanderWebhookBody::RecurringCharge(cobr_data) => {
                let entry = cobr_data
                    .cobsr
                    .first()
                    .ok_or(errors::ConnectorError::WebhookReferenceIdNotFound)?;

                if transformers::is_dummy_webhook(entry.id_rec.peek()) {
                    return Err(errors::ConnectorError::WebhookReferenceIdNotFound.into());
                }

                Ok(ObjectReferenceId::PaymentId(
                    PaymentIdType::ConnectorTransactionId(entry.txid.clone()),
                ))
            }
            SantanderWebhookBody::Boleto(boleto_data) => Ok(ObjectReferenceId::PaymentId(
                PaymentIdType::ConnectorTransactionId(boleto_data.bank_number),
            )),
            SantanderWebhookBody::BoletoEndpointVerification(_) => {
                Err(errors::ConnectorError::WebhookReferenceIdNotFound.into())
            }
        }
    }

    fn get_webhook_event_type(
        &self,
        request: &webhooks::IncomingWebhookRequestDetails<'_>,
        _context: Option<&webhooks::WebhookContext>,
    ) -> CustomResult<IncomingWebhookEvent, errors::ConnectorError> {
        // Santander sends an empty-body request (typically GET) to validate the
        // webhook URL during registration. Acknowledge these probe requests
        // without further processing.
        if request.body.is_empty() {
            return Ok(IncomingWebhookEvent::EndpointVerification);
        }

        let body: SantanderWebhookBody = request
            .body
            .parse_struct("SantanderWebhookBody")
            .change_context(errors::ConnectorError::WebhookEventTypeNotFound)?;

        match body {
            SantanderWebhookBody::PixQr(SantanderPixQrWebhookBody { pix }) => {
                // The presence of `endToEndId` inside the pix entries indicates the payment was received successfully.
                let is_payment_successful = pix
                    .first()
                    .is_some_and(|entry| !entry.end_to_end_id.peek().is_empty());

                if is_payment_successful {
                    Ok(IncomingWebhookEvent::PaymentIntentSuccess)
                } else {
                    Ok(IncomingWebhookEvent::PaymentIntentFailure)
                }
            }
            SantanderWebhookBody::Recurrence(SantanderPixAutomaticoRecWebhookBody { recs }) => {
                let entry = recs
                    .first()
                    .ok_or(errors::ConnectorError::WebhookEventTypeNotFound)?;

                if transformers::is_dummy_webhook(&entry.id_rec) {
                    return Ok(IncomingWebhookEvent::EventNotSupported);
                }

                match entry.status {
                    responses::RecurrenceStatus::Aprovada => {
                        match transformers::get_pix_automatico_journey_type(entry) {
                            Some(
                                responses::SantanderJourneyType::Jornada1
                                | responses::SantanderJourneyType::Jornada2,
                            ) => Ok(IncomingWebhookEvent::PaymentIntentSuccess),
                            Some(
                                responses::SantanderJourneyType::Jornada3
                                | responses::SantanderJourneyType::Jornada4,
                            ) => Ok(IncomingWebhookEvent::MandateActive),
                            _ => Ok(IncomingWebhookEvent::EventNotSupported),
                        }
                    }
                    responses::RecurrenceStatus::Criada => {
                        Ok(IncomingWebhookEvent::MandateActionRequired)
                    }
                    responses::RecurrenceStatus::Rejeitada
                    | responses::RecurrenceStatus::Expirada
                    | responses::RecurrenceStatus::Cancelada => {
                        Ok(IncomingWebhookEvent::MandateRevoked)
                    }
                    responses::RecurrenceStatus::Unknown => {
                        Err(errors::ConnectorError::WebhookBodyDecodingFailed.into())
                    }
                    _ => Ok(IncomingWebhookEvent::EventNotSupported),
                }
            }
            SantanderWebhookBody::RecurringCharge(cobr_data) => {
                let entry = cobr_data
                    .cobsr
                    .first()
                    .ok_or(errors::ConnectorError::WebhookEventTypeNotFound)?;

                if transformers::is_dummy_webhook(entry.id_rec.peek()) {
                    return Ok(IncomingWebhookEvent::EventNotSupported);
                }

                match entry.status {
                    responses::SantanderPixAutomaticoCobrWebhookStatus::Concluida => {
                        if entry
                            .pix
                            .as_ref()
                            .and_then(|pix_list| pix_list.first())
                            .is_some_and(|pix| !pix.end_to_end_id.peek().is_empty())
                        {
                            Ok(IncomingWebhookEvent::PaymentIntentSuccess)
                        } else {
                            Ok(IncomingWebhookEvent::PaymentIntentFailure)
                        }
                    }
                    responses::SantanderPixAutomaticoCobrWebhookStatus::Criada
                    | responses::SantanderPixAutomaticoCobrWebhookStatus::Ativa => {
                        let mut attempts = entry.tentativas.iter().flatten();
                        Ok(
                            if attempts.next_back().is_some_and(|attempt| {
                                matches!(attempt.status.as_str(), "REJEITADA" | "EXPIRADA")
                            }) {
                                IncomingWebhookEvent::PaymentIntentFailure
                            } else {
                                IncomingWebhookEvent::PaymentIntentProcessing
                            },
                        )
                    }
                    responses::SantanderPixAutomaticoCobrWebhookStatus::Rejeitada
                    | responses::SantanderPixAutomaticoCobrWebhookStatus::Expirada
                    | responses::SantanderPixAutomaticoCobrWebhookStatus::Cancelada => {
                        Ok(IncomingWebhookEvent::PaymentIntentFailure)
                    }
                    responses::SantanderPixAutomaticoCobrWebhookStatus::Unknown => {
                        Err(errors::ConnectorError::WebhookBodyDecodingFailed.into())
                    }
                }
            }
            // Santander's Billing API sends this notification only after a boleto
            // has been paid; it does not include a separate payment status.
            SantanderWebhookBody::Boleto(_) => Ok(IncomingWebhookEvent::PaymentIntentSuccess),
            SantanderWebhookBody::BoletoEndpointVerification(_) => {
                Ok(IncomingWebhookEvent::EndpointVerification)
            }
        }
    }

    fn get_webhook_mandate_details_update(
        &self,
        request: &webhooks::IncomingWebhookRequestDetails<'_>,
    ) -> CustomResult<Option<webhooks::IncomingWebhookMandateDetailsUpdate>, errors::ConnectorError>
    {
        if request.body.is_empty() {
            return Ok(None);
        }

        let body: SantanderWebhookBody = request
            .body
            .parse_struct("SantanderWebhookBody")
            .change_context(errors::ConnectorError::WebhookResourceObjectNotFound)?;

        match body {
            SantanderWebhookBody::PixQr(SantanderPixQrWebhookBody { pix }) => {
                let pix = pix
                    .first()
                    .filter(|pix| !pix.end_to_end_id.peek().is_empty());

                pix.map(|pix| {
                    let amount = serde_json::Value::String(pix.valor.clone())
                        .parse_value::<StringMajorUnit>("StringMajorUnit")
                        .change_context(errors::ConnectorError::ParsingFailed)
                        .and_then(|amount| {
                            self.amount_converter
                                .convert_back(amount, enums::Currency::BRL)
                                .change_context(errors::ConnectorError::ParsingFailed)
                        })?;

                    Ok(webhooks::IncomingWebhookMandateDetailsUpdate {
                        connector_mandate_status: None,
                        original_payment_authorized_amount: Some(amount),
                        original_payment_authorized_currency: Some(enums::Currency::BRL),
                    })
                })
                .transpose()
            }
            SantanderWebhookBody::Recurrence(SantanderPixAutomaticoRecWebhookBody { recs }) => {
                let entry = recs
                    .first()
                    .ok_or(errors::ConnectorError::WebhookResourceObjectNotFound)?;

                if transformers::is_dummy_webhook(&entry.id_rec) {
                    return Ok(None);
                }

                match entry.status {
                    responses::RecurrenceStatus::Aprovada => {
                        match transformers::get_pix_automatico_journey_type(entry) {
                            Some(
                                responses::SantanderJourneyType::Jornada1
                                | responses::SantanderJourneyType::Jornada2,
                            ) => Ok(Some(webhooks::IncomingWebhookMandateDetailsUpdate {
                                connector_mandate_status: Some(
                                    enums::ConnectorMandateStatus::Active,
                                ),
                                original_payment_authorized_amount: Some(MinorUnit::zero()),
                                original_payment_authorized_currency: Some(enums::Currency::BRL),
                            })),
                            Some(
                                responses::SantanderJourneyType::Jornada3
                                | responses::SantanderJourneyType::Jornada4,
                            ) => Ok(Some(webhooks::IncomingWebhookMandateDetailsUpdate {
                                connector_mandate_status: Some(
                                    enums::ConnectorMandateStatus::Active,
                                ),
                                original_payment_authorized_amount: None,
                                original_payment_authorized_currency: None,
                            })),
                            _ => Ok(None),
                        }
                    }
                    responses::RecurrenceStatus::Rejeitada
                    | responses::RecurrenceStatus::Expirada
                    | responses::RecurrenceStatus::Cancelada => {
                        Ok(Some(webhooks::IncomingWebhookMandateDetailsUpdate {
                            connector_mandate_status: Some(enums::ConnectorMandateStatus::Inactive),
                            original_payment_authorized_amount: None,
                            original_payment_authorized_currency: None,
                        }))
                    }
                    _ => Ok(None),
                }
            }
            SantanderWebhookBody::RecurringCharge(_)
            | SantanderWebhookBody::Boleto(_)
            | SantanderWebhookBody::BoletoEndpointVerification(_) => Ok(None),
        }
    }

    fn get_webhook_resource_object(
        &self,
        request: &webhooks::IncomingWebhookRequestDetails<'_>,
    ) -> CustomResult<Box<dyn hyperswitch_masking::ErasedMaskSerialize>, errors::ConnectorError>
    {
        let body: SantanderWebhookBody = request
            .body
            .parse_struct("SantanderWebhookBody")
            .change_context(errors::ConnectorError::WebhookResourceObjectNotFound)?;
        Ok(Box::new(body))
    }
}

static SANTANDER_SUPPORTED_PAYMENT_METHODS: LazyLock<SupportedPaymentMethods> =
    LazyLock::new(|| {
        let supported_capture_methods = vec![enums::CaptureMethod::Automatic];

        let mut santander_supported_payment_methods = SupportedPaymentMethods::new();

        santander_supported_payment_methods.add(
            enums::PaymentMethod::BankTransfer,
            enums::PaymentMethodType::PixQr,
            PaymentMethodDetails {
                mandates: enums::FeatureStatus::NotSupported,
                refunds: enums::FeatureStatus::Supported,
                supported_capture_methods: supported_capture_methods.clone(),
                specific_features: None,
            },
        );

        santander_supported_payment_methods.add(
            enums::PaymentMethod::BankTransfer,
            enums::PaymentMethodType::PixAutomaticoQr,
            PaymentMethodDetails {
                mandates: enums::FeatureStatus::Supported,
                refunds: enums::FeatureStatus::Supported,
                supported_capture_methods: supported_capture_methods.clone(),
                specific_features: None,
            },
        );

        santander_supported_payment_methods.add(
            enums::PaymentMethod::BankTransfer,
            enums::PaymentMethodType::PixAutomaticoPush,
            PaymentMethodDetails {
                mandates: enums::FeatureStatus::Supported,
                refunds: enums::FeatureStatus::Supported,
                supported_capture_methods: supported_capture_methods.clone(),
                specific_features: None,
            },
        );

        santander_supported_payment_methods.add(
            enums::PaymentMethod::Voucher,
            enums::PaymentMethodType::Boleto,
            PaymentMethodDetails {
                mandates: enums::FeatureStatus::NotSupported,
                refunds: enums::FeatureStatus::NotSupported,
                supported_capture_methods,
                specific_features: None,
            },
        );

        santander_supported_payment_methods
    });

static SANTANDER_CONNECTOR_INFO: ConnectorInfo = ConnectorInfo {
    display_name: "Santander",
    description:
        "Santander is a leading private bank in Brazil, offering a wide range of financial services across retail and corporate segments. It is part of the global Santander Group, one of Europe’s largest financial institutions.",
    connector_type: enums::HyperswitchConnectorCategory::BankAcquirer,
    integration_status: enums::ConnectorIntegrationStatus::Alpha,
};

static SANTANDER_SUPPORTED_WEBHOOK_FLOWS: [enums::EventClass; 0] = [];

impl ConnectorSpecifications for Santander {
    fn should_do_gsm_retry(&self, current_flow: &CurrentFlowInfo, attempt_count: i16) -> bool {
        let CurrentFlowInfo::Psync { request_data } = current_flow else {
            return false;
        };
        request_data.off_session == Some(true)
            && matches!(
                request_data.payment_method_type,
                Some(
                    enums::PaymentMethodType::PixAutomaticoPush
                        | enums::PaymentMethodType::PixAutomaticoQr
                )
            )
            && pix_retry_settlement_date(request_data.feature_metadata.as_ref(), attempt_count)
                .is_some()
    }

    fn get_native_retry_attempt_metadata(
        &self,
        request: &PaymentsAuthorizeRetryData,
    ) -> Option<serde_json::Value> {
        let date =
            pix_retry_settlement_date(request.feature_metadata.as_ref(), request.attempt_count)?;
        Some(serde_json::json!({ "pix_native_retry_date": date.to_string() }))
    }

    fn is_webhook_mtls_required(&self) -> bool {
        matches!(router_env::env::which(), router_env::env::Env::Production)
    }

    fn is_payment_recurrence_operation_needed(
        &self,
        setup_future_usage: Option<common_enums::FutureUsage>,
        current_flow: Option<CurrentFlowInfo>,
    ) -> Option<bool> {
        Some(
            setup_future_usage == Some(common_enums::FutureUsage::OffSession)
                && matches!(current_flow, Some(CurrentFlowInfo::Authorize { .. }) | None),
        )
    }

    fn should_allow_mit(
        &self,
        mandate_status: enums::ConnectorMandateStatus,
        _current_flow: CurrentFlowInfo,
    ) -> Option<bool> {
        Some(matches!(
            mandate_status,
            enums::ConnectorMandateStatus::Active
        ))
    }

    fn get_connector_about(&self) -> Option<&'static ConnectorInfo> {
        Some(&SANTANDER_CONNECTOR_INFO)
    }

    fn is_pre_authorize_cancel_supported(&self, current_flow: CurrentFlowInfo) -> bool {
        match current_flow {
            CurrentFlowInfo::PreAuthorizeVoid {
                payment_method_type,
                attempt_status,
                is_mit_payment,
            } => {
                let supports_non_recurring_cancel = matches!(
                    payment_method_type,
                    Some(enums::PaymentMethodType::PixQr) | Some(enums::PaymentMethodType::Boleto)
                );
                let supports_recurring_mit_cancel = is_mit_payment
                    && matches!(
                        payment_method_type,
                        Some(enums::PaymentMethodType::PixAutomaticoQr)
                            | Some(enums::PaymentMethodType::PixAutomaticoPush)
                    );

                match attempt_status {
                    enums::AttemptStatus::AuthenticationPending => supports_non_recurring_cancel,
                    // A created recurring charge is tracked as Processing until Santander executes it.
                    enums::AttemptStatus::Pending => supports_recurring_mit_cancel,
                    _ => false,
                }
            }
            _ => false,
        }
    }

    fn is_connector_mandate_revoke_supported(&self, current_flow: CurrentFlowInfo) -> bool {
        matches!(
            current_flow,
            CurrentFlowInfo::ConnectorMandateRevoke {
                payment_method_id: Some(_),
                payment_method_type: Some(enums::PaymentMethodType::PixAutomaticoPush)
                    | Some(enums::PaymentMethodType::PixAutomaticoQr),
            }
        )
    }

    fn should_call_connector_for_update_post_confirm(
        &self,
        payment_method_type: Option<enums::PaymentMethodType>,
        intent_status: enums::IntentStatus,
    ) -> bool {
        matches!(intent_status, enums::IntentStatus::RequiresCustomerAction)
            && matches!(
                payment_method_type,
                Some(enums::PaymentMethodType::PixQr) | Some(enums::PaymentMethodType::Boleto)
            )
    }

    fn get_supported_payment_methods(&self) -> Option<&'static SupportedPaymentMethods> {
        Some(&*SANTANDER_SUPPORTED_PAYMENT_METHODS)
    }

    fn get_supported_webhook_flows(&self) -> Option<&'static [enums::EventClass]> {
        Some(&SANTANDER_SUPPORTED_WEBHOOK_FLOWS)
    }

    fn get_webhook_registration_plan(
        &self,
        scope: &Scope,
        connectors: &Connectors,
    ) -> CustomResult<Vec<(ScopeIdentifier, String)>, errors::ConnectorError> {
        match scope {
            Scope::PaymentMethodTypes(requested_pmts) => {
                let plan: Vec<(ScopeIdentifier, String)> = requested_pmts
                    .iter()
                    .flat_map(|pmt| match *pmt {
                        enums::PaymentMethodType::PixQr => vec![(
                            ScopeIdentifier::PaymentMethodType(*pmt),
                            format!(
                                "{}api/v1/webhook/{{chaveKey}}",
                                connectors.santander.base_url
                            ),
                        )],
                        enums::PaymentMethodType::Boleto => vec![(
                            ScopeIdentifier::PaymentMethodType(*pmt),
                            format!(
                                "{}collection_bill_management/v2/workspaces",
                                connectors
                                    .santander
                                    .secondary_base_url
                                    .clone()
                                    .unwrap_or_default()
                            ),
                        )],
                        enums::PaymentMethodType::PixAutomaticoPush => vec![
                            (
                                ScopeIdentifier::PaymentMethodType(*pmt),
                                format!("{}api/v1/webhookrec", connectors.santander.base_url),
                            ),
                            (
                                ScopeIdentifier::PaymentMethodType(*pmt),
                                format!("{}api/v1/webhookcobr", connectors.santander.base_url),
                            ),
                        ],
                        enums::PaymentMethodType::PixAutomaticoQr => vec![
                            (
                                ScopeIdentifier::PaymentMethodType(*pmt),
                                format!(
                                    "{}api/v1/webhook/{{chaveKey}}",
                                    connectors.santander.base_url
                                ),
                            ),
                            (
                                ScopeIdentifier::PaymentMethodType(*pmt),
                                format!("{}api/v1/webhookrec", connectors.santander.base_url),
                            ),
                            (
                                ScopeIdentifier::PaymentMethodType(*pmt),
                                format!("{}api/v1/webhookcobr", connectors.santander.base_url),
                            ),
                        ],
                        _ => vec![],
                    })
                    .collect();

                Ok(plan)
            }
            _ => Err(errors::ConnectorError::NotSupported {
                message: "Scope type not supported".to_string(),
                connector: "Santander".into(),
            })?,
        }
    }

    #[cfg(feature = "v1")]
    fn generate_connector_request_reference_id(
        &self,
        payment_intent: &hyperswitch_domain_models::payments::PaymentIntent,
        payment_attempt: &hyperswitch_domain_models::payments::payment_attempt::PaymentAttempt,
        is_config_enabled_to_send_payment_id_as_connector_request_id: bool,
    ) -> String {
        match payment_attempt.payment_method_type {
            Some(enums::PaymentMethodType::PixQr)
            | Some(enums::PaymentMethodType::PixAutomaticoQr)
            | Some(enums::PaymentMethodType::PixAutomaticoPush) => {
                if is_config_enabled_to_send_payment_id_as_connector_request_id
                    && payment_intent.is_payment_id_from_merchant.unwrap_or(false)
                {
                    payment_attempt.payment_id.get_string_repr().to_owned()
                } else {
                    connector_utils::generate_alphanumeric_code(
                        santander_constants::PIX_MIN_LEN_PAYMENT_ID,
                        santander_constants::PIX_MAX_LEN_PAYMENT_ID,
                    )
                }
            }
            Some(enums::PaymentMethodType::Boleto) => {
                if is_config_enabled_to_send_payment_id_as_connector_request_id
                    && payment_intent.is_payment_id_from_merchant.unwrap_or(false)
                {
                    payment_attempt.payment_id.get_string_repr().to_owned()
                } else {
                    connector_utils::generate_random_string_containing_digits(
                        santander_constants::BOLETO_MIN_LEN_PAYMENT_ID,
                        santander_constants::BOLETO_MAX_LEN_PAYMENT_ID,
                    )
                }
            }
            _ => payment_attempt.payment_id.get_string_repr().to_owned(),
        }
    }

    fn is_authorize_session_token_call_required(
        &self,
        current_flow: Option<CurrentFlowInfo>,
    ) -> bool {
        match current_flow {
            // Journey 2/3/4 CIT
            Some(CurrentFlowInfo::SetupMandate { request_data, .. }) => {
                matches!(
                    request_data.payment_method_type,
                    Some(enums::PaymentMethodType::PixAutomaticoQr)
                )
            }
            Some(CurrentFlowInfo::CompleteAuthorize { .. })
            | Some(CurrentFlowInfo::Authorize { .. })
            | Some(CurrentFlowInfo::Psync { .. })
            | Some(CurrentFlowInfo::UpdatePostConfirm { .. })
            | Some(CurrentFlowInfo::ConnectorMandateRevoke { .. })
            | None => false,
            Some(CurrentFlowInfo::PreAuthorizeVoid { .. })
            | Some(CurrentFlowInfo::ConnectorWebhookRegister { .. })
            | Some(CurrentFlowInfo::Execute) => false,
        }
    }
    fn is_push_notification_flow_required(&self, current_flow: CurrentFlowInfo) -> bool {
        match current_flow {
            CurrentFlowInfo::SetupMandate { request_data, .. } => {
                matches!(
                    request_data.payment_method_type,
                    Some(enums::PaymentMethodType::PixAutomaticoPush)
                ) && request_data.mandate_id.is_none()
            }
            CurrentFlowInfo::Authorize { .. }
            | CurrentFlowInfo::CompleteAuthorize { .. }
            | CurrentFlowInfo::Psync { .. }
            | CurrentFlowInfo::UpdatePostConfirm { .. }
            | CurrentFlowInfo::PreAuthorizeVoid { .. }
            | CurrentFlowInfo::ConnectorWebhookRegister { .. }
            | CurrentFlowInfo::Execute
            | CurrentFlowInfo::ConnectorMandateRevoke { .. } => false,
        }
    }
    fn is_generate_qr_flow_required(&self, current_flow: CurrentFlowInfo) -> bool {
        match current_flow {
            CurrentFlowInfo::SetupMandate { request_data, .. } => {
                matches!(
                    request_data.payment_method_type,
                    Some(enums::PaymentMethodType::PixAutomaticoQr)
                ) && request_data.mandate_id.is_none()
            }
            CurrentFlowInfo::Authorize { .. }
            | CurrentFlowInfo::CompleteAuthorize { .. }
            | CurrentFlowInfo::Psync { .. }
            | CurrentFlowInfo::UpdatePostConfirm { .. }
            | CurrentFlowInfo::PreAuthorizeVoid { .. }
            | CurrentFlowInfo::ConnectorWebhookRegister { .. }
            | CurrentFlowInfo::Execute
            | CurrentFlowInfo::ConnectorMandateRevoke { .. } => false,
        }
    }
}

impl ConnectorIntegration<GenerateQr, GenerateQrRequestData, PaymentsResponseData> for Santander {
    fn get_headers(
        &self,
        req: &PaymentsGenerateQrRouterData,
        connectors: &Connectors,
    ) -> CustomResult<Vec<(String, Maskable<String>)>, errors::ConnectorError> {
        self.build_headers(req, connectors)
    }

    fn get_content_type(&self) -> &'static str {
        self.common_get_content_type()
    }

    fn get_url(
        &self,
        req: &PaymentsGenerateQrRouterData,
        connectors: &Connectors,
    ) -> CustomResult<String, errors::ConnectorError> {
        let mandate_id = req
            .request
            .get_connector_mandate_id()
            .ok_or(errors::ConnectorError::MissingConnectorMandateID)?;

        // Control enters when it is PixAutomaticoQr and Journey 2 CIT
        if req.request.amount.unwrap_or(0) > 0 {
            Ok(format!(
                "{}api/v1/rec/{}?txid={}",
                self.base_url(connectors),
                mandate_id,
                req.connector_request_reference_id
            ))
        }
        // Control enters when it is PixAutomaticoQr and Journey 3/4 CIT
        else {
            Ok(format!(
                "{}api/v1/rec/{}",
                self.base_url(connectors),
                mandate_id
            ))
        }
    }

    fn build_request(
        &self,
        req: &PaymentsGenerateQrRouterData,
        connectors: &Connectors,
    ) -> CustomResult<Option<Request>, errors::ConnectorError> {
        let auth_details = SantanderAuthType::try_from(&req.connector_auth_type)?;

        Ok(Some(
            RequestBuilder::new()
                .method(Method::Get)
                .url(&types::PaymentsGenerateQrType::get_url(
                    self, req, connectors,
                )?)
                .add_certificate(Some(auth_details.client_id))
                .add_certificate_key(Some(auth_details.client_secret))
                .attach_default_headers()
                .headers(types::PaymentsGenerateQrType::get_headers(
                    self, req, connectors,
                )?)
                .build(),
        ))
    }

    fn handle_response(
        &self,
        data: &PaymentsGenerateQrRouterData,
        event_builder: Option<&mut ConnectorEvent>,
        res: Response,
    ) -> CustomResult<PaymentsGenerateQrRouterData, errors::ConnectorError> {
        let response: SantanderPixAutomaticRecResponse = res
            .response
            .parse_struct("SantanderPixAutomaticRecResponse")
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

    fn get_5xx_error_response(
        &self,
        res: Response,
        event_builder: Option<&mut ConnectorEvent>,
    ) -> CustomResult<ErrorResponse, errors::ConnectorError> {
        self.build_error_response(res, event_builder)
    }
}

impl
    ConnectorIntegration<
        ConnectorWebhookRegister,
        ConnectorWebhookRegisterRequest,
        ConnectorWebhookRegisterResponse,
    > for Santander
{
    fn get_headers(
        &self,
        req: &ConnectorWebhookRegisterRouterData,
        connectors: &Connectors,
    ) -> CustomResult<Vec<(String, Maskable<String>)>, errors::ConnectorError> {
        self.build_headers(req, connectors)
    }

    fn get_content_type(&self) -> &'static str {
        self.common_get_content_type()
    }

    fn get_url(
        &self,
        req: &ConnectorWebhookRegisterRouterData,
        _connectors: &Connectors,
    ) -> CustomResult<String, errors::ConnectorError> {
        let base_url = req.request.base_url.clone();
        let base_url_string = base_url.to_string();

        // The placeholder may be literal in the raw config string or percent-encoded after
        // parsing into `url::Url`.
        if base_url_string.contains("{chaveKey}") || base_url_string.contains("%7BchaveKey%7D") {
            let santander_mca_metadata =
                SantanderMetadataObject::try_from(&req.connector_meta_data)?;
            let pix_key = match req.payment_method_type {
                Some(enums::PaymentMethodType::PixQr) => santander_mca_metadata
                    .pix_qr
                    .ok_or(errors::ConnectorError::NoConnectorMetaData)?
                    .pix_key_value
                    .peek()
                    .to_owned(),
                Some(enums::PaymentMethodType::PixAutomaticoQr) => santander_mca_metadata
                    .pix_automatico_qr
                    .ok_or(errors::ConnectorError::NoConnectorMetaData)?
                    .pix_key_value
                    .peek()
                    .to_owned(),
                _ => {
                    return Err(errors::ConnectorError::NotSupported {
                        message: req.payment_method.to_string(),
                        connector: "Santander".into(),
                    }
                    .into());
                }
            };
            Ok(base_url_string
                .replace("{chaveKey}", &pix_key)
                .replace("%7BchaveKey%7D", &pix_key))
        } else {
            Ok(base_url_string)
        }
    }

    fn get_request_body(
        &self,
        req: &ConnectorWebhookRegisterRouterData,
        _connectors: &Connectors,
    ) -> CustomResult<RequestContent, errors::ConnectorError> {
        let base_url = &req.request.base_url;

        if base_url.as_str().contains("workspaces") {
            let connector_req = SantanderBoletoWebhookRegisterRequest::try_from(req)?;
            Ok(RequestContent::Json(Box::new(connector_req)))
        } else {
            let connector_req = SantanderWebhookRegisterRequest::try_from(req)?;
            Ok(RequestContent::Json(Box::new(connector_req)))
        }
    }

    fn build_request(
        &self,
        req: &ConnectorWebhookRegisterRouterData,
        connectors: &Connectors,
    ) -> CustomResult<Option<Request>, errors::ConnectorError> {
        let auth_details = SantanderAuthType::try_from(&req.connector_auth_type)?;

        let method = if req.request.base_url.as_str().contains("workspaces") {
            Method::Post
        } else {
            Method::Put
        };

        Ok(Some(
            RequestBuilder::new()
                .method(method)
                .url(&ConnectorWebhookRegisterType::get_url(
                    self, req, connectors,
                )?)
                .add_certificate(Some(auth_details.client_id))
                .add_certificate_key(Some(auth_details.client_secret))
                .attach_default_headers()
                .headers(ConnectorWebhookRegisterType::get_headers(
                    self, req, connectors,
                )?)
                .set_body(ConnectorWebhookRegisterType::get_request_body(
                    self, req, connectors,
                )?)
                .build(),
        ))
    }

    fn handle_response(
        &self,
        data: &ConnectorWebhookRegisterRouterData,
        event_builder: Option<&mut ConnectorEvent>,
        res: Response,
    ) -> CustomResult<ConnectorWebhookRegisterRouterData, errors::ConnectorError> {
        let base_url = &data.request.base_url;

        if base_url.as_str().contains("workspaces") {
            let response: SantanderBoletoWebhookRegisterResponse = res
                .response
                .parse_struct("SantanderBoletoWebhookRegisterResponse")
                .change_context(errors::ConnectorError::ResponseDeserializationFailed)?;

            event_builder.map(|i| i.set_response_body(&response));
            router_env::logger::info!(connector_response=?response);

            RouterData::try_from(ResponseRouterData {
                response,
                data: data.clone(),
                http_code: res.status_code,
            })
        } else if base_url.as_str().contains("webhookrec")
            || base_url.as_str().contains("webhookcobr")
        {
            let response: SantanderEmptyResponse = res
                .response
                .parse_struct("SantanderEmptyResponse")
                .change_context(errors::ConnectorError::ResponseDeserializationFailed)?;

            event_builder.map(|i| i.set_response_body(&response));
            router_env::logger::info!(connector_response=?response);

            RouterData::try_from(ResponseRouterData {
                response,
                data: data.clone(),
                http_code: res.status_code,
            })
        } else {
            let response: SantanderPixWebhookRegisterResponse = res
                .response
                .parse_struct("SantanderPixWebhookRegisterResponse")
                .change_context(errors::ConnectorError::ResponseDeserializationFailed)?;

            event_builder.map(|i| i.set_response_body(&response));
            router_env::logger::info!(connector_response=?response);

            RouterData::try_from(ResponseRouterData {
                response,
                data: data.clone(),
                http_code: res.status_code,
            })
        }
    }

    fn get_error_response(
        &self,
        res: Response,
        event_builder: Option<&mut ConnectorEvent>,
    ) -> CustomResult<ErrorResponse, errors::ConnectorError> {
        self.build_error_response(res, event_builder)
    }

    fn get_5xx_error_response(
        &self,
        res: Response,
        event_builder: Option<&mut ConnectorEvent>,
    ) -> CustomResult<ErrorResponse, errors::ConnectorError> {
        self.build_error_response(res, event_builder)
    }
}
