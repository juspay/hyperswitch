pub mod alert_action;

use std::collections::BTreeMap;

use common_utils::date_time;
use diesel_models::observability::alert_rules::AlertRuleUpdate;
use error_stack::ResultExt;
use futures::future::join_all;
use router_env::logger;

use crate::{
    db::{alert_occurrence::AlertOccurrenceInterface, alert_rules::AlertRulesInterface},
    domain::metrics::{
        implementations::{query::AlertQueryExt, rule_config::AlertRuleConfigExt},
        Verdict,
    },
    domain_models::{
        alert_occurrence::AlertOccurrence, alert_rules::StoredAlertRule, behaviour::Conversion,
    },
    errors::metrics::{MetricsError, MetricsResponse},
    routes::AppState,
    services::metrics::MetricsSources,
    types::ApplicationResponse,
};

pub async fn run_due_alert_rules(state: AppState) -> MetricsResponse<()> {
    let now = date_time::now();
    let metrics = MetricsSources::from_settings(&state);
    let due = state
        .store
        .list_due_alert_rules(now)
        .await
        .change_context(MetricsError::RulesUnavailable)
        .attach_printable("Failed to list due alert rules")?;
    let rules: Vec<StoredAlertRule> = due.into_iter().map(StoredAlertRule::convert_back).collect();

    join_all(rules.iter().map(|rule| async {
        let rescheduled = state
            .store
            .update_alert_rule_by_id(
                rule.id.clone(),
                AlertRuleUpdate::ScheduleUpdate {
                    next_run_at: rule.next_run_after(now),
                },
            )
            .await;
        if let Err(failure) = rescheduled {
            logger::error!(tag = "metrics_rule_not_rescheduled", rule_id = %rule.id, ?failure);
        }
        let actions = alert_action::list_active_actions(&state, &rule.id)
            .await
            .unwrap_or_else(|failure| {
                logger::error!(tag = "metrics_rule_actions_unavailable", rule_id = %rule.id, ?failure);
                Vec::new()
            });
        let readings = rule.config.query.measure(&metrics, now).await;
        let verdicts = rule.config.judge(readings);
        for verdict in verdicts {
            match verdict {
                Ok(Verdict::Breach(breach)) => {
                    let occurrence = AlertOccurrence::from_breach(rule, &breach, now);
                    let labels = occurrence.construct_labels(&breach.labels);
                    let label_values: BTreeMap<String, String> = labels
                        .iter()
                        .map(|label| (label.key.clone(), label.value.clone()))
                        .collect();
                    let recorded = state
                        .store
                        .insert_alert_occurrence_with_labels(occurrence.construct_new(), labels)
                        .await;
                    match recorded {
                        Ok(recorded) => {
                            alert_action::apply_alert_actions(
                                &state,
                                rule,
                                &actions,
                                &AlertOccurrence::convert_back(recorded),
                                &label_values,
                                now,
                            )
                            .await
                        }
                        Err(failure) => {
                            logger::error!(tag = "metrics_occurrence_not_recorded", rule_id = %rule.id, ?failure);
                        }
                    }
                }
                Ok(Verdict::NoData { labels }) => {
                    logger::info!(tag = "metrics_rule_no_data", rule_id = %rule.id, ?labels);
                }
                Err(failure) => {
                    logger::error!(tag = "metrics_rule_failed", rule_id = %rule.id, ?failure);
                }
            }
        }
    }))
    .await;

    Ok(ApplicationResponse::StatusOk)
}
