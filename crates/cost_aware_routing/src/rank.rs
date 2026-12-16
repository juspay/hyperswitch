//! The ranking algorithm (SPEC.md section 5).

use std::cmp::Ordering;

use serde::{Deserialize, Serialize};

use crate::{
    fees::{FeeTable, Quote},
    policy::Policy,
    stats::{StatsSnapshot, SuccessStats},
    trace::{
        CandidateStatus, CandidateTrace, DecisionTrace, Outcome, PolicyTrace, SrStatus,
        TRACE_VERSION,
    },
    types::{CardBin, CardNetwork, ConnectorName, CurrencyCode},
};

/// The payment being routed. Only these four fields influence the decision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TxnInput {
    pub amount_minor: u64,
    pub currency: CurrencyCode,
    pub card_bin: Option<CardBin>,
    pub card_network: Option<CardNetwork>,
}

/// A connector that eligibility analysis allowed, plus whatever the caller needs back
/// (in the router: the `RoutableConnectorChoice`). The payload is returned untouched.
#[derive(Debug, Clone)]
pub struct Candidate<C> {
    pub connector: ConnectorName,
    pub payload: C,
}

/// Result of ranking: the new order and the trace explaining it.
#[derive(Debug, Clone)]
pub struct Decision<C> {
    /// Same elements as the input, possibly re-ordered. Never fewer, never more.
    pub ordered: Vec<C>,
    pub trace: DecisionTrace,
}

/// Reasons the caller decided not to rank at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    Disabled,
    ExplicitConnector,
    MissingInput,
}

impl From<SkipReason> for Outcome {
    fn from(reason: SkipReason) -> Self {
        match reason {
            SkipReason::Disabled => Self::SkippedDisabled,
            SkipReason::ExplicitConnector => Self::SkippedExplicitConnector,
            SkipReason::MissingInput => Self::SkippedMissingInput,
        }
    }
}

impl<C> Decision<C> {
    /// Keeps the original order and records why ranking was skipped.
    pub fn passthrough(
        candidates: Vec<Candidate<C>>,
        txn: Option<&TxnInput>,
        policy: &Policy,
        reason: SkipReason,
    ) -> Self {
        let candidate_traces = candidates
            .iter()
            .enumerate()
            .map(|(index, candidate)| CandidateTrace {
                connector: candidate.connector.clone(),
                original_rank: index + 1,
                final_rank: index + 1,
                cost_minor: None,
                fee_rule: None,
                cost_overflow: false,
                sr_status: SrStatus::NotEvaluated,
                success_rate: None,
                samples: None,
                status: CandidateStatus::NotEvaluated,
            })
            .collect();
        let chosen_connector = candidates.first().map(|c| c.connector.clone());
        Self {
            ordered: candidates.into_iter().map(|c| c.payload).collect(),
            trace: build_trace(
                reason.into(),
                txn.cloned(),
                policy,
                candidate_traces,
                chosen_connector,
            ),
        }
    }
}

/// Success-rate assessment of one candidate.
#[derive(Debug, Clone, Copy)]
enum Sr {
    Known(SuccessStats),
    Insufficient(SuccessStats),
    Unavailable,
}

struct Scored<C> {
    original_index: usize,
    candidate: Candidate<C>,
    quote: Quote,
    sr: Sr,
    below_floor: bool,
}

/// Ranks `candidates` for `txn`. See the crate docs for the decision boundary.
pub fn rank<C>(
    candidates: Vec<Candidate<C>>,
    txn: &TxnInput,
    fees: &FeeTable,
    stats: &StatsSnapshot,
    policy: &Policy,
) -> Decision<C> {
    let candidate_count = candidates.len();
    let scored: Vec<Scored<C>> = candidates
        .into_iter()
        .enumerate()
        .map(|(original_index, candidate)| {
            let quote = fees.quote(&candidate.connector, txn);
            let sr = assess(&candidate.connector, stats, policy);
            let below_floor =
                matches!(sr, Sr::Known(s) if s.is_below(policy.min_success_rate_bps()));
            Scored {
                original_index,
                candidate,
                quote,
                sr,
                below_floor,
            }
        })
        .collect();

    let any_priced = scored.iter().any(|s| s.quote.cost_minor().is_some());
    let any_eligible = scored.iter().any(|s| !s.below_floor);

    let (ordered, outcome) = if candidate_count < 2 {
        (scored, Outcome::SkippedSingleCandidate)
    } else if !any_eligible {
        (scored, Outcome::AllBelowFloor)
    } else {
        // The floor applies whether or not there is pricing: below-floor candidates always go
        // last, in their original relative order (`partition` is order-preserving).
        let (mut eligible, below): (Vec<_>, Vec<_>) =
            scored.into_iter().partition(|s| !s.below_floor);
        // Cost is the primary signal: without any price, eligible candidates keep their original
        // order rather than being re-sorted by success rate.
        if any_priced {
            eligible.sort_by(compare_eligible); // stable
        }
        let mut ordered = eligible;
        ordered.extend(below);

        let changed = ordered
            .iter()
            .enumerate()
            .any(|(position, s)| s.original_index != position);
        let outcome = match (any_priced, changed) {
            (false, true) => Outcome::FloorOnly,
            (false, false) => Outcome::SkippedNoPricing,
            (true, _) if matches!(stats, StatsSnapshot::Unavailable) => Outcome::StatsUnavailable,
            (true, true) => Outcome::Reranked,
            (true, false) => Outcome::Unchanged,
        };
        (ordered, outcome)
    };

    finish(ordered, outcome, txn, policy)
}

