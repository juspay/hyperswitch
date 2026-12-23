use std::{collections::BTreeMap, iter};

use common_enums::observability::alert_rules::MetricGranularity;
use common_types::observability::alert_rules::GrafanaLokiQuery;
use error_stack::report;
use time::{Duration, PrimitiveDateTime};

use super::AlertQueryExt;
use crate::{
    domain::metrics::{
        EvaluationWindow, MetricPoint, MetricSeries, Reading, Readings, MAX_END_OFFSET_SECONDS,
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
        let series = metrics.grafana_loki_series(self, &window).await?;
        let instances: Vec<MetricSeries> = series
            .into_iter()
            .filter(|series| !series.points.is_empty())
            .collect();
        if instances.is_empty() {
            // Loki returns nothing when no log line matched, which is a count of zero.
            let no_matches = MetricPoint {
                timestamp: window.latest_period_start,
                value: 0.0,
            };
            return Ok(vec![Ok(Reading {
                labels: BTreeMap::new(),
                latest: Some(no_matches.clone()),
                last_known: Some(no_matches),
            })]);
        }
        Ok(instances
            .iter()
            .map(|instance| window.read(instance))
            .collect())
    }

    // A Loki expr fixes its own range, so a coarser step would not widen what each point counts.
    fn datapoints_period_seconds(&self, _granularity: MetricGranularity) -> u32 {
        self.period
    }

    async fn read_series_in_range(
        &self,
        metrics: &MetricsSources,
        end: PrimitiveDateTime,
        range_seconds: u32,
        period_seconds: u32,
    ) -> MetricsResult<Vec<MetricSeries>> {
        let window = EvaluationWindow::new(end, period_seconds, 0, range_seconds)?;
        let series = metrics.grafana_loki_range_series(self, &window).await?;
        let instances: Vec<MetricSeries> = series
            .into_iter()
            .filter(|series| !series.points.is_empty())
            .collect();
        let instances = if instances.is_empty() {
            vec![MetricSeries {
                points: Vec::new(),
                labels: BTreeMap::new(),
            }]
        } else {
            instances
        };
        let period = Duration::seconds(i64::from(period_seconds));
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
        Ok(())
    }
}
