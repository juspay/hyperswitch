use api_models::observability::metrics::{EvaluationOutcome, EvaluationResponse, RuleEvaluation};
use common_enums::observability::alert_rules::MetricSource;
use common_utils::date_time;
use futures::future::join_all;

use crate::{
    domain::metrics::implementations::{
        outcome::EvaluationOutcomeExt, query::AlertQueryExt, rule_config::AlertRuleConfigExt,
    },
    errors::metrics::MetricsResponse,
    routes::AppState,
    services::metrics::MetricsSources,
    types::ApplicationResponse,
};

pub async fn evaluate(
    state: AppState,
    source: MetricSource,
) -> MetricsResponse<EvaluationResponse> {
    let now = date_time::now();
    let metrics = MetricsSources::from_settings(&state);
    let rules = state.conf.metrics.get_inner().rules_for(source);

    let evaluations = join_all(rules.map(|rule| async {
        let readings = rule.config.query.measure(&metrics, now).await;
        let verdicts = rule.config.judge(readings);
        let outcomes = EvaluationOutcome::from_verdicts(rule, verdicts, now);
        RuleEvaluation {
            rule_id: rule.id.clone(),
            outcomes,
        }
    }))
    .await;

    Ok(ApplicationResponse::json(EvaluationResponse {
        evaluated_at: now,
        rules: evaluations,
    }))
}
