use std::{collections::BTreeMap, iter};

use common_types::observability::alert_rules::GrafanaLokiQuery;
use error_stack::report;
use time::{Duration, PrimitiveDateTime};

use super::AlertQueryExt;
use crate::{
    domain::metrics::{
        EvaluationWindow, MetricPoint, MetricSeries, Readings, MAX_END_OFFSET_SECONDS,
    },
    errors::{
        alert_rules::{AlertRulesError, AlertRulesResult},
        metrics::MetricsResult,
    },
    services::metrics::MetricsSources,
};

impl AlertQueryExt for GrafanaLokiQuery {
    async fn measure(&self, metrics: &MetricsSources, now: PrimitiveDateTime) -> Readings {
        let window = EvaluationWindow::new(now, self.period, self.end_offset_seconds, self.period)?;
        let series = self.read_series(metrics, &window).await?;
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
        let series = metrics.grafana_loki_series(self, window).await?;
        // A range query also answers for the step at the window's start, which covers the period
        // before the window.
        let instances: Vec<MetricSeries> = series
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
            .collect();
        let instances = if instances.is_empty() {
            vec![MetricSeries {
                points: Vec::new(),
                labels: BTreeMap::new(),
            }]
        } else {
            instances
        };
        let period = Duration::seconds(i64::from(self.period));
        let period_starts: Vec<PrimitiveDateTime> =
            iter::successors(Some(window.latest_period_start), |start| {
                start.checked_sub(period)
            })
            .take_while(|start| *start >= window.range.from)
            .collect();
        // Loki returns nothing for a period in which no log line matched, which is a count of zero.
        Ok(instances
            .into_iter()
            .map(|instance| MetricSeries {
                points: period_starts
                    .iter()
                    .map(|start| (*start, 0.0))
                    .chain(
                        instance
                            .points
                            .into_iter()
                            .map(|point| (point.timestamp, point.value)),
                    )
                    .collect::<BTreeMap<_, _>>()
                    .into_iter()
                    .map(|(timestamp, value)| MetricPoint { timestamp, value })
                    .collect(),
                labels: instance.labels,
            })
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
