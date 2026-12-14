use super::ladder::StaticLadderRole;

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
/// pinned separately in the `From` impl below.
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

/// The experiment arm an invoice was assigned, resolved to the pair of choices that actually run.
///
/// This is the only place the experiment taxonomy meets the retry model, which is why the match is
/// exhaustive with no `_` arm: a new arm added upstream must fail to compile here rather than fall
/// through to some other pairing and quietly produce an experiment that measures nothing.
///
/// Every arm spells its pairing out rather than deferring to `Default`. An arm is persisted on the
/// invoice and replayed across its retries, so one that tracked the default would switch algorithm
/// mid-recovery the moment the default moved.
impl From<common_enums::RevenueRecoveryABAlgorithm> for RetryModelVariant {
    fn from(algorithm: common_enums::RevenueRecoveryABAlgorithm) -> Self {
        match algorithm {
            common_enums::RevenueRecoveryABAlgorithm::AdaptiveRetry => Self {
                combine: DayCombine::MaxAtSoftmax,
                selection: DaySelection::PerTick,
                ladder: StaticLadderRole::Standby,
            },
            common_enums::RevenueRecoveryABAlgorithm::HybridAdaptiveRetry => Self {
                combine: DayCombine::MaxAtSoftmax,
                selection: DaySelection::PerTick,
                ladder: StaticLadderRole::Ceiling,
            },
            common_enums::RevenueRecoveryABAlgorithm::SystematicKMaxAtSoftmax => Self {
                combine: DayCombine::MaxAtSoftmax,
                selection: DaySelection::SystematicK,
                ladder: StaticLadderRole::Standby,
            },
            common_enums::RevenueRecoveryABAlgorithm::SystematicKMaxAtScore => Self {
                combine: DayCombine::MaxAtScore,
                selection: DaySelection::SystematicK,
                ladder: StaticLadderRole::Standby,
            },
        }
    }
}
