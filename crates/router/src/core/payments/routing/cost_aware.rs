//! Glue between `decide_connector` and the pure `cost_aware_routing` crate.
//!
//! [`rerank`] takes the connectors left after eligibility filtering and returns them in a new
//! order. It only re-orders: the output always holds the same connectors as the input, so the
//! first one is still the connector charged and the rest are still the retry order.
//!
//! Ranking never fails a payment. If anything goes wrong, the original order is returned.

use api_models::routing::RoutableConnectorChoice;
use common_enums::{CardNetwork, Currency, PaymentMethod};
use common_utils::types::MinorUnit;
use cost_aware_routing::{
    Candidate, CardBin, ConnectorName, CurrencyCode, Decision, FeeTable, Policy, SkipReason,
    StatsSnapshot, TxnInput,
};
use euclid::backend::inputs as dsl_inputs;
use router_env::logger;

use crate::configs::settings::CostAwareRoutingConfig;

/// The transaction fields ranking needs, copied from the routing `BackendInput`.
#[derive(Debug, Clone)]
pub struct RankingInputs {
    pub amount: MinorUnit,
    pub currency: Currency,
    pub payment_method: Option<PaymentMethod>,
    /// First 6 digits of the card number, as used by routing rules.
    pub card_bin: Option<String>,
    pub card_network: Option<CardNetwork>,
}

impl RankingInputs {
    pub fn from_backend_input(input: &dsl_inputs::BackendInput) -> Self {
        Self {
            amount: input.payment.amount,
            currency: input.payment.currency,
            payment_method: input.payment_method.payment_method,
            card_bin: input.payment.card_bin.clone(),
            card_network: input.payment_method.card_network.clone(),
        }
    }
}

/// Returns `connectors` in cost-aware order.
///
/// - Disabled: returns `connectors` unchanged, without ranking or logging.
/// - `is_explicit_connector` (straight-through routing) or a non-card payment: keeps the order.
/// - Any error while preparing the inputs: logs it and keeps the order.
pub fn rerank(
    config: &CostAwareRoutingConfig,
    connectors: Vec<RoutableConnectorChoice>,
    inputs: &RankingInputs,
    is_explicit_connector: bool,
) -> Vec<RoutableConnectorChoice> {
    if !config.enabled {
        return connectors;
    }

    let prepared = match prepare(config, &connectors, inputs) {
        Ok(prepared) => prepared,
        Err(error) => {
            logger::error!(
                error = %error,
                "cost_aware_routing: could not prepare ranking inputs, keeping the original order"
            );
            return connectors;
        }
    };

    let candidates = prepared
        .names
        .into_iter()
        .zip(connectors)
        .map(|(connector, payload)| Candidate { connector, payload })
        .collect::<Vec<_>>();

    let decision = match (is_explicit_connector, prepared.txn) {
        (true, txn) => Decision::passthrough(
            candidates,
            txn.as_ref(),
            &prepared.policy,
            SkipReason::ExplicitConnector,
        ),
        (false, None) => {
            Decision::passthrough(candidates, None, &prepared.policy, SkipReason::MissingInput)
        }
        (false, Some(txn)) => cost_aware_routing::rank(
            candidates,
            &txn,
            &prepared.fees,
            // Success-rate stats are not collected yet, so the floor cannot apply here.
            &StatsSnapshot::Unavailable,
            &prepared.policy,
        ),
    };

    log_decision(&decision);
    decision.ordered
}

struct Prepared {
    names: Vec<ConnectorName>,
    /// `None` when the payment is not a card payment.
    txn: Option<TxnInput>,
    fees: FeeTable,
    policy: Policy,
}

/// Every fallible step happens here, before `connectors` is consumed, so the caller can still
/// return the original list on error.
fn prepare(
    config: &CostAwareRoutingConfig,
    connectors: &[RoutableConnectorChoice],
    inputs: &RankingInputs,
) -> Result<Prepared, String> {
    let policy = Policy::new(config.min_success_rate, config.min_samples)
        .map_err(|error| format!("policy: {error}"))?;
    let fees = FeeTable::from_config(config.fees.clone())
        .map_err(|error| format!("fee table: {error}"))?;
    let names = connectors
        .iter()
        .map(|choice| ConnectorName::new(&choice.connector.to_string()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("connector name: {error}"))?;
    let txn = match inputs.payment_method {
        Some(PaymentMethod::Card) => Some(txn_input(inputs)?),
        _ => None,
    };
    Ok(Prepared {
        names,
        txn,
        fees,
        policy,
    })
}

fn txn_input(inputs: &RankingInputs) -> Result<TxnInput, String> {
    let amount_minor = u64::try_from(inputs.amount.get_amount_as_i64())
        .map_err(|_| "amount: negative".to_string())?;
    let currency = CurrencyCode::new(&inputs.currency.to_string())
        .map_err(|error| format!("currency: {error}"))?;
    let card_bin = inputs
        .card_bin
        .as_deref()
        .map(CardBin::new)
        .transpose()
        .map_err(|error| format!("card bin: {error}"))?;
    let card_network = inputs
        .card_network
        .as_ref()
        .map(|network| cost_aware_routing::CardNetwork::new(&network.to_string()))
        .transpose()
        .map_err(|error| format!("card network: {error}"))?;
    Ok(TxnInput {
        amount_minor,
        currency,
        card_bin,
        card_network,
    })
}

/// One structured log line per decision. The trace holds the BIN (6 digits) and the card
/// network only, never the card number.
fn log_decision<C>(decision: &Decision<C>) {
    let trace = &decision.trace;
    // `trace.candidates` is already in the final order.
    let final_order = trace
        .candidates
        .iter()
        .map(|candidate| candidate.connector.to_string())
        .collect::<Vec<_>>();
    let trace_json = serde_json::to_string(trace)
        .unwrap_or_else(|error| format!("<trace not serializable: {error}>"));
    logger::info!(
        outcome = ?trace.outcome,
        chosen_connector = ?trace.chosen_connector,
        final_order = ?final_order,
        trace = %trace_json,
        "cost_aware_routing: decision"
    );
}
