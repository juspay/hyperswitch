//! Shared builders so each test states only what it is about.

use std::collections::HashMap;

use cost_aware_routing::{
    rank, Candidate, CardBin, CardNetwork, ConnectorName, CurrencyCode, Decision, FeeRuleConfig,
    FeeTable, Policy, StatsSnapshot, SuccessStats, TxnInput,
};

pub fn name(connector: &str) -> ConnectorName {
    ConnectorName::new(connector).unwrap()
}

/// Card payment of `amount_minor` in `currency`, no BIN or network unless added.
pub fn txn(amount_minor: u64, currency: &str) -> TxnInput {
    TxnInput {
        amount_minor,
        currency: CurrencyCode::new(currency).unwrap(),
        card_bin: None,
        card_network: None,
    }
}

pub fn with_card(mut txn: TxnInput, bin: &str, network: &str) -> TxnInput {
    txn.card_bin = Some(CardBin::new(bin).unwrap());
    txn.card_network = Some(CardNetwork::new(network).unwrap());
    txn
}

/// Default (match-everything) rule.
pub fn rule(connector: &str, fixed_minor: u64, bps: u16) -> FeeRuleConfig {
    FeeRuleConfig {
        connector: connector.to_owned(),
        currency: None,
        card_network: None,
        bin_prefix: None,
        fixed_minor,
        bps,
    }
}

pub fn fees(rules: Vec<FeeRuleConfig>) -> FeeTable {
    FeeTable::from_config(rules).unwrap()
}

/// Floor 80%, at least 20 samples: the values used in the demo config.
pub fn policy() -> Policy {
    Policy::new(0.80, 20).unwrap()
}

pub fn no_stats() -> StatsSnapshot {
    StatsSnapshot::Available(HashMap::new())
}

pub fn stats(entries: &[(&str, u64, u64)]) -> StatsSnapshot {
    StatsSnapshot::Available(
        entries
            .iter()
            .map(|(connector, success, total)| {
                (
                    name(connector),
                    SuccessStats::new(*success, *total).unwrap(),
                )
            })
            .collect(),
    )
}

/// Candidates whose payload is the connector name, so tests can assert on the order directly.
pub fn candidates(connectors: &[&str]) -> Vec<Candidate<String>> {
    connectors
        .iter()
        .map(|connector| Candidate {
            connector: name(connector),
            payload: (*connector).to_owned(),
        })
        .collect()
}

/// Ranks `connectors` (in this original order) and returns the decision.
pub fn rank_names(
    connectors: &[&str],
    txn: &TxnInput,
    fees: &FeeTable,
    stats: &StatsSnapshot,
) -> Decision<String> {
    rank(candidates(connectors), txn, fees, stats, &policy())
}

/// Three connectors with distinct default prices for a 100.00 payment:
/// stripe_test 320, adyen_test 260, checkout_test 150.
pub fn three_priced() -> FeeTable {
    fees(vec![
        rule("stripe_test", 30, 290),
        rule("adyen_test", 10, 250),
        rule("checkout_test", 0, 150),
    ])
}

pub const ORIGINAL: [&str; 3] = ["stripe_test", "adyen_test", "checkout_test"];