fn assess(connector: &ConnectorName, stats: &StatsSnapshot, policy: &Policy) -> Sr {
    match stats {
        StatsSnapshot::Unavailable => Sr::Unavailable,
        StatsSnapshot::Available(by_connector) => {
            let counts = by_connector.get(connector).copied().unwrap_or_default();
            if counts.total() >= policy.min_samples() {
                Sr::Known(counts)
            } else {
                Sr::Insufficient(counts)
            }
        }
    }
}

/// Priced before unpriced, then cheaper first, then higher known success rate (a known rate
/// beats an unknown one), then original position. Deterministic: no two candidates compare equal
/// because original positions are unique.
fn compare_eligible<C>(a: &Scored<C>, b: &Scored<C>) -> Ordering {
    let unpriced = |s: &Scored<C>| s.quote.cost_minor().is_none();
    unpriced(a)
        .cmp(&unpriced(b))
        .then_with(|| a.quote.cost_minor().cmp(&b.quote.cost_minor()))
        .then_with(|| match (a.sr, b.sr) {
            (Sr::Known(sa), Sr::Known(sb)) => sb.cmp_rate(&sa),
            (Sr::Known(_), _) => Ordering::Less,
            (_, Sr::Known(_)) => Ordering::Greater,
            _ => Ordering::Equal,
        })
        .then_with(|| a.original_index.cmp(&b.original_index))
}

fn finish<C>(
    ordered: Vec<Scored<C>>,
    outcome: Outcome,
    txn: &TxnInput,
    policy: &Policy,
) -> Decision<C> {
    let chosen_connector = ordered.first().map(|s| s.candidate.connector.clone());
    let mut payloads = Vec::with_capacity(ordered.len());
    let mut candidate_traces = Vec::with_capacity(ordered.len());

    for (position, scored) in ordered.into_iter().enumerate() {
        let (sr_status, counts) = match scored.sr {
            Sr::Known(s) => (SrStatus::Known, Some(s)),
            Sr::Insufficient(s) => (SrStatus::Insufficient, Some(s)),
            Sr::Unavailable => (SrStatus::Unavailable, None),
        };
        candidate_traces.push(CandidateTrace {
            connector: scored.candidate.connector,
            original_rank: scored.original_index + 1,
            final_rank: position + 1,
            cost_minor: scored.quote.cost_minor(),
            fee_rule: scored.quote.rule().map(str::to_owned),
            cost_overflow: matches!(scored.quote, Quote::Overflow { .. }),
            sr_status,
            success_rate: counts.and_then(|s| s.rate()),
            samples: counts.map(|s| s.total()),
            status: if scored.below_floor {
                CandidateStatus::BelowFloor
            } else {
                CandidateStatus::Eligible
            },
        });
        payloads.push(scored.candidate.payload);
    }

    Decision {
        ordered: payloads,
        trace: build_trace(
            outcome,
            Some(txn.clone()),
            policy,
            candidate_traces,
            chosen_connector,
        ),
    }
}

fn build_trace(
    outcome: Outcome,
    input: Option<TxnInput>,
    policy: &Policy,
    candidates: Vec<CandidateTrace>,
    chosen_connector: Option<ConnectorName>,
) -> DecisionTrace {
    DecisionTrace {
        trace_version: TRACE_VERSION,
        outcome,
        input,
        policy: PolicyTrace {
            min_success_rate: policy.min_success_rate(),
            min_samples: policy.min_samples(),
        },
        candidates,
        chosen_connector,
    }
}
