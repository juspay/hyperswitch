use std::collections::BTreeMap;

use common_enums::observability::alert_rules::{ComparisonOperator, OccurrenceReason};
use common_types::observability::alert_rules::AlertThresholds;

use crate::domain::metrics::{Breach, MetricPoint};

pub trait AlertThresholdsExt {
    fn breach(&self, point: &MetricPoint, labels: &BTreeMap<String, String>) -> Option<Breach>;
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
            })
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
