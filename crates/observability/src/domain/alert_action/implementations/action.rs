use common_types::observability::alert_action::{AlertActionConfig, AlertActionMetadata};

use super::config::AlertActionConfigExt;
use crate::{
    domain::alert_action::ActionContext,
    domain_models::{alert_action::AlertAction, alert_label::AlertLabel},
};

impl AlertAction {
    pub fn applies_to(&self, labels: &[AlertLabel]) -> bool {
        match &self.config {
            AlertActionConfig::Silence(silence) => silence.applies_to(labels),
            AlertActionConfig::Grouping(grouping) => grouping.applies_to(labels),
            AlertActionConfig::Notification(notification) => notification.applies_to(labels),
            AlertActionConfig::DuplicateNotice(notice) => notice.applies_to(labels),
        }
    }

    pub async fn apply_to_occurrence(&self, context: &ActionContext<'_>) -> AlertActionMetadata {
        match &self.config {
            AlertActionConfig::Silence(silence) => silence.apply_to_occurrence(self, context).await,
            AlertActionConfig::Grouping(grouping) => {
                grouping.apply_to_occurrence(self, context).await
            }
            AlertActionConfig::Notification(notification) => {
                notification.apply_to_occurrence(self, context).await
            }
            AlertActionConfig::DuplicateNotice(notice) => {
                notice.apply_to_occurrence(self, context).await
            }
        }
    }
}
