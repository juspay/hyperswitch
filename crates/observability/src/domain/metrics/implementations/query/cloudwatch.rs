use std::collections::BTreeMap;

use common_types::observability::alert_rules::GrafanaCloudwatchQuery;
use error_stack::report;
use time::PrimitiveDateTime;

use super::AlertQueryExt;
use crate::{
    domain::metrics::{EvaluationWindow, Reading, Readings, MAX_END_OFFSET_SECONDS, SHOWN_POINTS},
    errors::{
        alert_rules::{AlertRulesError, AlertRulesResult},
        metrics::MetricsError,
    },
    services::metrics::MetricsSources,
};

const LOOKBACK_SECONDS: u32 = 300;

impl AlertQueryExt for GrafanaCloudwatchQuery {
    async fn measure(&self, metrics: &MetricsSources, now: PrimitiveDateTime) -> Readings {
        let lookback_seconds = LOOKBACK_SECONDS.max(self.period);
        let window =
            EvaluationWindow::new(now, self.period, self.end_offset_seconds, lookback_seconds)?;
        // Reads far enough back to show earlier points; the rule is still judged on `window`.
        let shown_window = EvaluationWindow::new(
            now,
            self.period,
            self.end_offset_seconds,
            lookback_seconds.max(self.period.saturating_mul(u32::from(SHOWN_POINTS))),
        )?;
        let series = metrics
            .grafana_cloudwatch_series(self, &shown_window)
            .await?;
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
                points: Vec::new(),
            })]);
        }
        Ok(series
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
