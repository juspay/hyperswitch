use std::collections::HashMap;

use common_enums::observability::alert_rules::MetricSource;
use hyperswitch_masking::PeekInterface;
use serde::Deserialize;

use crate::{errors::ConfigurationError, services::metrics::grafana::GrafanaConfig};

#[derive(Debug, Deserialize, Clone, Default)]
#[serde(default, deny_unknown_fields)]
pub struct MetricsSettings {
    pub grafana: GrafanaConfig,
    pub datasources: HashMap<MetricSource, DatasourceSettings>,
}

#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct DatasourceSettings {
    pub uid: String,
}

impl MetricsSettings {
    pub fn validate(&self) -> Result<(), ConfigurationError> {
        if !self.datasources.is_empty() {
            self.validate_grafana()?;
        }
        self.validate_datasources()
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
        let has_invalid_ui_url = self
            .grafana
            .ui_url
            .as_ref()
            .is_some_and(|url| !matches!(url.scheme(), "http" | "https"));
        if has_invalid_ui_url {
            return Err(ConfigurationError::ConfigParsingError(
                "metrics grafana ui_url must be a valid http or https URL".into(),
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
}
