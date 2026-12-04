//! Rollout policy for tokenized merchant connector webhook URLs.
//!
//! Store `{"mode":"legacy"}`, `{"mode":"migration"}`, or
//! `{"mode":"enforced"}` under the `connector_webhook_token` config key.
//! Missing config defaults to `legacy` so tenants can be moved independently.

use error_stack::ResultExt;
use hyperswitch_domain_models::configs::TrackedConfigInterface;
use serde::Deserialize;
use storage_impl::errors::StorageError;

use crate::{
    core::errors::{self, RouterResult},
    routes::{AppState, SessionState},
};

#[derive(Debug, Deserialize, Clone)]
pub struct ConnectorWebhookTokenConfig {
    pub mode: ConnectorWebhookTokenMode,
}

#[derive(Debug, Default, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConnectorWebhookTokenMode {
    #[default]
    Legacy,
    Migration,
    Enforced,
}

impl ConnectorWebhookTokenMode {
    /// Whether an incoming webhook must present a valid token to be authenticated.
    pub fn is_token_required(self) -> bool {
        matches!(self, Self::Enforced)
    }
}

impl ConnectorWebhookTokenConfig {
    pub const KEY: &'static str = "connector_webhook_token";

    pub(crate) async fn validate_at_startup(state: &AppState) -> RouterResult<()> {
        for (tenant_id, store) in &state.stores {
            Self::load_from_store(store.as_ref())
                .await
                .attach_printable_lazy(|| {
                    format!(
                        "Invalid connector_webhook_token config for tenant {}",
                        tenant_id.get_string_repr()
                    )
                })?;
        }
        Ok(())
    }

    pub(crate) async fn load(state: &SessionState) -> RouterResult<Self> {
        Self::load_from_store(state.store.as_ref()).await
    }

    async fn load_from_store(
        store: &(impl TrackedConfigInterface<Error = StorageError> + ?Sized),
    ) -> RouterResult<Self> {
        let config = store
            .find_config_by_key_optional(Self::KEY)
            .await
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to fetch connector_webhook_token config")?;
        let Some(value) = config.as_ref().map(|config| config.config.as_str()) else {
            return Ok(Self {
                mode: ConnectorWebhookTokenMode::default(),
            });
        };
        serde_json::from_str(value)
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable(
                "Invalid connector_webhook_token config: mode must be legacy, migration, or enforced",
            )
    }
}
