use actix_web::{http::header::AUTHORIZATION, HttpRequest};
use common_utils::errors::CustomResult;
use error_stack::report;
use hyperswitch_masking::{PeekInterface, Secret};

use crate::{errors::ObservabilityAppError, routes::AppState};

pub const X_INTERNAL_API_KEY: &str = "x-internal-api-key";
// Names of the router's `Permission` variants, which the router parses from the request.
pub const ALERT_READ_PERMISSION: &str = "MerchantAlertRead";
pub const ALERT_WRITE_PERMISSION: &str = "MerchantAlertWrite";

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

pub struct HyperswitchJwtAuth(pub &'static str);

impl AuthValidator for HyperswitchJwtAuth {
    type AuthData = ();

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
            .ok_or_else(|| {
                report!(ObservabilityAppError::Unauthorized)
                    .attach_printable("Bearer token is missing from the authorization header")
            })?;
        let client = state.router_transport.as_deref().ok_or_else(|| {
            report!(ObservabilityAppError::RouterUnavailable)
                .attach_printable("Router client is not configured")
        })?;
        client
            .authorize_token(&Secret::new(token.to_owned()), self.0)
            .await
            .map_err(|error| report!(ObservabilityAppError::from(error)))
    }
}
