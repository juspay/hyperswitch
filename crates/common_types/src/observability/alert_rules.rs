use std::collections::BTreeMap;

use common_enums::observability::alert_rules::{
    CloudwatchStatistic, ComparisonOperator, MetricSource, Severity, SimpleLabel,
};
use serde::{Deserialize, Serialize};

const DEFAULT_CLOUDWATCH_END_OFFSET_SECONDS: u32 = 120;
const DEFAULT_LOKI_END_OFFSET_SECONDS: u32 = 0;

fn default_cloudwatch_end_offset_seconds() -> u32 {
    DEFAULT_CLOUDWATCH_END_OFFSET_SECONDS
}

fn default_loki_end_offset_seconds() -> u32 {
    DEFAULT_LOKI_END_OFFSET_SECONDS
}

/// An alert rule's configuration as stored, tagged with the version of its shape.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "diesel", derive(diesel::AsExpression, diesel::FromSqlRow))]
#[cfg_attr(feature = "diesel", diesel(sql_type = diesel::sql_types::Jsonb))]
#[serde(tag = "version", rename_all = "snake_case")]
pub enum AlertConfiguration {
    /// The first shape.
    V1(AlertRuleConfig),
}

/// What an alert rule asks, how often, and the limits its answer is held to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlertRuleConfig {
    /// Seconds between evaluations.
    pub interval_seconds: u32,
    /// Metric the rule reads.
    pub query: AlertQuery,
    /// Limits the metric is held to.
    pub thresholds: AlertThresholds,
    /// What the rule concludes when the judged period has no data.
    #[serde(default)]
    pub no_data_state: NoDataState,
    /// Labels inferred for each occurrence. Left out when empty, so a rule without labels is
    /// stored as it was before labels existed.
    #[serde(default, skip_serializing_if = "OccurrenceLabels::is_empty")]
    pub occurrence_labels: OccurrenceLabels,
}

/// Labels inferred for each occurrence of a rule.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OccurrenceLabels {
    /// Labels inferred from the rule and its evaluation alone, each listed at most once.
    #[serde(default)]
    pub simple: Vec<SimpleLabel>,
}

impl OccurrenceLabels {
    /// Returns whether the rule asks for no labels.
    pub fn is_empty(&self) -> bool {
        self.simple.is_empty()
    }
}

/// What a rule concludes when the judged period has no data.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum NoDataState {
    /// Reports the absence without raising an alert.
    #[default]
    NoData,
    /// Raises an alert at the given severity.
    Alerting {
        /// Severity of the alert raised.
        severity: Severity,
    },
    /// Treats the absence as healthy.
    Ok,
    /// Judges the newest sample that exists in the lookback.
    KeepLast,
}

/// Metric an alert rule reads, by the datasource that serves it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "datasource", rename_all = "snake_case")]
pub enum AlertQuery {
    /// A CloudWatch metric read through Grafana.
    GrafanaCloudwatch(GrafanaCloudwatchQuery),
    /// A Loki log query read through Grafana.
    GrafanaLoki(GrafanaLokiQuery),
}

impl AlertQuery {
    /// Returns the datasource that serves this query.
    pub fn metric_source(&self) -> MetricSource {
        match self {
            Self::GrafanaCloudwatch(_) => MetricSource::GrafanaCloudwatch,
            Self::GrafanaLoki(_) => MetricSource::GrafanaLoki,
        }
    }

    /// Returns the region the query reads from.
    pub fn region(&self) -> &str {
        match self {
            Self::GrafanaCloudwatch(query) => &query.region,
            Self::GrafanaLoki(query) => &query.region,
        }
    }
}

/// A CloudWatch metric read through Grafana.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GrafanaCloudwatchQuery {
    /// AWS region the metric is in.
    pub region: String,
    /// CloudWatch namespace of the metric.
    pub namespace: String,
    /// Name of the metric.
    pub metric_name: String,
    /// Dimensions that select one series of the metric.
    #[serde(default)]
    pub dimensions: BTreeMap<String, String>,
    /// Statistic taken over each period.
    pub statistic: CloudwatchStatistic,
    /// Length of one sample, in seconds.
    pub period: u32,
    /// How long ago the judged period must have ended, in seconds.
    #[serde(default = "default_cloudwatch_end_offset_seconds")]
    pub end_offset_seconds: u32,
}

/// A Loki log query read through Grafana.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GrafanaLokiQuery {
    /// Region the logs belong to.
    pub region: String,
    /// LogQL expression that yields a number per label set.
    pub expr: String,
    /// Length of one sample, in seconds.
    pub period: u32,
    /// How long ago the judged period must have ended, in seconds.
    #[serde(default = "default_loki_end_offset_seconds")]
    pub end_offset_seconds: u32,
    /// Fixed details shown with the rule's alerts.
    #[serde(default)]
    pub context: BTreeMap<String, String>,
}

/// Limits a metric is held to, one per severity.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlertThresholds {
    /// Limit for each severity, most severe first.
    pub severities: BTreeMap<Severity, SeverityThreshold>,
}

/// Limit a metric is held to at one severity.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeverityThreshold {
    /// Value the metric is compared with.
    pub threshold: f64,
    /// Comparison that counts as a breach.
    pub comparison_operator: ComparisonOperator,
    /// What a breach of this limit means.
    pub description: String,
}

#[cfg(feature = "diesel")]
common_utils::impl_to_sql_from_sql_json!(AlertConfiguration);
