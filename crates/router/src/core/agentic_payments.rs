pub mod client;
#[cfg(feature = "v2")]
pub mod enrollment;
#[cfg(feature = "v1")]
pub mod instructions;
pub mod transformers;
pub mod types;

use error_stack::report;
use hyperswitch_masking::{PeekInterface, Secret};

use crate::{
    core::{
        configs::dimension_state,
        errors::{self, RouterResult},
    },
    routes::SessionState,
    types::domain,
};

pub async fn validate_agentic_payments_enabled(
    state: &SessionState,
    processor: &domain::Processor,
) -> RouterResult<()> {
    dimension_state::Dimensions::new()
        .with_processor_merchant_id(dimension_state::ProcessorMerchantId::from(
            processor.get_account().get_id().clone(),
        ))
        .get_agentic_payments_enabled(
            state.store.as_ref(),
            state.superposition_service.as_ref(),
            None,
        )
        .await
        .then_some(())
        .ok_or_else(|| {
            report!(errors::ApiErrorResponse::PreconditionFailed {
                message:
                    "agentic_payments_not_enabled: agentic payments aren't enabled for this merchant account"
                        .to_string(),
            })
        })
        .and_then(|()| get_base_url(state).map(|_| ()))
}

pub fn get_base_url(state: &SessionState) -> RouterResult<&url::Url> {
    state
        .conf
        .agentic_payments
        .as_ref()
        .map(|agentic_payments| &agentic_payments.base_url)
        .ok_or_else(|| {
            report!(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("agentic_payments.base_url is not configured")
        })
}

pub fn get_agentic_payments_api_key(
    merchant_account: &domain::MerchantAccount,
) -> RouterResult<Secret<String>> {
    merchant_account
        .agentic_payments_config
        .as_ref()
        .and_then(|config| {
            config
                .peek()
                .get("api_key")
                .and_then(serde_json::Value::as_str)
                .filter(|api_key| !api_key.is_empty())
                .map(|api_key| Secret::new(api_key.to_owned()))
        })
        .ok_or_else(|| {
            report!(errors::ApiErrorResponse::PreconditionFailed {
                message: "agentic_payments_not_enabled: no agentic payments account is configured for this merchant account"
                    .to_string(),
            })
        })
}
