use common_enums::{CardNetwork, CountryAlpha2, RevenueRecoveryClusterLevel, StandardisedCode};
use common_utils::id_type;
use hyperswitch_domain_models::{
    gsm::GatewayStatusMap,
    payments::{payment_attempt::PaymentAttempt, PaymentIntent},
    revenue_recovery::{
        retry_stats_cluster_key::RetryStatsClusterKey,
        retry_stats_document::{EventSlots, OutcomeKind, SlotFamily, StatsDelta},
    },
};
use router_env::logger;
use time::PrimitiveDateTime;

use crate::{
    consts,
    core::{
        configs::dimension_state,
        payments::helpers,
        revenue_recovery::{
            tokens::{self, LastTransactionDetails},
            types::{get_payment_processor_token_id_from_payment_attempt, REVENUE_RECOVERY},
        },
    },
    routes::SessionState,
};

pub struct RetryOutcomeEvent {
    pub key: RetryStatsClusterKey,
    pub delta: StatsDelta,
    pub success: bool,
}

/// What a caller saw: an outcome of `kind` on the invoice's card, made at `made_at`, and the card's
/// last MIT failure read before the outcome was written to the card. Recording it picks the
/// failure the outcome came after, its buckets and the card's cluster key.
pub struct ObservedOutcome {
    pub kind: OutcomeKind,
    pub made_at: PrimitiveDateTime,
    pub success: bool,
    pub card_last_mit_failure: Option<LastTransactionDetails>,
    pub billing_country: Option<CountryAlpha2>,
    pub merchant_id: id_type::MerchantId,
    pub connector_customer_id: Option<String>,
    pub payment_processor_token: Option<String>,
}

impl ObservedOutcome {
    /// A merchant retry the scheduler ran: its freshly resolved attempt, the invoice it belongs to
    /// and the card's last MIT failure read before the retry was written to the card.
    pub fn scheduled_retry(
        payment_attempt: &PaymentAttempt,
        payment_intent: &PaymentIntent,
        card_last_mit_failure: Option<LastTransactionDetails>,
        success: bool,
    ) -> Self {
        let billing_country = payment_intent.get_billing_country();
        let connector_customer_id = payment_intent
            .extract_connector_customer_id_from_payment_intent()
            .ok();
        let payment_processor_token =
            get_payment_processor_token_id_from_payment_attempt(payment_attempt);
        Self {
            kind: OutcomeKind::MerchantRetry,
            made_at: payment_attempt.created_at,
            success,
            card_last_mit_failure,
            billing_country,
            merchant_id: payment_intent.merchant_id.clone(),
            connector_customer_id,
            payment_processor_token,
        }
    }

    /// Record this outcome into `revenue_recovery_retry_stats`, or log why it is not counted.
    pub async fn record(self, state: &SessionState) {
        match RetryOutcomeEvent::from_observed(state, &self).await {
            Ok(event) => event.record(state).await,
            Err(family) => logger::info!(
                outcome = %self.kind,
                family = family.name(),
                "revenue_recovery_retry_stats: outcome not counted, it has no bucket in a family \
                 it always fills"
            ),
        }
    }
}

impl RetryOutcomeEvent {
    /// The event for an observed outcome: its time capped at now, the MIT failure it came after
    /// (whose error code picks the row, `Unknown` without one), its buckets and the card's cluster
    /// key. `Err` names a family the outcome's kind always fills but the outcome has no bucket in;
    /// such an outcome is not counted, and its card is not read.
    async fn from_observed(
        state: &SessionState,
        outcome: &ObservedOutcome,
    ) -> Result<Self, SlotFamily> {
        let made_at = outcome.made_at.min(common_utils::date_time::now());
        let previous_mit_failure = mit_failure_before(outcome.card_last_mit_failure, made_at);
        let previous_failure_at = previous_mit_failure.map(|failure| failure.transaction_at);
        let slots = EventSlots::from_utc(made_at, previous_failure_at);
        let delta = StatsDelta::for_outcome(outcome.kind, &slots, outcome.success)?;
        let standardised_error_code =
            previous_mit_failure.and_then(|failure| failure.standardised_error_code);
        let key = get_cluster_key_for_card(
            state,
            standardised_error_code,
            outcome.billing_country,
            &outcome.merchant_id,
            outcome.connector_customer_id.as_deref(),
            outcome.payment_processor_token.as_deref(),
        )
        .await;
        Ok(Self {
            key,
            delta,
            success: outcome.success,
        })
    }

