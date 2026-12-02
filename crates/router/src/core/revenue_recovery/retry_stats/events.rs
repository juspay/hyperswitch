use common_enums::{CardNetwork, CardType, StandardisedCode};
use hyperswitch_domain_models::{
    payments::payment_attempt::PaymentAttempt,
    revenue_recovery::{
        retry_stats_cluster_key::{Dim, RetryStatsClusterKey},
        retry_stats_document::{EventSlots, StatsDelta},
    },
};
use router_env::logger;
use time::PrimitiveDateTime;

use crate::{
    consts, core::payments::helpers, routes::SessionState,
    types::storage::revenue_recovery_redis_operation::PreviousAttemptDetails,
};

pub struct RetryOutcomeEvent {
    pub key: RetryStatsClusterKey,
    pub delta: StatsDelta,
    pub success: bool,
}

impl RetryOutcomeEvent {
    /// Method-agnostic core: build an event from already-resolved dimensions.
    fn build(
        error_code_dim: Dim<StandardisedCode>,
        card_type_dim: Dim<CardType>,
        issuer_dim: Dim<String>,
        success: bool,
        created_at: PrimitiveDateTime,
        previous_failure_at: Option<PrimitiveDateTime>,
    ) -> Self {
        let slots = EventSlots::from_utc(created_at, previous_failure_at);
        let delta = StatsDelta::for_event(slots, success);

        Self {
            key: RetryStatsClusterKey::leaf(error_code_dim, card_type_dim, issuer_dim),
            delta,
            success,
        }
    }

    /// Build an event from the retry's attempt, its card's last failure before it, read off the
    /// card record before this retry's result is written to it, and the error code the retry task
    /// carries.
    pub fn from_attempt(
        payment_attempt: &PaymentAttempt,
        card_last_failure: Option<PreviousAttemptDetails>,
        task_error_code: Option<StandardisedCode>,
        success: bool,
    ) -> Self {
        Self::from_retry_outcome(
            payment_attempt.created_at,
            card_last_failure,
            task_error_code,
            success,
        )
    }

    /// Build an event from when a retry ran, its card's last failure before it and whether the
    /// retry succeeded. That failure's code is the error-code dimension, and its time sets
    /// `delta_hours`. A card with no stored failure, last written before failures were stored on
    /// cards, takes `fallback_error_code` and adds nothing to `delta_hours`. The dimension is
    /// `Unknown` when there is no code either way.
    pub fn from_retry_outcome(
        created_at: PrimitiveDateTime,
        card_last_failure: Option<PreviousAttemptDetails>,
        fallback_error_code: Option<StandardisedCode>,
        success: bool,
    ) -> Self {
        let error_code = match card_last_failure {
            Some(failure) => failure.standardised_error_code,
            None => fallback_error_code,
        };
        let error_code_dim = match error_code {
            Some(code) => Dim::Val(code),
            None => Dim::Unknown,
        };
        Self::build(
            error_code_dim,
            Dim::Unknown,
            Dim::Unknown,
            success,
            created_at,
            card_last_failure.map(|failure| failure.attempted_at),
        )
    }
}

/// Resolve the standardised error code from an attempt
pub async fn resolve_standardised_error_code_from_attempt(
    state: &SessionState,
    payment_attempt: &PaymentAttempt,
    card_network: Option<CardNetwork>,
) -> Option<StandardisedCode> {
    resolve_standardised_error_code(
        state,
        payment_attempt.connector.clone(),
        payment_attempt
            .error
            .as_ref()
            .map(|error| error.code.clone()),
        payment_attempt
            .error
            .as_ref()
            .map(|error| error.message.clone()),
        payment_attempt
            .error
            .as_ref()
            .and_then(|error| error.network_decline_code.clone()),
        card_network,
    )
    .await
}

/// Resolve the standardised error code from an attempt's connector + error fields.
///
/// The code is resolved from the GSM table using the connector + error code, keyed on
/// the Payment/Authorize flow. Returns `None` when no GSM record matches or the
/// connector/error code is absent; the recorder maps that to the `Unknown` dimension.
///
/// Called at ingestion time (the revenue-recovery webhook) where these fields are in
/// hand, so the async retry-stats path never has to read the attempt back from the
/// payments store.
pub async fn resolve_standardised_error_code(
    state: &SessionState,
    connector: Option<String>,
    error_code: Option<String>,
    error_message: Option<String>,
    network_decline_code: Option<String>,
    card_network: Option<CardNetwork>,
) -> Option<StandardisedCode> {
    match (error_code, connector) {
        (Some(error_code), Some(connector)) => {
            let gsm_record = helpers::get_gsm_record(
                state,
                connector,
                consts::PAYMENT_FLOW_STR,
                consts::AUTHORIZE_FLOW_STR,
                Some(error_code.clone()),
                error_message,
                network_decline_code,
                card_network,
            )
            .await;

            let standardised_code = gsm_record.and_then(|record| record.standardised_code);
            if standardised_code.is_none() {
                logger::warn!(
                    connector_error_code = error_code,
                    "revenue_recovery_retry_stats: no standardised code resolved from GSM for \
                     the attempt's error; recording error_code dimension as Unknown"
                );
            }
            standardised_code
        }
        (error_code, connector) => {
            logger::warn!(
                has_error_code = error_code.is_some(),
                has_connector = connector.is_some(),
                "revenue_recovery_retry_stats: attempt is missing error code and/or connector; \
                 recording error_code dimension as Unknown"
            );
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn retried_at() -> PrimitiveDateTime {
        time::macros::datetime!(2026-11-30 10:00)
    }

    fn cluster(code: Dim<StandardisedCode>) -> String {
        RetryStatsClusterKey::leaf(code, Dim::Unknown, Dim::Unknown).as_db_string()
    }

    #[test]
    fn a_card_with_no_stored_failure_files_the_outcome_under_the_fallback_code() {
        let event = RetryOutcomeEvent::from_retry_outcome(
            retried_at(),
            None,
            Some(StandardisedCode::DoNotHonor),
            false,
        );

        assert_eq!(
            event.key.as_db_string(),
            cluster(Dim::Val(StandardisedCode::DoNotHonor))
        );
    }

    #[test]
    fn a_stored_failure_files_the_outcome_under_its_own_code() {
        let failure = PreviousAttemptDetails {
            standardised_error_code: Some(StandardisedCode::InsufficientFunds),
            attempted_at: time::macros::datetime!(2026-11-29 10:00),
        };
        let event = RetryOutcomeEvent::from_retry_outcome(
            retried_at(),
            Some(failure),
            Some(StandardisedCode::DoNotHonor),
            true,
        );

        assert_eq!(
            event.key.as_db_string(),
            cluster(Dim::Val(StandardisedCode::InsufficientFunds))
        );
    }

    #[test]
    fn a_stored_failure_without_a_code_is_unknown_whatever_the_fallback() {
        let failure = PreviousAttemptDetails {
            standardised_error_code: None,
            attempted_at: time::macros::datetime!(2026-11-29 10:00),
        };
        let event = RetryOutcomeEvent::from_retry_outcome(
            retried_at(),
            Some(failure),
            Some(StandardisedCode::DoNotHonor),
            false,
        );

        assert_eq!(event.key.as_db_string(), cluster(Dim::Unknown));
    }
}
