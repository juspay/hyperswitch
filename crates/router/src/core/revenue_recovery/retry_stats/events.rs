use common_enums::{CardNetwork, StandardisedCode};
use hyperswitch_domain_models::{
    gsm::GatewayStatusMap,
    payments::{payment_attempt::PaymentAttempt, PaymentIntent},
    revenue_recovery::{
        retry_stats_cluster_key::RetryStatsClusterKey,
        retry_stats_document::{EventSlots, StatsDelta},
    },
};
use router_env::logger;
use time::PrimitiveDateTime;

use crate::{
    consts,
    core::{
        payments::helpers,
        revenue_recovery::types::{
            get_payment_processor_token_id_from_payment_attempt, REVENUE_RECOVERY,
        },
    },
    routes::SessionState,
    types::storage::revenue_recovery_redis_operation::RedisTokenManager,
};

pub struct RetryOutcomeEvent {
    pub key: RetryStatsClusterKey,
    pub delta: StatsDelta,
    pub success: bool,
}

impl RetryOutcomeEvent {
    /// Build an event from the retry's freshly resolved attempt, the invoice it ran for and the
    /// previous attempt's standardised error code, resolved once at ingestion time (see
    /// [`resolve_standardised_error_code`]) and carried on the workflow tracking data, so
    /// the recorder never re-reads the previous attempt from the payments store. A `None`
    /// code maps to the `Unknown` error-code dimension. The card is the one the retry was made
    /// with.
    pub async fn from_attempt(
        state: &SessionState,
        payment_attempt: &PaymentAttempt,
        payment_intent: &PaymentIntent,
        standardised_error_code: Option<StandardisedCode>,
        success: bool,
    ) -> Self {
        let payment_processor_token =
            get_payment_processor_token_id_from_payment_attempt(payment_attempt);
        Self::from_retry_outcome(
            state,
            payment_attempt.created_at,
            payment_intent,
            payment_processor_token.as_deref(),
            standardised_error_code,
            success,
        )
        .await
    }

    /// Build an event from when a transaction ran, its invoice, the card it was made with, the
    /// previous attempt's standardised error code and whether the transaction succeeded. A `None`
    /// code maps to the `Unknown` error-code dimension.
    pub async fn from_retry_outcome(
        state: &SessionState,
        created_at: PrimitiveDateTime,
        payment_intent: &PaymentIntent,
        payment_processor_token: Option<&str>,
        standardised_error_code: Option<StandardisedCode>,
        success: bool,
    ) -> Self {
        let key = get_cluster_key_for_card(
            state,
            standardised_error_code,
            payment_intent,
            payment_processor_token,
        )
        .await;
        Self::build(key, created_at, success)
    }

    fn build(key: RetryStatsClusterKey, created_at: PrimitiveDateTime, success: bool) -> Self {
        Self {
            key,
            delta: StatsDelta::for_event(EventSlots::from_utc(created_at), success),
            success,
        }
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

/// The cluster key of a card on an invoice, with the card's network, issuer and funding type read
/// from its record in redis. A card without a record there has all three as `Unknown`.
pub async fn get_cluster_key_for_card(
    state: &SessionState,
    standardised_error_code: Option<StandardisedCode>,
    payment_intent: &PaymentIntent,
    payment_processor_token: Option<&str>,
) -> RetryStatsClusterKey {
    let connector_customer_id = payment_intent
        .extract_connector_customer_id_from_payment_intent()
        .ok();
    let card = match (connector_customer_id, payment_processor_token) {
        (Some(connector_customer_id), Some(payment_processor_token)) => {
            RedisTokenManager::get_payment_processor_token_using_token_id(
                state,
                &connector_customer_id,
                payment_processor_token,
            )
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
        standardised_error_code,
        payment_intent,
        card_details.and_then(|details| details.card_network.clone()),
        card_details.and_then(|details| details.card_issuer.as_deref()),
        card_details.and_then(|details| details.card_type.as_deref()),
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
