use api_models::errors::types::{ApiError, ApiErrorResponse};
use common_utils::errors::{CustomResult, ErrorSwitchFrom};
use thiserror::Error;

use crate::types::ApplicationResponse;

#[derive(Debug, Error)]
pub enum AlertOccurrenceError {
    #[error("Something went wrong")]
    InternalServerError,
    #[error("The alert occurrence does not exist")]
    OccurrenceNotFound,
}

pub type AlertOccurrenceResult<T> = CustomResult<T, AlertOccurrenceError>;
pub type AlertOccurrenceResponse<T> = AlertOccurrenceResult<ApplicationResponse<T>>;

impl ErrorSwitchFrom<AlertOccurrenceError> for ApiErrorResponse {
    fn switch_from(error: &AlertOccurrenceError) -> Self {
        match error {
            AlertOccurrenceError::InternalServerError => {
                Self::InternalServerError(ApiError::new("HE", 0, error.to_string(), None))
            }
            AlertOccurrenceError::OccurrenceNotFound => {
                Self::NotFound(ApiError::new("HE", 2, error.to_string(), None))
            }
        }
    }
}
