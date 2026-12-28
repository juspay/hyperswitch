//! Get agentic credentials flow types.

use api_models::agentic_payments::{AgenticCredentialRequest, AgenticCredentialResponse};
use common_utils::request::{Method, RequestContent};
use hyperswitch_interfaces::micro_service::MicroserviceClientError;
use hyperswitch_masking::Secret;
use serde::Deserialize;
use time::PrimitiveDateTime;

use crate::client;

/// V1-facing get agentic credentials flow type.
#[derive(Debug)]
pub struct GetAgenticCredentials;

/// V1-facing get agentic credentials request.
#[derive(Debug)]
pub struct GetAgenticCredentialsV1Request {
    /// Prefix of the payment methods service's paths (e.g. "v2").
    pub modular_service_prefix: String,
    /// The credentials request.
    pub request: AgenticCredentialRequest,
}

/// Modular service response payload.
#[derive(Debug, Clone, Deserialize)]
pub struct AgenticCredentialWireResponse {
    token_number: Secret<String>,
    token_exp_month: Secret<String>,
    token_exp_year: Secret<String>,
    cryptogram: Secret<String>,
    cryptogram_type: String,
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    cryptogram_expires_at: Option<PrimitiveDateTime>,
    transaction_reference_id: String,
}

impl TryFrom<&GetAgenticCredentialsV1Request> for AgenticCredentialRequest {
    type Error = MicroserviceClientError;

    fn try_from(request: &GetAgenticCredentialsV1Request) -> Result<Self, Self::Error> {
        Ok(request.request.clone())
    }
}

impl TryFrom<AgenticCredentialWireResponse> for AgenticCredentialResponse {
    type Error = MicroserviceClientError;

    fn try_from(response: AgenticCredentialWireResponse) -> Result<Self, Self::Error> {
        Ok(Self {
            token_number: response.token_number,
            token_exp_month: response.token_exp_month,
            token_exp_year: response.token_exp_year,
            cryptogram: response.cryptogram,
            cryptogram_type: response.cryptogram_type,
            cryptogram_expires_at: response.cryptogram_expires_at,
            transaction_reference_id: response.transaction_reference_id,
        })
    }
}

impl GetAgenticCredentials {
    fn build_body(&self, request: AgenticCredentialRequest) -> Option<RequestContent> {
        Some(RequestContent::Json(Box::new(request)))
    }

    fn build_path_params(
        &self,
        request: &GetAgenticCredentialsV1Request,
    ) -> Vec<(&'static str, String)> {
        vec![("prefix", request.modular_service_prefix.clone())]
    }
}

hyperswitch_interfaces::impl_microservice_flow!(
    GetAgenticCredentials,
    method = Method::Post,
    path = "/{prefix}/payment-methods/agentic-credentials",
    v1_request = GetAgenticCredentialsV1Request,
    v2_request = AgenticCredentialRequest,
    v2_response = AgenticCredentialWireResponse,
    v1_response = AgenticCredentialResponse,
    client = client::PaymentMethodClient<'_>,
    body = GetAgenticCredentials::build_body,
    path_params = GetAgenticCredentials::build_path_params
);
