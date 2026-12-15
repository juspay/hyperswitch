use common_utils::date_time;
use diesel_models::observability::alert_rules::AlertRuleUpdate;
use error_stack::ResultExt;
use futures::future::join_all;
use router_env::logger;

use crate::{
    db::{alert_occurrence::AlertOccurrenceInterface, alert_rules::AlertRulesInterface},
    domain::{
        alert_action::apply_alert_actions_to_occurrence,
        metrics::{
            implementations::{query::AlertQueryExt, rule_config::AlertRuleConfigExt},
            Verdict,
        },
    },
    domain_models::{
        alert_label::AlertLabel, alert_occurrence::AlertOccurrence, alert_rules::StoredAlertRule,
        behaviour::Conversion,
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
        let readings = rule.config.query.measure(&metrics, now).await;
        let verdicts = rule.config.judge(readings);
        for verdict in verdicts {
            match verdict {
                Ok(Verdict::Breach(breach)) => {
                    let occurrence = AlertOccurrence::from_breach(rule, &breach, now);
                    let labels = occurrence.construct_labels_with_defaults(breach.labels);
                    let recorded = state
                        .store
                        .insert_alert_occurrence_with_labels(
                            occurrence.construct_new(),
                            labels.into_iter().map(AlertLabel::construct_new).collect(),
                        )
                        .await;
                    match recorded {
                        Ok((occurrence, labels)) => {
                            let occurrence = AlertOccurrence::convert_back(occurrence);
                            let labels: Vec<AlertLabel> =
                                labels.into_iter().map(AlertLabel::convert_back).collect();
                            let actions_applied = apply_alert_actions_to_occurrence(
                                &state,
                                rule,
                                &occurrence,
                                labels,
                                &breach.points,
                                now,
                            )
                            .await;
                            if let Err(failure) = actions_applied {
                                logger::error!(tag = "alert_actions_not_applied", rule_id = %rule.id, occurrence_id = %occurrence.id, ?failure);
                            }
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
