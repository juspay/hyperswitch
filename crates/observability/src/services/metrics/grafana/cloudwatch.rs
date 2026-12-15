use std::collections::BTreeMap;

use common_enums::observability::alert_rules::CloudwatchStatistic;
use common_types::observability::alert_rules::GrafanaCloudwatchQuery;
use serde::Serialize;
use url::Url;

use super::{Datasource, GrafanaClient, QUERY_REF_ID};
use crate::{
    domain::metrics::{MetricRange, MetricSeries},
    errors::metrics::MetricsResult,
};

const DATASOURCE_KIND: &str = "cloudwatch";
const QUERY_MODE_METRICS: &str = "Metrics";
const METRIC_QUERY_TYPE_SEARCH: u8 = 0;
const METRIC_EDITOR_MODE_BUILDER: u8 = 0;

impl GrafanaClient {
    pub async fn cloudwatch_series(
        &self,
        datasource_uid: &str,
        query: &GrafanaCloudwatchQuery,
        range: MetricRange,
    ) -> MetricsResult<Vec<MetricSeries>> {
        self.query(CloudwatchQuery::new(datasource_uid, query), range)
            .await
    }

    pub fn cloudwatch_explore_url(
        &self,
        datasource_uid: &str,
        query: &GrafanaCloudwatchQuery,
        range: MetricRange,
    ) -> Option<Url> {
        self.explore_url(
            datasource_uid,
            CloudwatchQuery::new(datasource_uid, query),
            range,
        )
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CloudwatchQuery {
    ref_id: &'static str,
    datasource: Datasource,
    query_mode: &'static str,
    metric_query_type: u8,
    metric_editor_mode: u8,
    region: String,
    namespace: String,
    metric_name: String,
    dimensions: BTreeMap<String, Vec<String>>,
    statistic: CloudwatchStatistic,
    period: String,
    match_exact: bool,
}

impl CloudwatchQuery {
    fn new(datasource_uid: &str, query: &GrafanaCloudwatchQuery) -> Self {
        Self {
            ref_id: QUERY_REF_ID,
            datasource: Datasource {
                kind: DATASOURCE_KIND,
                uid: datasource_uid.to_owned(),
            },
            query_mode: QUERY_MODE_METRICS,
            metric_query_type: METRIC_QUERY_TYPE_SEARCH,
            metric_editor_mode: METRIC_EDITOR_MODE_BUILDER,
            region: query.region.clone(),
            namespace: query.namespace.clone(),
            metric_name: query.metric_name.clone(),
            dimensions: query
                .dimensions
                .iter()
                .map(|(name, value)| (name.clone(), vec![value.clone()]))
                .collect(),
            statistic: query.statistic,
            period: query.period.to_string(),
            match_exact: true,
        }
    }
}
