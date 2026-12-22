use api_models::errors::types::{ApiError, ApiErrorResponse};
use common_utils::errors::{CustomResult, ErrorSwitchFrom};
use thiserror::Error;

use crate::types::ApplicationResponse;

#[derive(Debug, Error)]
pub enum MetricsError {
    #[error("Grafana base URL is not configured")]
    MissingGrafanaBaseUrl,
    #[error("No datasource is configured for the rule's metric source")]
    DatasourceNotConfigured,
    #[error("Failed to send the metric request")]
    RequestFailed,
    #[error("The metric request timed out")]
    RequestTimedOut,
    #[error("The datasource rejected the credential")]
    Unauthorized,
    #[error("The datasource responded with HTTP status {status}")]
    HttpStatus { status: u16 },
    #[error("The datasource refused the query")]
    QueryRefused,
    #[error("Grafana reported the health check as failed")]
    Unhealthy,
    #[error("The datasource returned an unexpected response")]
    UnexpectedResponse,
    #[error("The evaluation time range is invalid")]
    InvalidTimeRange,
    #[error("The alert rules could not be read")]
    RulesUnavailable,
}

pub type MetricsResult<T> = CustomResult<T, MetricsError>;
pub type MetricsResponse<T> = MetricsResult<ApplicationResponse<T>>;

impl ErrorSwitchFrom<MetricsError> for ApiErrorResponse {
    fn switch_from(error: &MetricsError) -> Self {
        match error {
            MetricsError::MissingGrafanaBaseUrl
            | MetricsError::DatasourceNotConfigured
            | MetricsError::RequestFailed
            | MetricsError::RequestTimedOut
            | MetricsError::Unauthorized
            | MetricsError::HttpStatus { .. }
            | MetricsError::QueryRefused
            | MetricsError::Unhealthy
            | MetricsError::UnexpectedResponse
            | MetricsError::InvalidTimeRange
            | MetricsError::RulesUnavailable => {
                Self::InternalServerError(ApiError::new("HE", 0, "Something went wrong", None))
            }
        }
    }
}
