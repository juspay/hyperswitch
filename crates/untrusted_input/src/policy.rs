//! Decides what happens to input that breaks a rule.

use std::{
    collections::{BTreeSet, HashSet},
    sync::OnceLock,
};

use serde_json::Value;

use super::{inspection::Inspection, rules::Rule};

/// The rules that refuse a request. Until they are set, breaking any rule is only recorded.
static ENFORCED_RULES: OnceLock<BTreeSet<Rule>> = OnceLock::new();

/// Sets the rules that refuse a request instead of only recording it. Called once at startup,
/// before requests are served; later calls have no effect.
pub fn enforce_rules(rules: HashSet<Rule>) {
    if ENFORCED_RULES.set(rules.into_iter().collect()).is_err() {
        #[cfg(feature = "logs")]
        router_env::logger::warn!("Enforced untrusted input rules are already set, keeping them");
    }
}

/// Input that breaks an enforced rule.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("value must not contain {}", .0.description())]
pub(super) struct RefusedInput(pub(super) Rule);

/// Where a value comes from. Only a request can be refused: its sender can correct it, while
/// refusing a stored value or one from a connector would lose a record or a webhook.
#[derive(Clone, Copy, strum::Display)]
#[strum(serialize_all = "snake_case")]
pub(super) enum Source {
    Request,
    Stored,
    Connector,
}

/// Input to check: a single text, or JSON with any number of keys and strings.
#[derive(Clone, Copy)]
pub(super) enum Input<'a> {
    Text(&'a str),
    Json(&'a Value),
}

impl Input<'_> {
    /// Records every rule that a request breaks, then fails with the first one that is enforced.
    pub(super) fn check(self) -> Result<(), RefusedInput> {
        match ENFORCED_RULES.get() {
            Some(enforced_rules) => self.check_against(enforced_rules),
            None => self.check_against(&BTreeSet::new()),
        }
    }

    pub(super) fn check_against(self, enforced_rules: &BTreeSet<Rule>) -> Result<(), RefusedInput> {
        let mut refused = None;
        for rule in self.broken_rules() {
            let is_refused = enforced_rules.contains(&rule);
            if is_refused && refused.is_none() {
                refused = Some(rule);
            }
            Self::record_broken(Source::Request, rule, is_refused);
        }
        match refused {
            Some(rule) => Err(RefusedInput(rule)),
            None => Ok(()),
        }
    }

    /// Records every rule that a stored value, or a value from a connector, breaks. It is never
    /// refused, whatever rules are enforced.
    pub(super) fn record(self, source: Source) {
        for rule in self.broken_rules() {
            Self::record_broken(source, rule, false);
        }
    }

    fn broken_rules(self) -> BTreeSet<Rule> {
        match self {
            Self::Text(text) => Inspection::of_text(text),
            Self::Json(value) => Inspection::of_json(value),
        }
    }

    /// Counts and logs a broken rule. The value itself is never logged.
    #[cfg_attr(
        not(any(feature = "metrics", feature = "logs")),
        allow(unused_variables, reason = "there is nowhere to record it")
    )]
    fn record_broken(source: Source, rule: Rule, is_refused: bool) {
        let outcome = if is_refused { "refused" } else { "observed" };
        #[cfg(feature = "metrics")]
        metrics::UNTRUSTED_INPUT_VIOLATIONS.add(
            1,
            router_env::metric_attributes!(
                ("rule", rule.to_string()),
                ("source", source.to_string()),
                ("outcome", outcome)
            ),
        );
        #[cfg(feature = "logs")]
        router_env::logger::warn!(%rule, %source, outcome, "untrusted input broke a content rule");
    }
}

#[cfg(feature = "metrics")]
mod metrics {
    router_env::global_meter!(UNTRUSTED_INPUT_METER, "UNTRUSTED_INPUT");
    router_env::counter_metric!(UNTRUSTED_INPUT_VIOLATIONS, UNTRUSTED_INPUT_METER);
}
