use thiserror::Error;

/// Why a deep health check failed. Only logged: the response says which dependency, not why.
#[derive(Debug, Clone, Error)]
pub enum HealthCheckError {
    #[error("Unable to reach the database")]
    DatabaseUnreachable,
    #[error("Grafana is unreachable or unhealthy")]
    GrafanaUnhealthy,
    #[error("The datasource is unreachable or unhealthy")]
    DatasourceUnhealthy,
    #[error("Health check timed out")]
    TimedOut,
}
