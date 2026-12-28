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

/// Comparison a match rule applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchOperator {
    /// The label equals the value.
    Eq,
    /// The label is absent or differs from the value.
    Ne,
    /// The label is present and its whole value matches the value as a regular expression.
    Regex,
}
