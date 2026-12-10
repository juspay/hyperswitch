use thiserror::Error;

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
