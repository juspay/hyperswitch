use api_models::errors::types::{ApiError, ApiErrorResponse};
use common_utils::errors::{CustomResult, ErrorSwitchFrom};
use thiserror::Error;

use crate::types::ApplicationResponse;

#[derive(Debug, Error)]
pub enum NotifierError {
    #[error("Something went wrong")]
    InternalServerError,
    #[error("The request body is invalid")]
    InvalidRequest,
    #[error("No destination is configured under the requested id")]
    UnknownDestination,
    #[error("The destination could not be reached")]
    ProviderUnavailable,
    #[error("The provider is not configured on this server")]
    ProviderNotConfigured,
}

impl NotifierError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::InternalServerError => "internal_error",
            Self::InvalidRequest => "invalid_request",
            Self::UnknownDestination => "unknown_destination",
            Self::ProviderUnavailable => "provider_unavailable",
            Self::ProviderNotConfigured => "provider_not_configured",
        }
    }
}

pub type NotifierResult<T> = CustomResult<T, NotifierError>;
pub type NotifierResponse<T> = NotifierResult<ApplicationResponse<T>>;

impl ErrorSwitchFrom<NotifierError> for ApiErrorResponse {
    fn switch_from(error: &NotifierError) -> Self {
        match error {
            NotifierError::InternalServerError => {
                Self::InternalServerError(ApiError::new("HE", 0, error.to_string(), None))
            }
            NotifierError::InvalidRequest => {
                Self::BadRequest(ApiError::new("IR", 4, error.to_string(), None))
            }
            // The caller already has the id it sent, and the configured ids are deliberately not
            // listed.
            NotifierError::UnknownDestination => {
                Self::NotFound(ApiError::new("IR", 2, "Unknown destination", None))
            }
            NotifierError::ProviderUnavailable => Self::InternalServerError(ApiError::new(
                "HE",
                3,
                "The destination could not be reached",
                None,
            )),
            NotifierError::ProviderNotConfigured => {
                Self::InternalServerError(ApiError::new("HE", 4, error.to_string(), None))
            }
        }
    }
}
