use actix_web::{http::header::AUTHORIZATION, HttpRequest};
use common_utils::errors::CustomResult;
use error_stack::report;
use hyperswitch_masking::PeekInterface;

use crate::{errors::ObservabilityAppError, routes::AppState};

pub const X_INTERNAL_API_KEY: &str = "x-internal-api-key";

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
