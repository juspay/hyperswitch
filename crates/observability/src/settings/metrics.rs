use std::collections::{HashMap, HashSet};

use common_enums::observability::alert_rules::MetricSource;
use hyperswitch_masking::PeekInterface;
use serde::Deserialize;

use crate::{
    domain::metrics::AlertRule, errors::ConfigurationError,
    services::metrics::grafana::GrafanaConfig,
};

#[derive(Debug, Deserialize, Clone, Default)]
#[serde(default, deny_unknown_fields)]
pub struct MetricsSettings {
    pub grafana: GrafanaConfig,
    pub datasources: HashMap<MetricSource, DatasourceSettings>,
    #[serde(deserialize_with = "common_utils::custom_serde::json_string::deserialize")]
    pub rules: Vec<AlertRule>,
}

#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct DatasourceSettings {
    pub uid: String,
}

impl MetricsSettings {
    pub fn rules_for(&self, source: MetricSource) -> impl Iterator<Item = &AlertRule> {
        self.rules
            .iter()
            .filter(move |rule| rule.config.query.metric_source() == source)
    }

    pub fn validate(&self) -> Result<(), ConfigurationError> {
        if !self.rules.is_empty() {
            self.validate_grafana()?;
        }
        self.validate_datasources()?;
        self.validate_rule_ids()
    }

    fn validate_grafana(&self) -> Result<(), ConfigurationError> {
        let has_http_base_url = self
            .grafana
            .base_url
            .as_ref()
            .is_some_and(|url| matches!(url.scheme(), "http" | "https"));
        if !has_http_base_url {
            return Err(ConfigurationError::ConfigParsingError(
                "metrics grafana base_url must be a valid http or https URL".into(),
            ));
        }
        if self.grafana.api_token.peek().trim().is_empty() {
            return Err(ConfigurationError::ConfigParsingError(
                "metrics grafana api_token must not be empty".into(),
            ));
        }
        Ok(())
    }

    fn validate_datasources(&self) -> Result<(), ConfigurationError> {
        let blank_uid = self
            .datasources
            .iter()
            .find(|(_, datasource)| datasource.uid.trim().is_empty());
        match blank_uid {
            Some((source, _)) => Err(ConfigurationError::ConfigParsingError(format!(
                "metrics datasource `{source}` must have a uid"
            ))),
            None => Ok(()),
        }
    }

    fn validate_rule_ids(&self) -> Result<(), ConfigurationError> {
        let has_blank_id = self.rules.iter().any(|rule| rule.id.trim().is_empty());
        if has_blank_id {
            return Err(ConfigurationError::ConfigParsingError(
                "metrics rule id must not be empty".into(),
            ));
        }
        let distinct_ids: HashSet<&str> = self.rules.iter().map(|rule| rule.id.as_str()).collect();
        if distinct_ids.len() != self.rules.len() {
            return Err(ConfigurationError::ConfigParsingError(
                "metrics rule ids must be unique".into(),
            ));
        }
        Ok(())
    }
}
