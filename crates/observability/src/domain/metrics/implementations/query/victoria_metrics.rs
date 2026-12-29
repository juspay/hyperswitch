use std::collections::BTreeMap;

use common_types::observability::alert_rules::GrafanaVictoriaMetricsQuery;
use error_stack::report;
use time::PrimitiveDateTime;

use super::AlertQueryExt;
use crate::{
    domain::metrics::{EvaluationWindow, MetricSeries, Reading, Readings, MAX_END_OFFSET_SECONDS},
    errors::{
        alert_rules::{AlertRulesError, AlertRulesResult},
        metrics::MetricsResult,
    },
    services::metrics::MetricsSources,
};

impl AlertQueryExt for GrafanaVictoriaMetricsQuery {
    async fn measure(&self, metrics: &MetricsSources, now: PrimitiveDateTime) -> Readings {
        let window = EvaluationWindow::new(now, self.period, self.end_offset_seconds, self.period)?;
        let series = self.read_series(metrics, &window).await?;
        if series.is_empty() {
            // VictoriaMetrics returns nothing when no series matched, which is an absence of data,
            // not a value of zero.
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
        let series = metrics
            .grafana_victoria_metrics_series(self, window)
            .await?;
        // A range query also answers for the step at the window's start, which covers the period
        // before the window.
        Ok(series
            .into_iter()
            .map(|instance| MetricSeries {
                points: instance
                    .points
                    .into_iter()
                    .filter(|point| point.timestamp >= window.range.from)
                    .collect(),
                labels: instance.labels,
            })
            .filter(|instance| !instance.points.is_empty())
            .collect())
    }

    fn validate(&self) -> AlertRulesResult<()> {
        if self.period == 0 {
            return Err(report!(AlertRulesError::InvalidPeriod));
        }
        if self.end_offset_seconds > MAX_END_OFFSET_SECONDS {
            return Err(report!(AlertRulesError::EndOffsetTooLarge));
        }
        if self.expr.contains("$__range") || self.expr.contains("${__range") {
            return Err(report!(AlertRulesError::InvalidQuery(
                "query.expr must not use $__range; use a fixed window such as [5m]".to_owned(),
            )));
        }
        Ok(())
    }
}
