use api_models::errors::types::{ApiError, ApiErrorResponse};
use common_utils::errors::{CustomResult, ErrorSwitchFrom};
use thiserror::Error;

use crate::{
    domain::alert_action::implementations::notification::MAX_EMAIL_RECIPIENTS,
    types::ApplicationResponse,
};

#[derive(Debug, Error)]
pub enum AlertActionError {
    #[error("Something went wrong")]
    InternalServerError,
    #[error("The alert action does not exist")]
    ActionNotFound,
    #[error("Another action of the rule already has this priority")]
    PriorityAlreadyInUse,
    #[error("destination.to must have at least one address")]
    NoEmailRecipients,
    #[error(
        "An email can have at most {} recipients in to and cc together",
        MAX_EMAIL_RECIPIENTS
    )]
    TooManyEmailRecipients,
    #[error("Email is not configured on this server")]
    EmailNotConfigured,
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
            AlertActionError::PriorityAlreadyInUse => {
                Self::BadRequest(ApiError::new("HE", 1, error.to_string(), None))
            }
            AlertActionError::NoEmailRecipients
            | AlertActionError::TooManyEmailRecipients
            | AlertActionError::EmailNotConfigured => {
                Self::BadRequest(ApiError::new("IR", 4, error.to_string(), None))
            }
        }
    }
}
