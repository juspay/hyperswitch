use std::collections::BTreeMap;

use common_types::observability::alert_action::{
    AlertActionMetadata, AlertActionMetadataV1, SilenceConfig, SilenceMetadata,
};

use super::{config::AlertActionConfigExt, match_rule::MatchRuleExt};
use crate::{
    domain::alert_action::ActionContext,
    domain_models::{alert_action::AlertAction, alert_label::AlertLabel},
    errors::alert_action::AlertActionResult,
};

impl AlertActionConfigExt for SilenceConfig {
    fn validate(&self) -> AlertActionResult<()> {
        match self {
            Self::V1(silence) => silence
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
            Self::V1(silence) => silence.match_rules.iter().all(|rule| rule.matches(&labels)),
        }
    }

    async fn apply_to_occurrence(
        &self,
        _action: &AlertAction,
        context: &ActionContext<'_>,
    ) -> AlertActionMetadata {
        match self {
            Self::V1(silence) => {
                let is_in_effect = (silence.starts_at..=silence.ends_at).contains(&context.now);
                AlertActionMetadata::V1(AlertActionMetadataV1::Silence(SilenceMetadata {
                    was_silenced: is_in_effect,
                }))
            }
        }
    }
}
