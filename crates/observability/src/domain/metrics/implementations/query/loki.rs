use std::collections::BTreeMap;

use common_types::observability::alert_rules::GrafanaLokiQuery;
use error_stack::report;
use time::PrimitiveDateTime;

use super::AlertQueryExt;
use crate::{
    domain::metrics::{
        EvaluationWindow, MetricPoint, MetricSeries, Reading, Readings, MAX_END_OFFSET_SECONDS,
    },
    errors::alert_rules::{AlertRulesError, AlertRulesResult},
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
                points: Vec::new(),
            })]);
        }
        Ok(instances
            .iter()
            .map(|instance| window.read(instance))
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
