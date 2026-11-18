use api_models::errors::types::{ApiError, ApiErrorResponse};
use common_utils::errors::{CustomResult, ErrorSwitchFrom};
use thiserror::Error;

use crate::types::ApplicationResponse;

#[derive(Debug, Error)]
pub enum AlertManagerError {
    #[error("Something went wrong")]
    InternalServerError,
    #[error("The request body could not be parsed")]
    InvalidRequest,
    #[error("The active threshold rule limit has been reached")]
    ThresholdActiveRuleLimitReached,
    #[error("The active blacklist rule limit has been reached")]
    BlacklistActiveRuleLimitReached,
}

pub type AlertManagerResult<T> = CustomResult<T, AlertManagerError>;
pub type AlertManagerResponse<T> = AlertManagerResult<ApplicationResponse<T>>;

impl ErrorSwitchFrom<AlertManagerError> for ApiErrorResponse {
    fn switch_from(error: &AlertManagerError) -> Self {
        match error {
            AlertManagerError::InternalServerError => {
                Self::InternalServerError(ApiError::new("HE", 0, error.to_string(), None))
            }
            AlertManagerError::InvalidRequest => {
                Self::BadRequest(ApiError::new("IR", 4, error.to_string(), None))
            }
            AlertManagerError::ThresholdActiveRuleLimitReached
            | AlertManagerError::BlacklistActiveRuleLimitReached => {
                Self::Conflict(ApiError::new("IR", 5, error.to_string(), None))
            }
        }
    }
}
