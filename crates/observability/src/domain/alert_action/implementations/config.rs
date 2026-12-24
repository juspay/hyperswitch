use common_types::observability::alert_action::AlertActionMetadata;

use crate::{
    domain::alert_action::ActionContext,
    domain_models::{alert_action::AlertAction, alert_label::AlertLabel},
    errors::alert_action::AlertActionResult,
};

// Only used inside this crate, where the futures need not be `Send`.
#[allow(async_fn_in_trait)]
pub trait AlertActionConfigExt {
    fn validate(&self) -> AlertActionResult<()>;

    fn applies_to(&self, labels: &[AlertLabel]) -> bool;

    async fn apply_to_occurrence(
        &self,
        action: &AlertAction,
        context: &ActionContext<'_>,
    ) -> AlertActionMetadata;
}
