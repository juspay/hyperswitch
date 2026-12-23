use api_models::agentic_payments::{AgenticCredentialRequest, AgenticCredentialResponse};
use base64::Engine;
use common_utils::{
    consts::BASE64_ENGINE,
    id_type, pii,
    request::{Headers, Method, RequestContent},
};
use error_stack::report;
use hyperswitch_interfaces::micro_service::{
    MicroserviceClient, MicroserviceClientError, MicroserviceClientErrorKind,
};
use hyperswitch_masking::{Mask, PeekInterface};
use router_env::{logger, IdReuse, RequestIdentifier};

use super::{
    transformers::{major_amount, order_items},
    types::{
        CardAddFlow, CardAddRequest, CardAddResponse, CredentialRequest, CredentialResponse,
        ErrorResponse, InstructionCancelRequest, InstructionCancelResponse,
        InstructionSetupRequest, InstructionSetupResponse, InstructionStatusRequest,
        InstructionStatusResponse, SessionStatusRequest, SessionStatusResponse,
    },
};
use crate::{
    core::errors::{self, CustomResult, RouterResult},
    routes::SessionState,
    types::domain,
};

const CARD_ADD_PATH: &str = "card/add";
const SESSION_STATUS_PATH: &str = "cards/agentic/session/{session_id}/status";
const INSTRUCTION_SETUP_PATH: &str = "cards/agentic/mandates/setup";
const INSTRUCTION_STATUS_PATH: &str = "cards/agentic/instructions/{instruction_id}";
const INSTRUCTION_CANCEL_PATH: &str = "cards/agentic/mandates/cancel";
const CARD_GET_PATH: &str = "v4/card/get";
const SESSION_NOT_FOUND: &str = "Session not found";
const INSTRUCTION_NOT_FOUND: &str = "INSTRUCTION_NOT_FOUND";
const NETWORK_UNAVAILABLE: &str = "NETWORK_UNAVAILABLE";

#[derive(Debug)]
pub struct AgenticTokenizationClient {
    base_url: url::Url,
    parent_headers: Headers,
    trace: RequestIdentifier,
}

impl AgenticTokenizationClient {
    pub fn new(
        state: &SessionState,
        merchant_account: &domain::MerchantAccount,
    ) -> RouterResult<Self> {
        let auth_value = format!(
            "Basic {}",
            BASE64_ENGINE.encode(format!(
                "{}:",
                super::get_agentic_payments_api_key(merchant_account)?.peek()
            ))
        );
        let mut parent_headers = Headers::new();
        parent_headers.insert(("Authorization".to_string(), auth_value.into_masked()));

        Ok(Self {
            base_url: super::get_base_url(state)?.clone(),
            parent_headers,
            trace: RequestIdentifier::new(&state.conf.trace_header.header_name)
                .use_incoming_id(IdReuse::UseIncoming),
        })
    }

    pub async fn card_add(
        &self,
        state: &SessionState,
        customer_id: id_type::GlobalCustomerId,
        customer_email: pii::Email,
        return_url: String,
    ) -> CustomResult<CardAddResponse, errors::AgenticTokenizationError> {
        let request = CardAddRequest {
            flow: CardAddFlow::AgenticEnrollment,
            customer_id,
            customer_email,
            return_url,
        };
        CardAdd::call(state, self, request)
            .await
            .map(|response| response.0)
            .map_err(map_agentic_tokenization_error)
    }

    /// `None` once the service no longer keeps the session.
    pub async fn session_status(
        &self,
        state: &SessionState,
        session_id: String,
    ) -> CustomResult<Option<SessionStatusResponse>, errors::AgenticTokenizationError> {
        GetSessionStatus::call(state, self, SessionStatusRequest { session_id })
            .await
            .map(|response| Some(response.0))
            .map_err(map_agentic_tokenization_error)
            .or_else(|error| {
                if error.current_context().is_refused(SESSION_NOT_FOUND) {
                    Ok(None)
                } else {
                    Err(error)
                }
            })
    }

    pub async fn setup_instruction(
        &self,
        state: &SessionState,
        request: InstructionSetupRequest,
    ) -> CustomResult<InstructionSetupResponse, errors::AgenticTokenizationError> {
        SetupInstruction::call(state, self, request)
            .await
            .map(|response| response.0)
            .map_err(map_agentic_tokenization_error)
    }

    /// `None` until the customer approves the instruction.
    pub async fn instruction_status(
        &self,
        state: &SessionState,
        instruction_id: String,
        customer_id: id_type::GlobalCustomerId,
    ) -> CustomResult<Option<InstructionStatusResponse>, errors::AgenticTokenizationError> {
        GetInstructionStatus::call(
            state,
            self,
            InstructionStatusRequest {
                instruction_id,
                customer_id,
            },
        )
        .await
        .map(|response| Some(response.0))
        .map_err(map_agentic_tokenization_error)
        .or_else(|error| {
            if error.current_context().is_refused(INSTRUCTION_NOT_FOUND) {
                Ok(None)
            } else {
                Err(error)
            }
        })
    }

