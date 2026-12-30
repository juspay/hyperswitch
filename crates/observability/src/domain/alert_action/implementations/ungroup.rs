use std::collections::BTreeMap;

use common_types::observability::alert_action::{
    AlertActionMetadata, AlertActionMetadataV1, GroupingMetadata, UngroupConfig,
};

use super::{config::AlertActionConfigExt, match_rule::MatchRuleExt};
use crate::{
    domain::alert_action::ActionContext,
    domain_models::{alert_action::AlertAction, alert_label::AlertLabel},
};

impl AlertActionConfigExt for UngroupConfig {
    fn applies_to(&self, labels: &[AlertLabel]) -> bool {
        let labels: BTreeMap<&str, &str> = labels
            .iter()
            .map(|label| (label.key(), label.value()))
            .collect();
        match self {
            Self::V1(ungroup) => ungroup.match_rules.iter().all(|rule| rule.matches(&labels)),
        }
    }

    async fn apply_to_occurrence(
        &self,
        _action: &AlertAction,
        _context: &ActionContext<'_>,
    ) -> AlertActionMetadata {
        match self {
            Self::V1(_) => {
                AlertActionMetadata::V1(AlertActionMetadataV1::Ungroup(GroupingMetadata::Success {
                    previous_occurrence_id: None,
                }))
            }
        }
    }
}
