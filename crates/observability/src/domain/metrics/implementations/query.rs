pub mod cloudwatch;
pub mod loki;

use common_enums::observability::alert_rules::MetricGranularity;
use common_types::observability::alert_rules::AlertQuery;
use time::PrimitiveDateTime;

use crate::{
    domain::metrics::{MetricSeries, Readings},
    errors::{alert_rules::AlertRulesResult, metrics::MetricsResult},
    services::metrics::MetricsSources,
};

// Only used inside this crate, where the futures need not be `Send`.
#[allow(async_fn_in_trait)]
pub trait AlertQueryExt {
    async fn measure(&self, metrics: &MetricsSources, now: PrimitiveDateTime) -> Readings;

    async fn read_series_in_range(
        &self,
        metrics: &MetricsSources,
        end: PrimitiveDateTime,
        range_seconds: u32,
        granularity: MetricGranularity,
    ) -> MetricsResult<(u32, Vec<MetricSeries>)>;

    fn validate(&self) -> AlertRulesResult<()>;
}

impl AlertQueryExt for AlertQuery {
    async fn measure(&self, metrics: &MetricsSources, now: PrimitiveDateTime) -> Readings {
        match self {
            Self::GrafanaCloudwatch(query) => query.measure(metrics, now).await,
            Self::GrafanaLoki(query) => query.measure(metrics, now).await,
        }
    }

    async fn read_series_in_range(
        &self,
        metrics: &MetricsSources,
        end: PrimitiveDateTime,
        range_seconds: u32,
        granularity: MetricGranularity,
    ) -> MetricsResult<(u32, Vec<MetricSeries>)> {
        match self {
            Self::GrafanaCloudwatch(query) => {
                query
                    .read_series_in_range(metrics, end, range_seconds, granularity)
                    .await
            }
            Self::GrafanaLoki(query) => {
                query
                    .read_series_in_range(metrics, end, range_seconds, granularity)
                    .await
            }
        }
    }

    fn validate(&self) -> AlertRulesResult<()> {
        match self {
            Self::GrafanaCloudwatch(query) => query.validate(),
            Self::GrafanaLoki(query) => query.validate(),
        }
    }
}