    pub async fn cancel_instruction(
        &self,
        state: &SessionState,
        customer_id: id_type::GlobalCustomerId,
        instruction_id: String,
    ) -> CustomResult<InstructionCancelResponse, errors::AgenticTokenizationError> {
        CancelInstruction::call(
            state,
            self,
            InstructionCancelRequest {
                customer_id,
                instruction_id,
            },
        )
        .await
        .map(|response| response.0)
        .map_err(map_agentic_tokenization_error)
    }

    pub async fn credential(
        &self,
        state: &SessionState,
        request: AgenticCredentialRequest,
    ) -> CustomResult<AgenticCredentialResponse, errors::AgenticTokenizationError> {
        let credential_request = CredentialRequest {
            instruction_id: request.instruction_id,
            customer_id: request.customer_id,
            mandate_id: request.mandate_id,
            amount: major_amount(request.amount, request.currency)?,
            currency: request.currency,
            merchant: request.merchant_data.into(),
            items: order_items(request.order_details, request.currency)?,
        };
        GetCredential::call(state, self, credential_request)
            .await
            .map(|response| response.0.into())
            .map_err(map_agentic_tokenization_error)
    }
}

impl MicroserviceClient for AgenticTokenizationClient {
    fn service_name(&self) -> &'static str {
        "agentic_tokenization"
    }

    fn base_url(&self) -> &url::Url {
        &self.base_url
    }

    fn parent_headers(&self) -> &Headers {
        &self.parent_headers
    }

    fn trace(&self) -> &RequestIdentifier {
        &self.trace
    }

    fn should_forward_tenant_header(&self) -> bool {
        false
    }
}

fn map_agentic_tokenization_error(
    err: MicroserviceClientError,
) -> error_stack::Report<errors::AgenticTokenizationError> {
    let variant = match &err.kind {
        MicroserviceClientErrorKind::Upstream { status, body } if *status < 500 => {
            let error_response = serde_json::from_str::<ErrorResponse>(body)
                .map_err(|error| {
                    logger::warn!(?error, "Failed to parse the agentic tokenization error")
                })
                .unwrap_or_default();
            match error_response.error_message {
                Some(code) if code != NETWORK_UNAVAILABLE => {
                    errors::AgenticTokenizationError::RequestRefused {
                        code,
                        message: error_response.user_message.unwrap_or_default(),
                    }
                }
                _ => errors::AgenticTokenizationError::ApiError,
            }
        }
        MicroserviceClientErrorKind::Deserialize(_) => {
            errors::AgenticTokenizationError::ResponseDeserializationFailed
        }
        _ => errors::AgenticTokenizationError::ApiError,
    };
    report!(variant).attach_printable(format!("Agentic tokenization call failed: {err:?}"))
}

pub struct CardAdd;
pub struct CardAddV1Response(pub CardAddResponse);

impl TryFrom<&Self> for CardAddRequest {
    type Error = MicroserviceClientError;
    fn try_from(value: &Self) -> Result<Self, Self::Error> {
        Ok(value.clone())
    }
}

impl TryFrom<CardAddResponse> for CardAddV1Response {
    type Error = MicroserviceClientError;
    fn try_from(value: CardAddResponse) -> Result<Self, Self::Error> {
        Ok(Self(value))
    }
}

impl CardAdd {
    fn build_body(&self, request: CardAddRequest) -> Option<RequestContent> {
        Some(RequestContent::Json(Box::new(request)))
    }
}

hyperswitch_interfaces::impl_microservice_flow!(
    CardAdd,
    method = Method::Post,
    path = CARD_ADD_PATH,
    v1_request = CardAddRequest,
    v2_request = CardAddRequest,
    v2_response = CardAddResponse,
    v1_response = CardAddV1Response,
    client = AgenticTokenizationClient,
    body = CardAdd::build_body
);

pub struct GetSessionStatus;
pub struct SessionStatusV1Response(pub SessionStatusResponse);

impl TryFrom<&Self> for SessionStatusRequest {
    type Error = MicroserviceClientError;
    fn try_from(value: &Self) -> Result<Self, Self::Error> {
        Ok(value.clone())
    }
}

impl TryFrom<SessionStatusResponse> for SessionStatusV1Response {
    type Error = MicroserviceClientError;
    fn try_from(value: SessionStatusResponse) -> Result<Self, Self::Error> {
        Ok(Self(value))
    }
}

impl GetSessionStatus {
    fn build_path_params(&self, request: &SessionStatusRequest) -> Vec<(&'static str, String)> {
        vec![("session_id", request.session_id.clone())]
    }
}

hyperswitch_interfaces::impl_microservice_flow!(
    GetSessionStatus,
    method = Method::Get,
    path = SESSION_STATUS_PATH,
    v1_request = SessionStatusRequest,
    v2_request = SessionStatusRequest,
    v2_response = SessionStatusResponse,
    v1_response = SessionStatusV1Response,
    client = AgenticTokenizationClient,
    path_params = GetSessionStatus::build_path_params
);

