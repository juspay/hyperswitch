use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// A condition on one label of an occurrence.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MatchRules {
    /// Label key.
    pub key: String,
    /// Comparison applied to the label value.
    pub op: MatchOperator,
    /// Value the label is compared with.
    pub value: String,
}

impl MatchRules {
    /// Returns whether the labels satisfy this rule.
    pub fn matches(&self, labels: &BTreeMap<String, String>) -> bool {
        match self.op {
            MatchOperator::Eq => labels.get(&self.key) == Some(&self.value),
            MatchOperator::Ne => labels.get(&self.key) != Some(&self.value),
        }
    }
}

/// Comparison a match rule applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchOperator {
    /// The label equals the value.
    Eq,
    /// The label is absent or differs from the value.
    Ne,
}
