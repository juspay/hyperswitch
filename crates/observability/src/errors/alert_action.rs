use api_models::errors::types::{ApiError, ApiErrorResponse};
use common_utils::errors::{CustomResult, ErrorSwitchFrom};
use thiserror::Error;

use crate::types::ApplicationResponse;

#[derive(Debug, Error)]
pub enum AlertActionError {
    #[error("Something went wrong")]
    InternalServerError,
    #[error("The alert action does not exist")]
    ActionNotFound,
}

pub type AlertActionResult<T> = CustomResult<T, AlertActionError>;
pub type AlertActionResponse<T> = AlertActionResult<ApplicationResponse<T>>;

impl ErrorSwitchFrom<AlertActionError> for ApiErrorResponse {
    fn switch_from(error: &AlertActionError) -> Self {
        match error {
            AlertActionError::InternalServerError => {
                Self::InternalServerError(ApiError::new("HE", 0, error.to_string(), None))
            }
            AlertActionError::ActionNotFound => {
                Self::NotFound(ApiError::new("HE", 2, error.to_string(), None))
            }
        }
    }
}
