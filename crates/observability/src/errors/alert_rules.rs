use api_models::errors::types::{ApiError, ApiErrorResponse};
use common_enums::observability::alert_rules::{MetricSource, Severity};
use common_utils::errors::{CustomResult, ErrorSwitchFrom};
use thiserror::Error;

use crate::{
    domain::metrics::MAX_END_OFFSET_SECONDS,
    domain_models::alert_rules::{MAX_DATAPOINTS_PER_SERIES, MAX_ID_LENGTH, MAX_NAME_LENGTH},
    types::ApplicationResponse,
};

#[derive(Debug, Error)]
pub enum AlertRulesError {
    #[error("Something went wrong")]
    InternalServerError,
    #[error(
        "id must be 1 to {} lowercase letters, digits, `-` or `_`, starting with a letter or digit",
        MAX_ID_LENGTH
    )]
    InvalidId,
    #[error("name must be 1 to {} characters", MAX_NAME_LENGTH)]
    InvalidName,
    #[error("No datasource is configured for `{metric_source}`")]
    DatasourceNotConfigured { metric_source: MetricSource },
    #[error("interval_seconds must be greater than 0")]
    InvalidInterval,
    #[error("query.period must be greater than 0")]
    InvalidPeriod,
    #[error("query.end_offset_seconds must be at most {}", MAX_END_OFFSET_SECONDS)]
    EndOffsetTooLarge,
    #[error("query.expr must not use $__range; use a fixed window such as [5m]")]
    RangeVariableInExpression,
    #[error("thresholds.severities must have at least one entry")]
    NoSeverities,
    #[error("thresholds.severities.{severity}.threshold must be a finite number")]
    NonFiniteThreshold { severity: Severity },
    #[error("An alert rule with this id already exists")]
    RuleAlreadyExists,
    #[error("The alert rule does not exist")]
    RuleNotFound,
    #[error("start_time must be before end_time")]
    InvalidTimeRange,
    #[error("end_time must not be in the future")]
    EndTimeInFuture,
    #[error(
        "start_time to end_time must cover at most {} of the rule's periods",
        MAX_DATAPOINTS_PER_SERIES
    )]
    TimeRangeTooLong,
}

pub type AlertRulesResult<T> = CustomResult<T, AlertRulesError>;
pub type AlertRulesResponse<T> = AlertRulesResult<ApplicationResponse<T>>;

impl ErrorSwitchFrom<AlertRulesError> for ApiErrorResponse {
    fn switch_from(error: &AlertRulesError) -> Self {
        match error {
            AlertRulesError::InternalServerError => {
                Self::InternalServerError(ApiError::new("HE", 0, error.to_string(), None))
            }
            AlertRulesError::InvalidId
            | AlertRulesError::InvalidName
            | AlertRulesError::DatasourceNotConfigured { .. }
            | AlertRulesError::InvalidInterval
            | AlertRulesError::InvalidPeriod
            | AlertRulesError::EndOffsetTooLarge
            | AlertRulesError::RangeVariableInExpression
            | AlertRulesError::NoSeverities
            | AlertRulesError::NonFiniteThreshold { .. }
            | AlertRulesError::InvalidTimeRange
            | AlertRulesError::EndTimeInFuture
            | AlertRulesError::TimeRangeTooLong => {
                Self::BadRequest(ApiError::new("IR", 4, error.to_string(), None))
            }
            AlertRulesError::RuleAlreadyExists => {
                Self::BadRequest(ApiError::new("HE", 1, error.to_string(), None))
            }
            AlertRulesError::RuleNotFound => {
                Self::NotFound(ApiError::new("HE", 2, error.to_string(), None))
            }
        }
    }
}
