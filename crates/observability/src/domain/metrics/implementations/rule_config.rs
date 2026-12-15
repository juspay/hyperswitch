use common_types::observability::alert_rules::{AlertRuleConfig, NoDataState};
use error_stack::report;

use super::{query::AlertQueryExt, thresholds::AlertThresholdsExt};
use crate::{
    domain::metrics::{Breach, Readings, Verdict},
    errors::{
        alert_rules::{AlertRulesError, AlertRulesResult},
        metrics::MetricsResult,
    },
    settings::metrics::MetricsSettings,
};

pub trait AlertRuleConfigExt {
    fn judge(&self, readings: Readings) -> Vec<MetricsResult<Verdict>>;

    fn validate(&self, settings: &MetricsSettings) -> AlertRulesResult<()>;
}

impl AlertRuleConfigExt for AlertRuleConfig {
    fn judge(&self, readings: Readings) -> Vec<MetricsResult<Verdict>> {
        let readings = match readings {
            Ok(readings) => readings,
            Err(rule_failure) => return vec![Err(rule_failure)],
        };
        readings
            .into_iter()
            .filter_map(|reading| {
                let reading = match reading {
                    Ok(reading) => reading,
                    Err(instance_failure) => return Some(Err(instance_failure)),
                };
                let labels = reading.labels;
                let verdict = match (reading.latest, &self.no_data_state) {
                    (Some(point), _) => {
                        self.thresholds.breach(&point, &labels).map(Verdict::Breach)
                    }
                    (None, NoDataState::NoData) => Some(Verdict::NoData { labels }),
                    (None, NoDataState::Alerting { severity }) => {
                        Some(Verdict::Breach(Breach::of_missing_data(*severity, labels)))
                    }
                    (None, NoDataState::Ok) => None,
                    (None, NoDataState::KeepLast) => match reading.last_known {
                        Some(point) => self.thresholds.breach(&point, &labels).map(Verdict::Breach),
                        None => Some(Verdict::NoData { labels }),
                    },
                };
                verdict.map(|verdict| match verdict {
                    Verdict::Breach(breach) => Ok(Verdict::Breach(Breach {
                        points: reading.points,
                        ..breach
                    })),
                    Verdict::NoData { labels } => Ok(Verdict::NoData { labels }),
                })
            })
            .collect()
    }

    fn validate(&self, settings: &MetricsSettings) -> AlertRulesResult<()> {
        let metric_source = self.query.metric_source();
        if !settings.datasources.contains_key(&metric_source) {
            return Err(report!(AlertRulesError::DatasourceNotConfigured {
                metric_source
            }));
        }
        if self.interval_seconds == 0 {
            return Err(report!(AlertRulesError::InvalidInterval));
        }
        self.query.validate()?;
        self.thresholds.validate()
    }
}
