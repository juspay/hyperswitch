pub mod grafana;

use std::collections::HashMap;

use common_enums::observability::alert_rules::MetricSource;
use common_types::observability::alert_rules::{
    AlertQuery, GrafanaCloudwatchQuery, GrafanaLokiQuery,
};
use error_stack::report;
use time::PrimitiveDateTime;
use url::Url;

use self::grafana::GrafanaClient;
use crate::{
    domain::metrics::{EvaluationWindow, MetricSeries},
    errors::metrics::{MetricsError, MetricsResult},
    routes::AppState,
    settings::metrics::DatasourceSettings,
};

const CLOUDWATCH_EXPLORE_LOOKBACK_SECONDS: u32 = 3600;

#[derive(Debug, Clone)]
pub struct MetricsSources {
    grafana: GrafanaClient,
    datasources: HashMap<MetricSource, DatasourceSettings>,
}

impl MetricsSources {
    pub fn from_settings(state: &AppState) -> Self {
        let settings = state.conf.metrics.get_inner();
        Self {
            grafana: GrafanaClient::new(settings.grafana.clone(), state.conf.proxy.clone()),
            datasources: settings.datasources.clone(),
        }
    }

    pub async fn grafana_cloudwatch_series(
        &self,
        query: &GrafanaCloudwatchQuery,
        window: &EvaluationWindow,
    ) -> MetricsResult<Vec<MetricSeries>> {
        let datasource = self.datasource(MetricSource::GrafanaCloudwatch)?;
        self.grafana
            .cloudwatch_series(&datasource.uid, query, window.range)
            .await
    }

    pub async fn grafana_loki_series(
        &self,
        query: &GrafanaLokiQuery,
        window: &EvaluationWindow,
    ) -> MetricsResult<Vec<MetricSeries>> {
        let datasource = self.datasource(MetricSource::GrafanaLoki)?;
        self.grafana
            .loki_series(&datasource.uid, query, window.range)
            .await
    }

    pub fn explore_url(&self, query: &AlertQuery, now: PrimitiveDateTime) -> Option<Url> {
        let datasource = self.datasource(query.metric_source()).ok()?;
        match query {
            AlertQuery::GrafanaCloudwatch(query) => {
                let lookback_seconds = CLOUDWATCH_EXPLORE_LOOKBACK_SECONDS.max(query.period);
                let window = EvaluationWindow::new(
                    now,
                    query.period,
                    query.end_offset_seconds,
                    lookback_seconds,
                )
                .ok()?;
                self.grafana
                    .cloudwatch_explore_url(&datasource.uid, query, window.range)
            }
            AlertQuery::GrafanaLoki(query) => {
                let window = EvaluationWindow::new(
                    now,
                    query.period,
                    query.end_offset_seconds,
                    query.period,
                )
                .ok()?;
                self.grafana
                    .loki_explore_url(&datasource.uid, query, window.range)
            }
        }
    }

    fn datasource(&self, source: MetricSource) -> MetricsResult<&DatasourceSettings> {
        self.datasources.get(&source).ok_or_else(|| {
            report!(MetricsError::DatasourceNotConfigured)
                .attach_printable(format!("metric source `{source}`"))
        })
    }
}
