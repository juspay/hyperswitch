use std::collections::BTreeMap;

use common_types::observability::alert_rules::GrafanaLokiQuery;
use time::PrimitiveDateTime;

use super::AlertQueryExt;
use crate::{
    domain::metrics::{EvaluationWindow, MetricPoint, MetricSeries, Reading, Readings},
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
}
