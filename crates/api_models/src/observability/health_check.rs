use std::collections::HashMap;

use common_enums::observability::alert_rules::MetricSource;
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct HealthCheckResponse {
    pub database: bool,
    pub grafana: HashMap<MetricSource, bool>,
}