pub struct GetCredential;
pub struct CredentialV1Response(pub CredentialResponse);

impl TryFrom<&Self> for CredentialRequest {
    type Error = MicroserviceClientError;
    fn try_from(value: &Self) -> Result<Self, Self::Error> {
        Ok(value.clone())
    }
}

impl TryFrom<CredentialResponse> for CredentialV1Response {
    type Error = MicroserviceClientError;
    fn try_from(value: CredentialResponse) -> Result<Self, Self::Error> {
        Ok(Self(value))
    }
}

impl GetCredential {
    fn build_body(&self, request: CredentialRequest) -> Option<RequestContent> {
        Some(RequestContent::Json(Box::new(request)))
    }
}

hyperswitch_interfaces::impl_microservice_flow!(
    GetCredential,
    method = Method::Post,
    path = CARD_GET_PATH,
    v1_request = CredentialRequest,
    v2_request = CredentialRequest,
    v2_response = CredentialResponse,
    v1_response = CredentialV1Response,
    client = AgenticTokenizationClient,
    body = GetCredential::build_body
);

pub struct SetupInstruction;
pub struct InstructionSetupV1Response(pub InstructionSetupResponse);

impl TryFrom<&Self> for InstructionSetupRequest {
    type Error = MicroserviceClientError;
    fn try_from(value: &Self) -> Result<Self, Self::Error> {
        Ok(value.clone())
    }
}

impl TryFrom<InstructionSetupResponse> for InstructionSetupV1Response {
    type Error = MicroserviceClientError;
    fn try_from(value: InstructionSetupResponse) -> Result<Self, Self::Error> {
        Ok(Self(value))
    }
}

impl SetupInstruction {
    fn build_body(&self, request: InstructionSetupRequest) -> Option<RequestContent> {
        Some(RequestContent::Json(Box::new(request)))
    }
}

hyperswitch_interfaces::impl_microservice_flow!(
    SetupInstruction,
    method = Method::Post,
    path = INSTRUCTION_SETUP_PATH,
    v1_request = InstructionSetupRequest,
    v2_request = InstructionSetupRequest,
    v2_response = InstructionSetupResponse,
    v1_response = InstructionSetupV1Response,
    client = AgenticTokenizationClient,
    body = SetupInstruction::build_body
);

pub struct GetInstructionStatus;
pub struct InstructionStatusV1Response(pub InstructionStatusResponse);

impl TryFrom<&Self> for InstructionStatusRequest {
    type Error = MicroserviceClientError;
    fn try_from(value: &Self) -> Result<Self, Self::Error> {
        Ok(value.clone())
    }
}

impl TryFrom<InstructionStatusResponse> for InstructionStatusV1Response {
    type Error = MicroserviceClientError;
    fn try_from(value: InstructionStatusResponse) -> Result<Self, Self::Error> {
        Ok(Self(value))
    }
}

impl GetInstructionStatus {
    fn build_path_params(&self, request: &InstructionStatusRequest) -> Vec<(&'static str, String)> {
        vec![("instruction_id", request.instruction_id.clone())]
    }

    fn build_query_params(
        &self,
        request: &InstructionStatusRequest,
    ) -> Vec<(&'static str, String)> {
        vec![(
            "customer_id",
            request.customer_id.get_string_repr().to_owned(),
        )]
    }
}

hyperswitch_interfaces::impl_microservice_flow!(
    GetInstructionStatus,
    method = Method::Get,
    path = INSTRUCTION_STATUS_PATH,
    v1_request = InstructionStatusRequest,
    v2_request = InstructionStatusRequest,
    v2_response = InstructionStatusResponse,
    v1_response = InstructionStatusV1Response,
    client = AgenticTokenizationClient,
    path_params = GetInstructionStatus::build_path_params,
    query_params = GetInstructionStatus::build_query_params
);

pub struct CancelInstruction;
pub struct InstructionCancelV1Response(pub InstructionCancelResponse);

impl TryFrom<&Self> for InstructionCancelRequest {
    type Error = MicroserviceClientError;
    fn try_from(value: &Self) -> Result<Self, Self::Error> {
        Ok(value.clone())
    }
}

impl TryFrom<InstructionCancelResponse> for InstructionCancelV1Response {
    type Error = MicroserviceClientError;
    fn try_from(value: InstructionCancelResponse) -> Result<Self, Self::Error> {
        Ok(Self(value))
    }
}

impl CancelInstruction {
    fn build_body(&self, request: InstructionCancelRequest) -> Option<RequestContent> {
        Some(RequestContent::Json(Box::new(request)))
    }
}

hyperswitch_interfaces::impl_microservice_flow!(
    CancelInstruction,
    method = Method::Post,
    path = INSTRUCTION_CANCEL_PATH,
    v1_request = InstructionCancelRequest,
    v2_request = InstructionCancelRequest,
    v2_response = InstructionCancelResponse,
    v1_response = InstructionCancelV1Response,
    client = AgenticTokenizationClient,
    body = CancelInstruction::build_body
);
