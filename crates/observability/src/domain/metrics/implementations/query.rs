pub mod cloudwatch;
pub mod loki;

use common_types::observability::alert_rules::AlertQuery;
use time::PrimitiveDateTime;

use crate::{domain::metrics::Readings, services::metrics::MetricsSources};

// Only used inside this crate, where the futures need not be `Send`.
#[allow(async_fn_in_trait)]
pub trait AlertQueryExt {
    async fn measure(&self, metrics: &MetricsSources, now: PrimitiveDateTime) -> Readings;
}

impl AlertQueryExt for AlertQuery {
    async fn measure(&self, metrics: &MetricsSources, now: PrimitiveDateTime) -> Readings {
        match self {
            Self::GrafanaCloudwatch(query) => query.measure(metrics, now).await,
            Self::GrafanaLoki(query) => query.measure(metrics, now).await,
        }
    }
}
