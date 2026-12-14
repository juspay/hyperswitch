use hyperswitch_domain_models::revenue_recovery::retry_stats_document::StatsDocument;
use time::PrimitiveDateTime;

use super::ladder::{ScheduleDecision, StaticLadderProgress, StaticLadderRole};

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
    /// Success stats of the invoice card's cluster, or of its error code alone when the cluster has
    /// none. `None` when the card has no standardised error code, nothing is recorded yet, or the
    /// lookup failed.
    pub stats: Option<&'a StatsDocument>,
    /// The static ladder's time for the next rung, read only for a model that takes the ladder as
    /// a ceiling, and only while the profile's hybrid allowance has that rung.
    pub static_time: Option<PrimitiveDateTime>,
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

/// What a retry model gives back.
pub struct RetryModelAnswer {
    /// The model's own time, before any ladder rule. `None` when the model declined.
    pub model_time: Option<PrimitiveDateTime>,
    /// The time the model settles on, with its source and the ladder position to carry back.
    /// `None` when it has no time, which leaves the invoice to the cascading fallback.
    pub decision: Option<ScheduleDecision>,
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
    /// Enrolled in A/B routing: the arm saved on the invoice.
    Assigned(common_enums::RevenueRecoveryABAlgorithm),
    /// Outside A/B routing, with adaptive retry on: the baseline.
    Unenrolled,
}

impl SelectedRetryModel {
    /// The model's name in metrics and logs: the arm, or `unenrolled`.
    pub fn label(&self) -> String {
        match self {
            Self::Assigned(algorithm) => algorithm.to_string(),
            Self::Unenrolled => "unenrolled".to_string(),
        }
    }

    /// The A/B arm, for an invoice enrolled in A/B routing.
    pub fn assigned_ab_algorithm(&self) -> Option<common_enums::RevenueRecoveryABAlgorithm> {
        match self {
            Self::Assigned(algorithm) => Some(*algorithm),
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
