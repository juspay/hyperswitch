use common_enums::observability::alert_rules::MetricSource;
use thiserror::Error;

#[derive(Debug, Clone, Error)]
pub enum HealthCheckError {
    #[error("The liveness check failed")]
    LivenessFailed,
    #[error("Unable to reach the database")]
    DatabaseUnreachable,
    #[error("Grafana is unreachable or unhealthy")]
    GrafanaUnhealthy,
    #[error("The `{metric_source}` datasource is unreachable or unhealthy")]
    DatasourceUnhealthy { metric_source: MetricSource },
    #[error("Health check timed out")]
    TimedOut,
}
