pub mod grafana;

use std::collections::HashMap;

use common_enums::observability::alert_rules::MetricSource;
use common_types::observability::alert_rules::{
    GrafanaCloudwatchQuery, GrafanaLokiQuery, GrafanaVictoriaMetricsQuery,
};
use error_stack::report;

use self::grafana::GrafanaClient;
use crate::{
    domain::metrics::{EvaluationWindow, MetricSeries},
    errors::metrics::{MetricsError, MetricsResult},
    routes::AppState,
    settings::metrics::DatasourceSettings,
};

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

    pub async fn grafana_victoria_metrics_series(
        &self,
        query: &GrafanaVictoriaMetricsQuery,
        window: &EvaluationWindow,
    ) -> MetricsResult<Vec<MetricSeries>> {
        let datasource = self.datasource(MetricSource::GrafanaVictoriaMetrics)?;
        self.grafana
            .victoria_metrics_series(&datasource.uid, query, window.range)
            .await
    }

    fn datasource(&self, source: MetricSource) -> MetricsResult<&DatasourceSettings> {
        self.datasources.get(&source).ok_or_else(|| {
            report!(MetricsError::DatasourceNotConfigured)
                .attach_printable(format!("metric source `{source}`"))
        })
    }
}
