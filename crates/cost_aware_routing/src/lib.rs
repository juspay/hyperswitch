//! Cost-aware connector ranking with a success-rate floor.
//!
//! This crate is the decision core described in `SPEC.md`. It is pure: no I/O, no async and no
//! Hyperswitch dependencies. The router gathers the inputs (candidate connectors, transaction
//! details, success-rate counts), calls [`rank`], and applies [`Decision::ordered`].
//!
//! Decision boundary: the first connector is the cheapest one whose success rate is either
//! unknown (fewer than `min_samples` attempts) or at least `min_success_rate`. Connectors below
//! the floor are kept, but only after all others. The output is always a permutation of the input.

mod error;
mod fees;
mod policy;
mod rank;
mod stats;
mod trace;
mod types;

pub use error::ValidationError;
pub use fees::{FeeRuleConfig, FeeTable, Quote};
pub use policy::Policy;
pub use rank::{rank, Candidate, Decision, SkipReason, TxnInput};
pub use stats::{StatsSnapshot, SuccessStats};
pub use trace::{
    CandidateStatus, CandidateTrace, DecisionTrace, Outcome, PolicyTrace, SrStatus, TRACE_VERSION,
};
pub use types::{BinPrefix, CardBin, CardNetwork, ConnectorName, CurrencyCode};
