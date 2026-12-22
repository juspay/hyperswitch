use common_types::observability::alert_rules::GrafanaLokiQuery;
use serde::Serialize;
use time::Duration;

use super::{Datasource, GrafanaClient, QUERY_REF_ID};
use crate::{
    domain::metrics::{MetricRange, MetricSeries},
    errors::metrics::MetricsResult,
};

const DATASOURCE_KIND: &str = "loki";
const QUERY_TYPE_INSTANT: &str = "instant";
const QUERY_TYPE_RANGE: &str = "range";
const MILLISECONDS_PER_SECOND: u64 = 1000;

impl GrafanaClient {
    pub async fn loki_series(
        &self,
        datasource_uid: &str,
        query: &GrafanaLokiQuery,
        range: MetricRange,
    ) -> MetricsResult<Vec<MetricSeries>> {
        self.loki_series_of_type(datasource_uid, query, range, QUERY_TYPE_INSTANT)
            .await
    }

    pub async fn loki_range_series(
        &self,
        datasource_uid: &str,
        query: &GrafanaLokiQuery,
        range: MetricRange,
    ) -> MetricsResult<Vec<MetricSeries>> {
        self.loki_series_of_type(datasource_uid, query, range, QUERY_TYPE_RANGE)
            .await
    }

    async fn loki_series_of_type(
        &self,
        datasource_uid: &str,
        query: &GrafanaLokiQuery,
        range: MetricRange,
        query_type: &'static str,
    ) -> MetricsResult<Vec<MetricSeries>> {
        let period = Duration::seconds(i64::from(query.period));
        let series = self
            .query(
                LokiQuery {
                    query_type,
                    ..LokiQuery::new(datasource_uid, query)
                },
                range,
            )
            .await?;
        // Loki stamps an instant sample at the end of the period it covers, and the evaluation
        // window holds period starts.
        series
            .into_iter()
            .map(|series| series.shifted_back_by(period))
            .collect()
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct LokiQuery {
    ref_id: &'static str,
    datasource: Datasource,
    expr: String,
    query_type: &'static str,
    interval_ms: u64,
}

impl LokiQuery {
    fn new(datasource_uid: &str, query: &GrafanaLokiQuery) -> Self {
        Self {
            ref_id: QUERY_REF_ID,
            datasource: Datasource {
                kind: DATASOURCE_KIND,
                uid: datasource_uid.to_owned(),
            },
            expr: query.expr.clone(),
            query_type: QUERY_TYPE_INSTANT,
            interval_ms: u64::from(query.period) * MILLISECONDS_PER_SECOND,
        }
    }
}
