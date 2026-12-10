use serde::Serialize;

/// `true` when a dependency's check passed. A dependency that is not configured is left out.
#[derive(Debug, Serialize)]
pub struct HealthCheckResponse {
    pub database: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grafana: Option<GrafanaHealthResponse>,
}

#[derive(Debug, Serialize)]
pub struct GrafanaHealthResponse {
    /// Grafana itself: its web server answers and it can reach its own database.
    #[serde(rename = "self")]
    pub server: bool,
    /// The CloudWatch datasource, tested by Grafana with its AWS credentials.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cloudwatch: Option<bool>,
    /// The Loki datasource, tested by Grafana with a query on the Loki server.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loki: Option<bool>,
}
