use actix_web::{http::header::AUTHORIZATION, HttpRequest};
use common_enums::PermissionGroup;
use common_utils::{
    errors::CustomResult,
    request::{Method, RequestBuilder},
};
use error_stack::{report, ResultExt};
use hyperswitch_masking::{Mask as _, PeekInterface};

use crate::{errors::ObservabilityAppError, routes::AppState};

pub const X_INTERNAL_API_KEY: &str = "x-internal-api-key";
const ROLE_FROM_TOKEN_PATH: &str = "/user/role";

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

pub struct HyperswitchJwtAuth(pub &'static [PermissionGroup]);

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
        if admin_api_key_in_authorization(authorization).is_some() {
            return AdminApiAuth.validate(req, state).await;
        }
        let request = RequestBuilder::new()
            .method(Method::Get)
            .url(&format!(
                "{}{ROLE_FROM_TOKEN_PATH}",
                state.conf.router.base_url
            ))
            .attach_default_headers()
            .headers(vec![(
                AUTHORIZATION.to_string(),
                authorization.to_owned().into_masked(),
            )])
            .build();
        let response =
            external_services::http_client::send_request(&state.conf.proxy, request, None)
                .await
                .change_context(ObservabilityAppError::InternalServerError)
                .attach_printable("Failed to reach the router to validate the token")?;
        if !response.status().is_success() {
            return Err(report!(ObservabilityAppError::Unauthorized)
                .attach_printable(format!("Router answered {}", response.status())));
        }
        let permission_groups = response
            .json::<Vec<PermissionGroup>>()
            .await
            .change_context(ObservabilityAppError::InternalServerError)
            .attach_printable("Failed to read the token's permission groups")?;
        if !permission_groups.iter().any(|group| self.0.contains(group)) {
            return Err(report!(ObservabilityAppError::Forbidden)
                .attach_printable("Token lacks the permission group this API needs"));
        }
        Ok(())
    }
}

pub struct AdminApiAuth;

impl AuthValidator for AdminApiAuth {
    type AuthData = ();

    async fn validate(
        &self,
        req: &HttpRequest,
        state: AppState,
    ) -> CustomResult<Self::AuthData, ObservabilityAppError> {
        let request_admin_api_key = req
            .headers()
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(admin_api_key_in_authorization)
            .ok_or_else(|| {
                report!(ObservabilityAppError::Unauthorized)
                    .attach_printable("Admin API key is missing from the authorization header")
            })?;
        if request_admin_api_key != state.conf.auth.get_inner().admin_api_key.peek() {
            return Err(report!(ObservabilityAppError::Unauthorized)
                .attach_printable("Admin API key authentication failure"));
        }
        Ok(())
    }
}

fn admin_api_key_in_authorization(authorization: &str) -> Option<&str> {
    authorization
        .split(',')
        .find_map(|part| part.trim().strip_prefix("admin-api-key="))
        .filter(|admin_api_key| !admin_api_key.is_empty())
}
