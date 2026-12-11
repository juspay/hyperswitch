use actix_web::{http::header::AUTHORIZATION, HttpRequest};
use common_enums::PermissionGroup;
use common_utils::{
    consts::TENANT_HEADER,
    errors::CustomResult,
    request::{Method, RequestBuilder},
};
use error_stack::{report, ResultExt};
use hyperswitch_masking::{Mask as _, PeekInterface};
use reqwest::StatusCode;

use crate::{errors::ObservabilityAppError, routes::AppState};

pub const X_INTERNAL_API_KEY: &str = "x-internal-api-key";
const ROLE_FROM_TOKEN_PATH: &str = "/user/role";
const ROLE_FROM_TOKEN_TIMEOUT_SECONDS: u64 = 10;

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

pub struct HyperswitchJwtAuth(pub PermissionGroup);

impl AuthValidator for HyperswitchJwtAuth {
    type AuthData = ();

    async fn validate(
        &self,
        req: &HttpRequest,
        state: AppState,
    ) -> CustomResult<Self::AuthData, ObservabilityAppError> {
        let authorization = req
            .headers()
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .ok_or_else(|| {
                report!(ObservabilityAppError::Unauthorized)
                    .attach_printable("Authorization header is missing or not valid UTF-8")
            })?;
        let mut headers = vec![(
            AUTHORIZATION.to_string(),
            authorization.to_owned().into_masked(),
        )];
        if let Some(tenant_id) = req
            .headers()
            .get(TENANT_HEADER)
            .and_then(|value| value.to_str().ok())
        {
            headers.push((TENANT_HEADER.to_string(), tenant_id.to_owned().into()));
        }
        let request = RequestBuilder::new()
            .method(Method::Get)
            .url(&format!(
                "{}{ROLE_FROM_TOKEN_PATH}",
                state.conf.router.base_url.as_str().trim_end_matches('/')
            ))
            .attach_default_headers()
            .headers(headers)
            .build();
        let response = external_services::http_client::send_request(
            &state.conf.proxy,
            request,
            Some(ROLE_FROM_TOKEN_TIMEOUT_SECONDS),
        )
        .await
        .change_context(ObservabilityAppError::InternalServerError)
        .attach_printable("Failed to reach the router to validate the token")?;
        match response.status() {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                return Err(report!(ObservabilityAppError::Unauthorized)
                    .attach_printable("Router rejected the token"));
            }
            status if !status.is_success() => {
                return Err(
                    report!(ObservabilityAppError::InternalServerError).attach_printable(format!(
                        "Router answered {status} while validating the token"
                    )),
                );
            }
            _ => {}
        }
        let permission_groups = response
            .json::<Vec<PermissionGroup>>()
            .await
            .change_context(ObservabilityAppError::InternalServerError)
            .attach_printable("Failed to read the token's permission groups")?;
        if !permission_groups.contains(&self.0) {
            return Err(report!(ObservabilityAppError::Forbidden)
                .attach_printable(format!("Token lacks the {} permission group", self.0)));
        }
        Ok(())
    }
}
