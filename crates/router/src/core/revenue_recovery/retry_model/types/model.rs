use hyperswitch_domain_models::revenue_recovery::retry_stats::RevenueRecoveryRetryStats;
use time::PrimitiveDateTime;

use super::ladder::{ScheduleDecision, StaticLadderProgress, StaticLadderRole, StaticLadderTime};

/// A retry model: given what is known about an invoice's card, the time its next retry runs at. A
/// model does no I/O: the framework gathers its inputs, falls back to the cascading ladder when it
/// has no time, and records the outcome.
pub trait RetryModel {
    /// What the static ladder is to this model's time. The framework reads the ladder only for a
    /// model that takes it as a ceiling.
    fn static_ladder_role(&self) -> StaticLadderRole;

    /// The model's time for the next retry, and the decision it settles on.
    fn decide_retry_time(&self, inputs: &RetryModelInputs<'_>) -> RetryModelAnswer;
}

/// What a retry model decides from.
pub struct RetryModelInputs<'a> {
    /// Success stats of the invoice card's cluster, or why there are none.
    pub stats: &'a ClusterStats,
    /// The static ladder's time for the next rung, or why there is none.
    pub static_time: StaticLadderTime,
    pub static_ladder_progress: &'a StaticLadderProgress,
    /// Days left in the invoice's grace window.
    pub remaining_grace_days: u32,
    /// Retries the invoice has left.
    pub remaining_budget: u32,
    pub settings: RetryModelSettings,
}

/// The model tunables of the deployment.
#[derive(Clone, Copy, Debug)]
pub struct RetryModelSettings {
    pub default_retry_hour_utc: u8,
    pub exploration_floor: f64,
    pub tie_tolerance: f64,
}

/// The success stats a model decides from, as the lookup for the invoice's card found them.
pub enum ClusterStats {
    /// The stats of the card's cluster, or of its error code alone when the cluster has none.
    Found(Box<RevenueRecoveryRetryStats>),
    /// The card's last failure has no standardised error code, so it has no cluster.
    NoErrorCode,
    /// No retry outcome is recorded yet for the cluster or for its error code.
    NothingRecordedYet,
    /// The stats store failed.
    LookupFailed,
}

/// What a retry model gives back.
pub struct RetryModelAnswer {
    /// The model's own time, before any ladder rule.
    pub model_time: ModelTime,
    /// The time the model settles on once the ladder rule is applied.
    pub decision: ModelDecision,
}

/// The model's own time for the next retry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelTime {
    At(PrimitiveDateTime),
    Declined(DeclineReason),
}

/// Why a model gave no time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeclineReason {
    /// There are no stats for the card to decide from.
    NoStats,
    /// The grace window has no day after today.
    NoDayLeftInGrace,
    /// The invoice has no retries left.
    NoRetriesLeft,
    /// The draw landed on no day in the window.
    NoDayDrawn,
}

/// The time a model settles on, with its source and the ladder position to carry back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelDecision {
    Scheduled(ScheduleDecision),
    /// Neither the model nor the static ladder has a time, so the cascading fallback decides.
    LeftToFallback,
}

/// Every model the framework can run. A model that is not a day-slot model gets a variant of its
/// own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetryModelKind {
    /// Picks a day from the weekday and month-day success stats of the card's cluster, and an
    /// hour from its hour-of-day stats.
    DaySlot(RetryModelVariant),
}

/// What gives an invoice its retry time under the Smart algorithm, chosen by the flags.
pub enum RetryModelSelection {
    /// Neither A/B routing nor adaptive retry is on: the decider gives each card's time.
    Decider,
    /// A retry model gives the invoice's time.
    Model(SelectedRetryModel),
}

