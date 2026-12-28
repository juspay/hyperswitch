use actix_web::{http::header::AUTHORIZATION, HttpRequest};
use common_utils::{
    errors::CustomResult,
    request::{Method, RequestBuilder, RequestContent},
};
use error_stack::{report, ResultExt};
use hyperswitch_masking::{Mask as _, PeekInterface, Secret};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};

use crate::{errors::ObservabilityAppError, routes::AppState};

pub const X_INTERNAL_API_KEY: &str = "x-internal-api-key";
const AUTHORIZE_TOKEN_PATH: &str = "/user/internal/authorize";
const USER_DETAILS_PATH: &str = "/user";
const X_TENANT_ID: &str = "x-tenant-id";

// Variants are named like the router's `Permission` variants, which the router parses from the request.
#[derive(Clone, Copy, Debug)]
pub enum Permission {
    MerchantAlertRead,
    MerchantAlertWrite,
    MerchantMonitoringRead,
}

impl Permission {
    fn as_str(self) -> &'static str {
        match self {
            Self::MerchantAlertRead => "MerchantAlertRead",
            Self::MerchantAlertWrite => "MerchantAlertWrite",
            Self::MerchantMonitoringRead => "MerchantMonitoringRead",
        }
    }
}

// Only used inside this crate, where the futures need not be `Send`.
#[allow(async_fn_in_trait)]
pub trait AuthValidator {
    type AuthData: Send;

    async fn validate(
        &self,
        req: &HttpRequest,
        state: AppState,
    ) -> CustomResult<Self::AuthData, ObservabilityAppError>;
}

pub struct NoAuth;

impl AuthValidator for NoAuth {
    type AuthData = ();

    async fn validate(
        &self,
        _req: &HttpRequest,
        _state: AppState,
    ) -> CustomResult<Self::AuthData, ObservabilityAppError> {
        Ok(())
    }
}

pub struct InternalApiKeyAuth;

impl AuthValidator for InternalApiKeyAuth {
    type AuthData = ();

    async fn validate(
        &self,
        req: &HttpRequest,
        state: AppState,
    ) -> CustomResult<Self::AuthData, ObservabilityAppError> {
        let request_api_key = req
            .headers()
            .get(X_INTERNAL_API_KEY)
            .and_then(|value| value.to_str().ok())
            .ok_or_else(|| {
                report!(ObservabilityAppError::Unauthorized)
                    .attach_printable("Internal API key header is missing or not valid UTF-8")
            })?;
        if request_api_key != state.conf.auth.get_inner().internal_api_key.peek() {
            return Err(report!(ObservabilityAppError::Unauthorized)
                .attach_printable("Internal API key authentication failure"));
        }
        Ok(())
    }
}

#[derive(Serialize)]
struct AuthorizeTokenRequest {
    token: Secret<String>,
    permission: &'static str,
}

pub struct HyperswitchJwtAuth {
    pub permission: Permission,
}

impl AuthValidator for HyperswitchJwtAuth {
    type AuthData = Secret<String>;

    async fn validate(
        &self,
        req: &HttpRequest,
        state: AppState,
    ) -> CustomResult<Self::AuthData, ObservabilityAppError> {
        let token = req
            .headers()
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|authorization| authorization.strip_prefix("Bearer "))
            .map(|token| Secret::new(token.to_owned()))
            .ok_or_else(|| {
                report!(ObservabilityAppError::Unauthorized)
                    .attach_printable("Bearer token is missing from the authorization header")
            })?;
        authorize_token(&state, &token, self.permission).await?;
        Ok(token)
    }
}

pub async fn authorize_token(
    state: &AppState,
    token: &Secret<String>,
    permission: Permission,
) -> CustomResult<(), ObservabilityAppError> {
    let request = RequestBuilder::new()
        .method(Method::Post)
        .url(&format!(
            "{}{AUTHORIZE_TOKEN_PATH}",
            state.conf.router.base_url
        ))
        .attach_default_headers()
        .header(X_TENANT_ID, &state.conf.router.tenant_id)
        .set_body(RequestContent::Json(Box::new(AuthorizeTokenRequest {
            token: token.clone(),
            permission: permission.as_str(),
        })))
        .build();
    let response = external_services::http_client::send_request(&state.conf.proxy, request, None)
        .await
        .change_context(ObservabilityAppError::InternalServerError)
        .attach_printable("Failed to reach the router to authorize the token")?;
    match response.status() {
        StatusCode::OK => Ok(()),
        StatusCode::UNAUTHORIZED => Err(report!(ObservabilityAppError::Unauthorized)
            .attach_printable("Router rejected the token")),
        StatusCode::FORBIDDEN => Err(report!(ObservabilityAppError::Forbidden)
            .attach_printable("Token lacks the permission this API needs")),
        status => Err(report!(ObservabilityAppError::InternalServerError)
            .attach_printable(format!("Router answered {status}"))),
    }
}

#[derive(Deserialize)]
struct UserDetailsResponse {
    email: String,
}

pub async fn get_user_email(
    state: &AppState,
    token: &Secret<String>,
) -> CustomResult<String, ObservabilityAppError> {
    let authorization = format!("Bearer {}", token.peek()).into_masked();
    let request = RequestBuilder::new()
        .method(Method::Get)
        .url(&format!(
            "{}{USER_DETAILS_PATH}",
            state.conf.router.base_url
        ))
        .attach_default_headers()
        .header(X_TENANT_ID, &state.conf.router.tenant_id)
        .headers(vec![(AUTHORIZATION.to_string(), authorization)])
        .build();
    let response = external_services::http_client::send_request(&state.conf.proxy, request, None)
        .await
        .change_context(ObservabilityAppError::InternalServerError)
        .attach_printable("Failed to reach the router to read the user")?;
    match response.status() {
        StatusCode::OK => response
            .json::<UserDetailsResponse>()
            .await
            .map(|user| user.email)
            .change_context(ObservabilityAppError::InternalServerError)
            .attach_printable("Failed to parse the router's user details"),
        StatusCode::UNAUTHORIZED => Err(report!(ObservabilityAppError::Unauthorized)
            .attach_printable("Router rejected the token")),
        status => Err(report!(ObservabilityAppError::InternalServerError)
            .attach_printable(format!("Router answered {status}"))),
    }
}
