//! The decision trace: what was decided and why, in a form that can be stored and served.
//!
//! The trace contains only validated value types (connector, currency, card network, BIN), so a
//! full card number cannot appear in it.

use serde::{Deserialize, Serialize};

use crate::{rank::TxnInput, types::ConnectorName};

/// Bump when the trace's JSON shape changes, so stored traces can be read back safely.
pub const TRACE_VERSION: u8 = 1;

/// What happened to the connector order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// Ranked by cost (and success rate) and the order changed.
    Reranked,
    /// Ranked, but the order was already the best one.
    Unchanged,
    /// Ranked by cost only because success-rate data could not be read.
    StatsUnavailable,
    /// No candidate has a fee rule, but the floor still moved below-floor candidates to the end.
    /// All other candidates kept their original order.
    FloorOnly,
    /// Every candidate is below the floor: original order kept so the payment is not blocked.
    AllBelowFloor,
    /// Fewer than two candidates: nothing to rank.
    SkippedSingleCandidate,
    /// No candidate has a fee rule for this payment, and none is below the floor.
    SkippedNoPricing,
    /// Feature turned off in config.
    SkippedDisabled,
    /// The merchant asked for a specific connector; that choice is respected.
    SkippedExplicitConnector,
    /// Not a card payment, or currency or amount missing.
    SkippedMissingInput,
}

/// Success-rate view of a candidate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SrStatus {
    /// Enough samples: the floor applies.
    Known,
    /// Fewer than `min_samples` attempts: the floor does not apply.
    Insufficient,
    /// Stats could not be read.
    Unavailable,
    /// Ranking was skipped, so stats were not considered.
    NotEvaluated,
}

/// Where a candidate ended up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CandidateStatus {
    Eligible,
    BelowFloor,
    NotEvaluated,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CandidateTrace {
    pub connector: ConnectorName,
    /// 1-based position before ranking.
    pub original_rank: usize,
    /// 1-based position after ranking.
    pub final_rank: usize,
    pub cost_minor: Option<u64>,
    /// Which fee rule matched (`default`, `currency=INR`, ...). `None` if no rule matched.
    pub fee_rule: Option<String>,
    /// `true` if a rule matched but the cost overflowed (treated as unpriced).
    pub cost_overflow: bool,
    pub sr_status: SrStatus,
    pub success_rate: Option<f64>,
    pub samples: Option<u64>,
    pub status: CandidateStatus,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PolicyTrace {
    pub min_success_rate: f64,
    pub min_samples: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecisionTrace {
    pub trace_version: u8,
    pub outcome: Outcome,
    /// `None` only when the input itself was missing.
    pub input: Option<TxnInput>,
    pub policy: PolicyTrace,
    /// Ordered by `final_rank`.
    pub candidates: Vec<CandidateTrace>,
    pub chosen_connector: Option<ConnectorName>,
}