/// The retry model an invoice runs.
#[derive(Clone, Copy, Debug)]
pub enum SelectedRetryModel {
    /// Enrolled in A/B routing at the invoice level: the arm saved on the invoice.
    Assigned(common_enums::RevenueRecoveryABAlgorithm),
    /// Enrolled in A/B routing at the attempt level: the arm picked for this decision by the error
    /// code of the invoice card's last failure.
    AssignedToAttempt(common_enums::RevenueRecoveryABAlgorithm),
    /// Outside A/B routing, with adaptive retry on: the baseline.
    Unenrolled,
}

impl SelectedRetryModel {
    /// The model's name in metrics and logs: the arm, or `unenrolled`.
    pub fn label(&self) -> String {
        match self.ab_algorithm() {
            Some(algorithm) => algorithm.to_string(),
            None => "unenrolled".to_string(),
        }
    }

    /// The A/B arm this decision runs, for an invoice enrolled in A/B routing.
    pub fn ab_algorithm(&self) -> Option<common_enums::RevenueRecoveryABAlgorithm> {
        match self {
            Self::Assigned(algorithm) | Self::AssignedToAttempt(algorithm) => Some(*algorithm),
            Self::Unenrolled => None,
        }
    }

    /// The A/B arm to keep on the invoice: the arm at the invoice level, and none at the attempt
    /// level, where an arm on the invoice would route it at the invoice level.
    pub fn assigned_ab_algorithm(&self) -> Option<common_enums::RevenueRecoveryABAlgorithm> {
        match self {
            Self::Assigned(algorithm) => Some(*algorithm),
            Self::AssignedToAttempt(_) | Self::Unenrolled => None,
        }
    }

    /// The level the arm is assigned at, for an invoice enrolled in A/B routing.
    pub fn assignment_level(
        &self,
    ) -> Option<common_enums::RevenueRecoveryAlgorithmAssignmentLevel> {
        match self {
            Self::Assigned(_) => {
                Some(common_enums::RevenueRecoveryAlgorithmAssignmentLevel::Invoice)
            }
            Self::AssignedToAttempt(_) => {
                Some(common_enums::RevenueRecoveryAlgorithmAssignmentLevel::Attempt)
            }
            Self::Unenrolled => None,
        }
    }
}

/// How the day-of-week and day-of-month signals are folded into one weight per candidate day.
/// Both take a `max` of the two axes; they differ in whether the axes are rescaled first.
///
/// Softmaxing each axis before the max makes each one sum to 1 across the candidate days, so the
/// two are comparable whatever their raw spread. Taking the max first skips that, so the axis
/// carrying larger raw scores wins on scale alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DayCombine {
    /// Softmax each axis over the candidate days, then take the elementwise max.
    MaxAtSoftmax,
    /// Take the elementwise max of the raw scores, then softmax once.
    MaxAtScore,
}

/// How one day is drawn from the per-day weights.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DaySelection {
    /// Per-day Bernoulli walk with the runway guard. Consumes the weights' MAGNITUDES.
    PerTick,
    /// Systematic πps: draw a whole schedule, act on its soonest day. Rank-only — magnitudes are
    /// discarded, so any monotone transform of the weights yields an identical draw.
    SystematicK,
}

/// Which combine, which sampler and what the static ladder is to the result. Independent axes on
/// purpose: a combine change, a sampler change and a scheduling-rule change are separately
/// attributable only if they can be varied separately.
///
/// Public because the arm an invoice gets is an experiment-assignment decision, which belongs above
/// this layer — this module only executes the variant it is handed. `Default` is the baseline an
/// invoice runs when nothing selects otherwise; it is NOT the same as the control arm, which is
/// pinned separately in the model registry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetryModelVariant {
    pub combine: DayCombine,
    pub selection: DaySelection,
    pub ladder: StaticLadderRole,
}

/// The pairing production ran before systematic sampling landed, which is what an invoice outside
/// the experiment gets. Not the control arm, which is pinned separately.
impl Default for RetryModelVariant {
    fn default() -> Self {
        Self {
            combine: DayCombine::MaxAtSoftmax,
            selection: DaySelection::PerTick,
            ladder: StaticLadderRole::Ceiling,
        }
    }
}
