use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// A condition on one label of an occurrence.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MatchRule {
    /// Label key.
    pub key: String,
    /// Comparison applied to the label value.
    pub op: MatchOperator,
    /// Value the label is compared with.
    pub value: String,
}

impl MatchRule {
    /// Returns whether the labels satisfy this rule.
    pub fn matches(&self, labels: &BTreeMap<&str, &str>) -> bool {
        match self.op {
            MatchOperator::Eq => labels.get(self.key.as_str()) == Some(&self.value.as_str()),
            MatchOperator::Ne => labels.get(self.key.as_str()) != Some(&self.value.as_str()),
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
