pub mod cloudwatch;
pub mod loki;
pub mod victoria_metrics;

use common_types::observability::alert_rules::AlertQuery;
use time::PrimitiveDateTime;

use crate::{
    domain::metrics::{EvaluationWindow, MetricSeries, Readings},
    errors::{alert_rules::AlertRulesResult, metrics::MetricsResult},
    services::metrics::MetricsSources,
};

// Only used inside this crate, where the futures need not be `Send`.
#[allow(async_fn_in_trait)]
pub trait AlertQueryExt {
    async fn measure(&self, metrics: &MetricsSources, now: PrimitiveDateTime) -> Readings;

    async fn read_series(
        &self,
        metrics: &MetricsSources,
        window: &EvaluationWindow,
    ) -> MetricsResult<Vec<MetricSeries>>;

    fn validate(&self) -> AlertRulesResult<()>;
}

impl AlertQueryExt for AlertQuery {
    async fn measure(&self, metrics: &MetricsSources, now: PrimitiveDateTime) -> Readings {
        match self {
            Self::GrafanaCloudwatch(query) => query.measure(metrics, now).await,
            Self::GrafanaLoki(query) => query.measure(metrics, now).await,
            Self::GrafanaVictoriaMetrics(query) => query.measure(metrics, now).await,
        }
    }

    async fn read_series(
        &self,
        metrics: &MetricsSources,
        window: &EvaluationWindow,
    ) -> MetricsResult<Vec<MetricSeries>> {
        match self {
            Self::GrafanaCloudwatch(query) => query.read_series(metrics, window).await,
            Self::GrafanaLoki(query) => query.read_series(metrics, window).await,
            Self::GrafanaVictoriaMetrics(query) => query.read_series(metrics, window).await,
        }
    }

    fn validate(&self) -> AlertRulesResult<()> {
        match self {
            Self::GrafanaCloudwatch(query) => query.validate(),
            Self::GrafanaLoki(query) => query.validate(),
            Self::GrafanaVictoriaMetrics(query) => query.validate(),
        }
    }
}
