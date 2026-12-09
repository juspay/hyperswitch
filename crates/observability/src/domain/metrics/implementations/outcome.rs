use api_models::observability::metrics::{AlertOccurrence, EvaluationOutcome};
use router_env::logger;
use time::PrimitiveDateTime;

use crate::{
    domain::metrics::{AlertRule, Verdict},
    errors::metrics::MetricsResult,
};

pub trait EvaluationOutcomeExt: Sized {
    fn from_verdicts(
        rule: &AlertRule,
        verdicts: Vec<MetricsResult<Verdict>>,
        now: PrimitiveDateTime,
    ) -> Vec<Self>;
}

impl EvaluationOutcomeExt for EvaluationOutcome {
    fn from_verdicts(
        rule: &AlertRule,
        verdicts: Vec<MetricsResult<Verdict>>,
        now: PrimitiveDateTime,
    ) -> Vec<Self> {
        verdicts
            .into_iter()
            .map(|verdict| match verdict {
                Ok(Verdict::Breach(breach)) => Self::Occurrence(AlertOccurrence {
                    rule_id: rule.id.clone(),
                    severity: breach.severity,
                    reason: breach.reason,
                    current: breach.current,
                    threshold: breach.threshold,
                    description: breach.description,
                    labels: breach.labels,
                    occurred_at: now,
                }),
                Ok(Verdict::NoData { labels }) => Self::NoData { labels },
                Err(failure) => {
                    logger::error!(tag = "metrics_rule_failed", rule_id = %rule.id, ?failure);
                    Self::Failure {
                        error: failure.current_context().to_string(),
                    }
                }
            })
            .collect()
    }
}
