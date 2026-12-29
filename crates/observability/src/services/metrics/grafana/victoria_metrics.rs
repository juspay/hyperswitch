use common_types::observability::alert_rules::GrafanaVictoriaMetricsQuery;
use serde::Serialize;
use time::Duration;

use super::{Datasource, GrafanaClient, QUERY_REF_ID};
use crate::{
    domain::metrics::{MetricRange, MetricSeries},
    domain_models::alert_rules::MAX_DATAPOINTS_PER_SERIES,
    errors::metrics::MetricsResult,
};

// Grafana reads VictoriaMetrics through its Prometheus datasource type, since VictoriaMetrics answers
// the Prometheus query API.
const DATASOURCE_KIND: &str = "prometheus";
const MILLISECONDS_PER_SECOND: u64 = 1000;

impl GrafanaClient {
    pub async fn victoria_metrics_series(
        &self,
        datasource_uid: &str,
        query: &GrafanaVictoriaMetricsQuery,
        range: MetricRange,
    ) -> MetricsResult<Vec<MetricSeries>> {
        let period = Duration::seconds(i64::from(query.period));
        let series = self
            .query(VictoriaMetricsQuery::new(datasource_uid, query), range)
            .await?;
        // Each sample is the expression evaluated at the end of the period it covers, and the
        // evaluation window holds period starts.
        series
            .into_iter()
            .map(|series| series.shifted_back_by(period))
            .collect()
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct VictoriaMetricsQuery {
    ref_id: &'static str,
    datasource: Datasource,
    expr: String,
    range: bool,
    instant: bool,
    // The smallest step Grafana may use.
    interval: String,
    interval_ms: u64,
    // Grafana widens the step to fit at most this many points, 100 when it is left out.
    max_data_points: u32,
}

impl VictoriaMetricsQuery {
    fn new(datasource_uid: &str, query: &GrafanaVictoriaMetricsQuery) -> Self {
        Self {
            ref_id: QUERY_REF_ID,
            datasource: Datasource {
                kind: DATASOURCE_KIND,
                uid: datasource_uid.to_owned(),
            },
            expr: query.expr.clone(),
            range: true,
            instant: false,
            interval: format!("{}s", query.period),
            interval_ms: u64::from(query.period) * MILLISECONDS_PER_SECOND,
            max_data_points: MAX_DATAPOINTS_PER_SERIES,
        }
    }
}
