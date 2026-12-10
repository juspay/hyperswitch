use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct HealthCheckResponse {
    pub database: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grafana: Option<GrafanaHealthResponse>,
}

#[derive(Debug, Serialize)]
pub struct GrafanaHealthResponse {
    #[serde(rename = "self")]
    pub server: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cloudwatch: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loki: Option<bool>,
}
