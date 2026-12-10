use std::collections::BTreeMap;

use api_models::observability::metrics::{AlertOccurrence, EvaluationOutcome};
use common_enums::observability::alert_rules::{Severity, SimpleLabel};
use router_env::logger;
use time::{PrimitiveDateTime, UtcOffset};

use crate::{
    domain::metrics::{AlertRule, Verdict},
    errors::metrics::MetricsResult,
};

/// India Standard Time, the zone of the `date` and `week` labels.
const IST: UtcOffset = time::macros::offset!(+5:30);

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
                    labels: occurrence_labels(rule, breach.severity, now),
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

/// The simple labels the rule asks for, inferred for one occurrence at `severity`, evaluated at
/// `now`.
fn occurrence_labels(
    rule: &AlertRule,
    severity: Severity,
    now: PrimitiveDateTime,
) -> BTreeMap<String, String> {
    let ist = now.assume_utc().to_offset(IST);
    rule.config
        .occurrence_labels
        .simple
        .iter()
        .map(|label| {
            let value = match label {
                SimpleLabel::Severity => severity.to_string(),
                SimpleLabel::Date => ist.date().to_string(),
                SimpleLabel::Week => {
                    let (year, week, _) = ist.to_iso_week_date();
                    format!("{year}-W{week:02}")
                }
                SimpleLabel::Region => rule.config.query.region().to_owned(),
                SimpleLabel::Datasource => rule.config.query.metric_source().to_string(),
            };
            (label.to_string(), value)
        })
        .collect()
}
