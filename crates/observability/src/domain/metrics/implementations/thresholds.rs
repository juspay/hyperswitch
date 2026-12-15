use std::collections::BTreeMap;

use common_enums::observability::alert_rules::{ComparisonOperator, OccurrenceReason};
use common_types::observability::alert_rules::AlertThresholds;
use error_stack::report;

use crate::{
    domain::metrics::{Breach, MetricPoint},
    errors::alert_rules::{AlertRulesError, AlertRulesResult},
};

pub trait AlertThresholdsExt {
    fn breach(&self, point: &MetricPoint, labels: &BTreeMap<String, String>) -> Option<Breach>;

    fn validate(&self) -> AlertRulesResult<()>;
}

impl AlertThresholdsExt for AlertThresholds {
    fn breach(&self, point: &MetricPoint, labels: &BTreeMap<String, String>) -> Option<Breach> {
        self.severities
            .iter()
            .find(|(_, limit)| {
                limit
                    .comparison_operator
                    .is_breached_by(point.value, limit.threshold)
            })
            .map(|(severity, limit)| Breach {
                severity: *severity,
                reason: OccurrenceReason::ThresholdBreached,
                current: Some(point.value),
                threshold: Some(limit.threshold),
                description: limit.description.clone(),
                labels: labels.clone(),
                points: Vec::new(),
            })
    }

    fn validate(&self) -> AlertRulesResult<()> {
        if self.severities.is_empty() {
            return Err(report!(AlertRulesError::NoSeverities));
        }
        let non_finite = self
            .severities
            .iter()
            .find(|(_, limit)| !limit.threshold.is_finite());
        match non_finite {
            Some((severity, _)) => Err(report!(AlertRulesError::NonFiniteThreshold {
                severity: *severity
            })),
            None => Ok(()),
        }
    }
}

trait ComparisonOperatorExt {
    fn is_breached_by(&self, value: f64, threshold: f64) -> bool;
}

impl ComparisonOperatorExt for ComparisonOperator {
    fn is_breached_by(&self, value: f64, threshold: f64) -> bool {
        match self {
            Self::GreaterThanThreshold => value > threshold,
            Self::GreaterThanOrEqualToThreshold => value >= threshold,
            Self::LessThanThreshold => value < threshold,
            Self::LessThanOrEqualToThreshold => value <= threshold,
        }
    }
}
