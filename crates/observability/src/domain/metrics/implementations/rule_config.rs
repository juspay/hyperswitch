use common_types::observability::alert_rules::{AlertRuleConfig, NoDataState};

use super::thresholds::AlertThresholdsExt;
use crate::{
    domain::metrics::{Breach, Readings, Verdict},
    errors::metrics::MetricsResult,
};

pub trait AlertRuleConfigExt {
    fn judge(&self, readings: Readings) -> Vec<MetricsResult<Verdict>>;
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
                verdict.map(Ok)
            })
            .collect()
    }
}
