use std::collections::BTreeMap;

use common_types::observability::alert_rules::GrafanaCloudwatchQuery;
use error_stack::report;
use time::PrimitiveDateTime;

use super::AlertQueryExt;
use crate::{
    domain::metrics::{EvaluationWindow, MetricSeries, Reading, Readings, MAX_END_OFFSET_SECONDS},
    errors::{
        alert_rules::{AlertRulesError, AlertRulesResult},
        metrics::{MetricsError, MetricsResult},
    },
    services::metrics::MetricsSources,
};

const LOOKBACK_SECONDS: u32 = 300;

impl AlertQueryExt for GrafanaCloudwatchQuery {
    async fn measure(&self, metrics: &MetricsSources, now: PrimitiveDateTime) -> Readings {
        let lookback_seconds = LOOKBACK_SECONDS.max(self.period);
        let window =
            EvaluationWindow::new(now, self.period, self.end_offset_seconds, lookback_seconds)?;
        let series = self.read_series(metrics, &window).await?;
        if series.len() > 1 {
            return Err(
                report!(MetricsError::UnexpectedResponse).attach_printable(format!(
                    "query returned {} series; expected at most 1",
                    series.len()
                )),
            );
        }
        if series.is_empty() {
            return Ok(vec![Ok(Reading {
                labels: BTreeMap::new(),
                latest: None,
                last_known: None,
            })]);
        }
        Ok(series
            .iter()
            .map(|instance| window.read(instance))
            .collect())
    }

    async fn read_series(
        &self,
        metrics: &MetricsSources,
        window: &EvaluationWindow,
    ) -> MetricsResult<Vec<MetricSeries>> {
        metrics.grafana_cloudwatch_series(self, window).await
    }

    fn validate(&self) -> AlertRulesResult<()> {
        if self.period == 0 {
            return Err(report!(AlertRulesError::InvalidPeriod));
        }
        if self.end_offset_seconds > MAX_END_OFFSET_SECONDS {
            return Err(report!(AlertRulesError::EndOffsetTooLarge));
        }
        Ok(())
    }
}
