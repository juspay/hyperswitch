use std::collections::BTreeMap;

use common_types::observability::alert_action::{
    AlertActionMetadata, AlertActionMetadataV1, GroupingConfig, GroupingMetadata,
};
use router_env::logger;

use super::{config::AlertActionConfigExt, match_rule::MatchRuleExt};
use crate::{
    db::alert_occurrence::AlertOccurrenceInterface,
    domain::alert_action::ActionContext,
    domain_models::{alert_action::AlertAction, alert_label::AlertLabel},
    errors::alert_action::AlertActionResult,
};

impl AlertActionConfigExt for GroupingConfig {
    fn validate(&self) -> AlertActionResult<()> {
        match self {
            Self::V1(grouping) => grouping
                .match_rules
                .iter()
                .try_for_each(|rule| rule.validate()),
        }
    }

    fn applies_to(&self, labels: &[AlertLabel]) -> bool {
        let labels: BTreeMap<&str, &str> = labels
            .iter()
            .map(|label| (label.key(), label.value()))
            .collect();
        match self {
            Self::V1(grouping) => grouping
                .match_rules
                .iter()
                .all(|rule| rule.matches(&labels)),
        }
    }

    async fn apply_to_occurrence(
        &self,
        action: &AlertAction,
        context: &ActionContext<'_>,
    ) -> AlertActionMetadata {
        match self {
            Self::V1(grouping) => {
                let group_label_values: Option<Vec<(String, String)>> = grouping
                    .group_by
                    .iter()
                    .map(|key| {
                        let label = context.labels.iter().find(|label| &label.key == key)?;
                        Some((label.key.clone(), label.value.clone()))
                    })
                    .collect();
                let outcome = match group_label_values {
                    Some(group_label_values) => {
                        let previous_occurrence = context
                            .state
                            .store
                            .find_latest_alert_occurrence_by_rule_id_and_label_values_excluding_id(
                                context.occurrence.rule_id.clone(),
                                context.occurrence.id.clone(),
                                group_label_values,
                            )
                            .await;
                        match previous_occurrence {
                            Ok(previous_occurrence) => GroupingMetadata::Success {
                                previous_occurrence_id: previous_occurrence
                                    .map(|previous| previous.id),
                            },
                            Err(failure) => {
                                logger::error!(tag = "alert_occurrence_not_grouped", alert_action_id = %action.alert_action_id, occurrence_id = %context.occurrence.id, ?failure);
                                GroupingMetadata::Failed {
                                    error: failure.current_context().to_string(),
                                }
                            }
                        }
                    }
                    // An occurrence that lacks one of the grouping labels belongs to no group.
                    None => GroupingMetadata::Success {
                        previous_occurrence_id: None,
                    },
                };
                AlertActionMetadata::V1(AlertActionMetadataV1::Grouping(outcome))
            }
        }
    }
}
