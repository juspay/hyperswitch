use std::collections::HashMap;

use common_enums::observability::alert_rules::MetricSource;
use serde::Serialize;

/// One field per dependency, `false` when its check failed. A dependency that is not configured is
/// left out.
#[derive(Debug, Serialize)]
pub struct HealthCheckResponse {
    pub database: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grafana: Option<HashMap<MetricSource, bool>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub router: Option<bool>,
}
