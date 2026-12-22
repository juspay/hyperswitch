pub mod alert_action;
pub mod alert_manager;
pub mod alert_occurrence;
pub mod alert_rules;
pub mod handlers;
pub mod metrics;
pub mod notifier;
pub mod utils;

use actix_web::{http::StatusCode, ResponseError};
use api_models::errors::types::{ApiError, ApiErrorResponse};
use common_utils::errors::{ErrorSwitch, ErrorSwitchFrom};
use thiserror::Error;

pub use self::handlers::{custom_error_handlers, default_handler};
use crate::core::router_client::RouterError;

#[derive(Debug, Error)]
pub enum ConfigurationError {
    #[error("Error in parsing config: {0}")]
    ConfigParsingError(String),
    #[error("Application configuration error")]
    ConfigurationError,
    #[error("I/O: {0}")]
    IoError(std::io::Error),
    #[error("Failed to set up the logger")]
    LoggerSetupFailed,
    #[error("Failed to resolve the secrets in the configuration")]
    SecretsResolutionFailed,
    #[error("Failed to connect to the observability database")]
    DatabaseConnectionFailed,
}

impl From<std::io::Error> for ConfigurationError {
    fn from(err: std::io::Error) -> Self {
        Self::IoError(err)
    }
}

pub type ObservabilityResult<T> = error_stack::Result<T, ConfigurationError>;

#[derive(Debug, Clone, Error)]
pub enum ObservabilityAppError {
    #[error("Something went wrong")]
    InternalServerError,
    #[error("API key not provided or invalid")]
    Unauthorized,
    #[error("The user's role does not allow this API")]
    Forbidden,
    #[error("Unrecognized request URL")]
    InvalidRequestUrl,
    #[error("The HTTP method is not applicable for this API")]
    InvalidHttpMethod,
    #[error("Router unavailable")]
    RouterUnavailable,
}

impl ErrorSwitchFrom<ObservabilityAppError> for ApiErrorResponse {
    fn switch_from(error: &ObservabilityAppError) -> Self {
        match error {
            ObservabilityAppError::InternalServerError => {
                Self::InternalServerError(ApiError::new("HE", 0, error.to_string(), None))
            }
            ObservabilityAppError::Unauthorized => {
                Self::Unauthorized(ApiError::new("IR", 1, error.to_string(), None))
            }
            ObservabilityAppError::Forbidden => {
                Self::ForbiddenCommonResource(ApiError::new("IR", 22, error.to_string(), None))
            }
            ObservabilityAppError::InvalidRequestUrl => {
                Self::NotFound(ApiError::new("IR", 2, error.to_string(), None))
            }
            ObservabilityAppError::InvalidHttpMethod => {
                Self::MethodNotAllowed(ApiError::new("IR", 3, error.to_string(), None))
            }
            ObservabilityAppError::RouterUnavailable => Self::ConnectorError(
                ApiError::new("HE", 4, error.to_string(), None),
                StatusCode::SERVICE_UNAVAILABLE,
            ),
        }
    }
}

impl From<RouterError> for ObservabilityAppError {
    fn from(error: RouterError) -> Self {
        match error {
            RouterError::InvalidCredential => Self::Unauthorized,
            RouterError::PermissionDenied => Self::Forbidden,
            RouterError::Unavailable => Self::RouterUnavailable,
        }
    }
}

impl ResponseError for ObservabilityAppError {
    fn status_code(&self) -> StatusCode {
        <Self as ErrorSwitch<ApiErrorResponse>>::switch(self).status_code()
    }

    fn error_response(&self) -> actix_web::HttpResponse {
        <Self as ErrorSwitch<ApiErrorResponse>>::switch(self).error_response()
    }
}
