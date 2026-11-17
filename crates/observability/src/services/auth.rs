use actix_web::HttpRequest;
use common_utils::errors::CustomResult;

use crate::{errors::ObservabilityAppError, routes::AppState};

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
