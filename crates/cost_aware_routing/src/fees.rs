//! Fee table: which rule applies to a payment on a connector, and what it costs.
//!
//! cost = fixed_minor + ceil(amount_minor * bps / 10_000), in the payment's minor currency units.

use std::collections::{HashMap, HashSet};

use serde::Deserialize;

use crate::{
    error::ValidationError,
    rank::TxnInput,
    types::{BinPrefix, CardNetwork, ConnectorName, CurrencyCode},
};

const BPS_DENOMINATOR: u16 = 10_000;

/// One fee rule as written in config. Optional fields narrow when the rule applies; a rule with
/// none of them is the connector's default.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeeRuleConfig {
    pub connector: String,
    pub currency: Option<String>,
    pub card_network: Option<String>,
    pub bin_prefix: Option<String>,
    pub fixed_minor: u64,
    pub bps: u16,
}

/// The fields a rule matches on. Every present field must match the payment.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Matcher {
    bin_prefix: Option<BinPrefix>,
    card_network: Option<CardNetwork>,
    currency: Option<CurrencyCode>,
}

impl Matcher {
    fn matches(&self, txn: &TxnInput) -> bool {
        let bin_ok = self
            .bin_prefix
            .as_ref()
            .is_none_or(|prefix| txn.card_bin.as_ref().is_some_and(|bin| prefix.matches(bin)));
        let network_ok = self
            .card_network
            .as_ref()
            .is_none_or(|network| txn.card_network.as_ref() == Some(network));
        let currency_ok = self
            .currency
            .as_ref()
            .is_none_or(|currency| *currency == txn.currency);
        bin_ok && network_ok && currency_ok
    }

    /// Higher is more specific. Weights make the order strict: any BIN prefix beats any card
    /// network, which beats any currency; among BIN prefixes the longer one wins.
    fn specificity(&self) -> usize {
        let bin = self
            .bin_prefix
            .as_ref()
            .map_or(0, |prefix| 100 + prefix.len());
        let network = if self.card_network.is_some() { 10 } else { 0 };
        let currency = usize::from(self.currency.is_some());
        bin + network + currency
    }

    /// Human-readable description, used in the trace (`fee_rule`) and in error messages.
    fn label(&self) -> String {
        let mut parts = Vec::new();
        if let Some(prefix) = &self.bin_prefix {
            parts.push(format!("bin_prefix={prefix}"));
        }
        if let Some(network) = &self.card_network {
            parts.push(format!("card_network={network}"));
        }
        if let Some(currency) = &self.currency {
            parts.push(format!("currency={currency}"));
        }
        if parts.is_empty() {
            "default".to_owned()
        } else {
            parts.join("+")
        }
    }
}

#[derive(Debug, Clone)]
struct FeeRule {
    matcher: Matcher,
    fixed_minor: u64,
    bps: u16,
}

/// Validated fee rules, grouped by connector.
#[derive(Debug, Clone, Default)]
pub struct FeeTable {
    rules: HashMap<ConnectorName, Vec<FeeRule>>,
}

/// What a payment would cost on one connector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Quote {
    /// A rule matched and the cost was computed.
    Priced { cost_minor: u64, rule: String },
    /// No rule matched this payment on this connector.
    Unpriced,
    /// A rule matched but the cost does not fit in `u64`. Treated like [`Quote::Unpriced`].
    Overflow { rule: String },
}

impl Quote {
    pub fn cost_minor(&self) -> Option<u64> {
        match self {
            Self::Priced { cost_minor, .. } => Some(*cost_minor),
            Self::Unpriced | Self::Overflow { .. } => None,
        }
    }

    pub fn rule(&self) -> Option<&str> {
        match self {
            Self::Priced { rule, .. } | Self::Overflow { rule } => Some(rule),
            Self::Unpriced => None,
        }
    }
}

impl FeeTable {
    /// Validates every rule. Fails on the first invalid value, a bps above 10000, or two rules
    /// for the same connector with identical match fields (which would make the choice ambiguous).
    pub fn from_config(rules: Vec<FeeRuleConfig>) -> Result<Self, ValidationError> {
        let mut table: HashMap<ConnectorName, Vec<FeeRule>> = HashMap::new();
        let mut seen: HashSet<(ConnectorName, Matcher)> = HashSet::new();

        for rule in rules {
            let connector = ConnectorName::new(&rule.connector)?;
            if rule.bps > BPS_DENOMINATOR {
                return Err(ValidationError::BpsOutOfRange {
                    connector: connector.to_string(),
                    bps: rule.bps,
                });
            }
            let matcher = Matcher {
                bin_prefix: rule.bin_prefix.as_deref().map(BinPrefix::new).transpose()?,
                card_network: rule
                    .card_network
                    .as_deref()
                    .map(CardNetwork::new)
                    .transpose()?,
                currency: rule
                    .currency
                    .as_deref()
                    .map(CurrencyCode::new)
                    .transpose()?,
            };
            if !seen.insert((connector.clone(), matcher.clone())) {
                return Err(ValidationError::DuplicateFeeRule {
                    connector: connector.to_string(),
                    matcher: matcher.label(),
                });
            }
            table.entry(connector).or_default().push(FeeRule {
                matcher,
                fixed_minor: rule.fixed_minor,
                bps: rule.bps,
            });
        }

        Ok(Self { rules: table })
    }

    /// Cost of `txn` on `connector`, using the most specific matching rule.
    pub fn quote(&self, connector: &ConnectorName, txn: &TxnInput) -> Quote {
        let best = self.rules.get(connector).and_then(|rules| {
            rules
                .iter()
                .filter(|rule| rule.matcher.matches(txn))
                .max_by_key(|rule| rule.matcher.specificity())
        });

        match best {
            None => Quote::Unpriced,
            Some(rule) => {
                let label = rule.matcher.label();
                match cost_minor(txn.amount_minor, rule.fixed_minor, rule.bps) {
                    Some(cost_minor) => Quote::Priced {
                        cost_minor,
                        rule: label,
                    },
                    None => Quote::Overflow { rule: label },
                }
            }
        }
    }
}

/// `fixed + ceil(amount * bps / 10_000)`, or `None` if the result does not fit in `u64`.
/// The product is computed in `u128`, where `u64 * u16` cannot overflow.
fn cost_minor(amount_minor: u64, fixed_minor: u64, bps: u16) -> Option<u64> {
    let variable =
        (u128::from(amount_minor) * u128::from(bps)).div_ceil(u128::from(BPS_DENOMINATOR));
    u64::try_from(variable).ok()?.checked_add(fixed_minor)
}