    /// The same outcome under the error code alone, or `None` when it is already recorded there.
    pub fn to_error_code_event(&self) -> Option<Self> {
        let key = self.key.to_error_code_key();
        (key != self.key).then(|| Self {
            key,
            delta: self.delta.clone(),
            success: self.success,
        })
    }
}

/// `card_last_mit_failure` when it is not later than `at`: the MIT failure a transaction at `at`
/// came after.
fn mit_failure_before(
    card_last_mit_failure: Option<LastTransactionDetails>,
    at: PrimitiveDateTime,
) -> Option<LastTransactionDetails> {
    card_last_mit_failure.filter(|failure| failure.transaction_at <= at)
}

/// The cluster key of a card at the merchant's cluster level. At `Leaf` its funding type and issuer
/// are read from its record in redis, stored under the customer at the billing connector; a card
/// without a record there has both as `Unknown`. At `Root` the card is not read.
pub async fn get_cluster_key_for_card(
    state: &SessionState,
    standardised_error_code: Option<StandardisedCode>,
    billing_country: Option<CountryAlpha2>,
    merchant_id: &id_type::MerchantId,
    connector_customer_id: Option<&str>,
    payment_processor_token: Option<&str>,
) -> RetryStatsClusterKey {
    let dimensions: dimension_state::DimensionsWithProcessorMerchantId =
        dimension_state::Dimensions::new().with_processor_merchant_id(merchant_id.clone().into());
    let cluster_level = dimensions
        .get_revenue_recovery_cluster_level(
            state.store.as_ref(),
            state.superposition_service.as_ref(),
            None,
        )
        .await;
    let card = match (
        cluster_level,
        connector_customer_id,
        payment_processor_token,
    ) {
        (
            RevenueRecoveryClusterLevel::Leaf,
            Some(connector_customer_id),
            Some(payment_processor_token),
        ) => {
            let token_owner = tokens::TokenOwner {
                merchant_id,
                connector_customer_id,
            };
            tokens::find_token(state, &token_owner, payment_processor_token)
                .await
                .map_err(|error| {
                    logger::warn!(
                        ?error,
                        "revenue_recovery_retry_stats: failed to read the card from redis; \
                     recording issuer and card type as Unknown"
                    );
                })
                .ok()
                .flatten()
        }
        _ => None,
    };
    let card_details = card
        .as_ref()
        .map(|card| &card.payment_processor_token_details);

    RetryStatsClusterKey::for_card(
        cluster_level,
        standardised_error_code,
        billing_country,
        card_details.and_then(|details| details.card_type.as_deref()),
        card_details.and_then(|details| details.card_issuer.as_deref()),
    )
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
/// The code is read from the revenue recovery GSM row of the connector + error code, the row
/// that also says whether the decline is hard. Returns `None` when no GSM record matches or the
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
                REVENUE_RECOVERY,
                consts::DEFAULT_SUBFLOW_STR,
                Some(error_code.clone()),
                error_message,
                network_decline_code,
                card_network,
            )
            .await;
            get_standardised_code(gsm_record.as_ref(), &error_code)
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

/// The standardised error code on the revenue recovery GSM row of an error, if the row has one.
pub fn get_standardised_code(
    gsm_record: Option<&GatewayStatusMap>,
    error_code: &str,
) -> Option<StandardisedCode> {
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
