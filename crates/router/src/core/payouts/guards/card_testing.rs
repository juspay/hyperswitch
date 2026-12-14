//! Card testing guard for card payouts

use common_utils::id_type;
use error_stack::ResultExt;
use hyperswitch_domain_models::card_testing_guard_data::{PayoutGuardConfig, PayoutGuardData};
use hyperswitch_masking::PeekInterface;
use router_env::logger;

use super::{PayoutBlockDetails, PayoutGuard, PayoutGuardOutcome};
use crate::{
    consts,
    core::{
        card_testing_guard::utils as card_testing_guard_utils,
        configs::dimension_state,
        errors::{self, RouterResult},
        payouts::PayoutData,
    },
    routes::SessionState,
    services::card_testing_guard,
    types::{api::payouts, domain},
};

/// Blocks a card or customer after too many failed or ineligible card payouts
pub(in crate::core::payouts) struct CardTestingGuard {
    config: PayoutGuardConfig,
}

impl CardTestingGuard {
    // Resolved here, not in `should_run`, as the lookup also needs the organization
    pub(in crate::core::payouts) async fn new(
        state: &SessionState,
        platform: &domain::Platform,
        dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
    ) -> Self {
        let config = dimensions
            .with_organization_id(platform.get_processor().get_account().get_org_id().clone())
            .get_payout_guard_config(
                state.store.as_ref(),
                state.superposition_service.as_ref(),
                None,
            )
            .await;

        Self { config }
    }

    /// Card rule key from the card fingerprint, `None` without a card number or secret key
    async fn get_card_blocking_cache_key(payout_data: &PayoutData) -> Option<String> {
        let business_profile = &payout_data.business_profile;

        match (
            payout_data.payout_method_data.as_ref(),
            business_profile.card_testing_secret_key.is_some(),
        ) {
            (Some(payouts::PayoutMethodData::Card(card)), true) => {
                card_testing_guard_utils::generate_fingerprint(
                    card.card_number.clone(),
                    business_profile,
                )
                .await
                .inspect_err(|error| {
                    logger::error!(
                        ?error,
                        "Failed to fingerprint the payout card, skipping the card testing guard card rule"
                    );
                })
                .ok()
                .map(|fingerprint| {
                    format!(
                        "{}_{}_{}",
                        consts::PAYOUT_CARD_BLOCKING_CACHE_KEY_PREFIX,
                        business_profile.get_id().get_string_repr(),
                        fingerprint.peek()
                    )
                })
            }
            (Some(payouts::PayoutMethodData::Card(_)), false) => {
                logger::warn!(
                    "Profile has no card testing secret key, skipping the payout card testing guard card rule"
                );
                None
            }
            _ => {
                logger::info!(
                    "Card number unavailable, skipping the payout card testing guard card rule"
                );
                None
            }
        }
    }

    fn get_customer_id_blocking_cache_key(
        profile_id: &id_type::ProfileId,
        customer_id: &id_type::CustomerId,
    ) -> String {
        format!(
            "{}_{}_{}",
            consts::PAYOUT_CUSTOMER_ID_BLOCKING_CACHE_KEY_PREFIX,
            profile_id.get_string_repr(),
            customer_id.get_string_repr()
        )
    }

    /// Whether the counter reached the threshold, `false` without a key or if Redis fails
    async fn is_threshold_reached(
        state: &SessionState,
        cache_key: Option<&str>,
        threshold: i32,
    ) -> bool {
        match cache_key {
            Some(cache_key) => card_testing_guard::get_blocked_count_from_cache(state, cache_key)
                .await
                .inspect_err(|error| {
                    logger::error!(
                        ?error,
                        "Failed to read a payout card testing guard counter, allowing the payout"
                    );
                })
                .ok()
                .flatten()
                .is_some_and(|failure_count| failure_count >= threshold),
            None => false,
        }
    }

    /// Adds a failure to a counter atomically, then restarts its expiry window
    pub(in crate::core::payouts) async fn increment_blocked_count(
        state: &SessionState,
        cache_key: &str,
        expiry: i64,
    ) -> RouterResult<()> {
        let redis_conn = state
            .store
            .get_redis_conn()
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to get redis connection")?;

        redis_conn
            .increment_key_with_expiry(&cache_key.into(), expiry)
            .await
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to increment the counter")?;

        redis_conn
            .set_expiry(&cache_key.into(), expiry)
            .await
            .change_context(errors::ApiErrorResponse::InternalServerError)
            .attach_printable("Failed to restart the counter's expiry")
    }
}

#[async_trait::async_trait]
impl PayoutGuard for CardTestingGuard {
    async fn should_run(
        &self,
        _state: &SessionState,
        _dimensions: &dimension_state::DimensionsWithProcessorAndProviderMerchantIdAndProfileId,
    ) -> bool {
        match (self.config.is_enabled(), self.config.is_valid()) {
            (true, true) => true,
            (true, false) => {
                logger::error!(
                    config = ?self.config,
                    "Invalid payout card testing guard config, skipping the guard"
                );
                false
            }
            (false, _) => false,
        }
    }

    async fn execute(
        &self,
        state: &SessionState,
        _platform: &domain::Platform,
        payout_data: &mut PayoutData,
    ) -> RouterResult<PayoutGuardOutcome> {
        let card_blocking_cache_key = match self.config.is_card_blocking_enabled() {
            true => Self::get_card_blocking_cache_key(payout_data).await,
            false => None,
        };

        let customer_id_blocking_cache_key = payout_data
            .payouts
            .customer_id
            .as_ref()
            .filter(|_| self.config.is_customer_id_blocking_enabled())
            .map(|customer_id| {
                Self::get_customer_id_blocking_cache_key(
                    payout_data.business_profile.get_id(),
                    customer_id,
                )
            });

        let is_card_blocked = Self::is_threshold_reached(
            state,
            card_blocking_cache_key.as_deref(),
            self.config.card_blocking_threshold,
        )
        .await;

        let is_customer_id_blocked = Self::is_threshold_reached(
            state,
            customer_id_blocking_cache_key.as_deref(),
            self.config.customer_id_blocking_threshold,
        )
        .await;

        match is_card_blocked || is_customer_id_blocked {
            true => {
                logger::warn!(
                    is_card_blocked,
                    is_customer_id_blocked,
                    "Payout blocked by the card testing guard"
                );
                // Same error as a payment the card testing guard blocks
                let block_error = errors::ApiErrorResponse::PreconditionFailed {
                    message: "Blocked due to suspicious activity".to_string(),
                };
                Ok(PayoutGuardOutcome::Block(PayoutBlockDetails {
                    error_code: block_error.error_code(),
                    error_message: Some(block_error.error_message()),
                }))
            }
            false => {
                payout_data.guard_data = Some(PayoutGuardData {
                    card_blocking_cache_key,
                    customer_id_blocking_cache_key,
                    guard_expiry: self.config.card_testing_guard_expiry,
                });
                Ok(PayoutGuardOutcome::Allow)
            }
        }
    }
}
