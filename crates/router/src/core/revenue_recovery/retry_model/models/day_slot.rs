use std::collections::BTreeMap;

use hyperswitch_domain_models::revenue_recovery::retry_stats_document::{
    SlotCounter, StatsDocument,
};
use router_env::{instrument, logger};
use time::PrimitiveDateTime;

use crate::core::revenue_recovery::retry_model::types::{
    ladder::{
        ScheduleDecision, ScheduleSource, StaticLadderProgress, StaticLadderRole, StaticLadderTime,
    },
    model::{
        ClusterStats, DayCombine, DaySelection, DeclineReason, ModelDecision, ModelTime,
        RetryModel, RetryModelAnswer, RetryModelInputs, RetryModelVariant,
    },
};

/// The day-slot model: a day from the weekday and month-day success stats of the card's cluster
/// and an hour from its hour-of-day stats, then the static ladder's rule for the variant.
impl RetryModel for RetryModelVariant {
    fn static_ladder_role(&self) -> StaticLadderRole {
        self.ladder
    }

    fn decide_retry_time(&self, inputs: &RetryModelInputs<'_>) -> RetryModelAnswer {
        let model_time = match inputs.stats {
            ClusterStats::Found(record) => compute_predicted_retry_time(
                &record.stats,
                inputs.remaining_budget,
                inputs.remaining_grace_days,
                inputs.settings.default_retry_hour_utc,
                *self,
                inputs.settings.exploration_floor,
                inputs.settings.tie_tolerance,
            ),
            ClusterStats::NoErrorCode
            | ClusterStats::NothingRecordedYet
            | ClusterStats::LookupFailed => ModelTime::Declined(DeclineReason::NoStats),
        };
        let decision = decide_next_retry(
            inputs.static_ladder_progress,
            self.ladder,
            model_time,
            inputs.static_time,
        );

        RetryModelAnswer {
            model_time,
            decision,
        }
    }
}

/// Pick the next retry time under the role the variant assigns the static ladder. When neither the
/// model nor the ladder has a time, the invoice is left to the cascading fallback.
///
/// Under `Standby` the model's time stands and the ladder is not consulted, so no static time is
/// read for it. Under `Ceiling` the earlier calendar day wins and a tie goes to the ladder, since
/// it already covers that day. Only the static branch spends a rung.
fn decide_next_retry(
    static_ladder_progress: &StaticLadderProgress,
    ladder: StaticLadderRole,
    model_time: ModelTime,
    static_time: StaticLadderTime,
) -> ModelDecision {
    let queried_rung = static_ladder_progress.next_rung();
    let keep_rung_for_model = |model_time| {
        ModelDecision::Scheduled(ScheduleDecision::keep_rung(
            static_ladder_progress,
            model_time,
            ScheduleSource::Model,
        ))
    };
    let spend_rung_for_ladder = |static_time| {
        ModelDecision::Scheduled(ScheduleDecision::spend_rung(queried_rung, static_time))
    };

    match (ladder, static_time, model_time) {
        (StaticLadderRole::Standby, _, ModelTime::At(model_time)) => {
            keep_rung_for_model(model_time)
        }

        (
            StaticLadderRole::Ceiling,
            StaticLadderTime::At(static_time),
            ModelTime::At(model_time),
        ) if model_time.date() < static_time.date() => keep_rung_for_model(model_time),
        (StaticLadderRole::Ceiling, StaticLadderTime::At(static_time), _) => {
            spend_rung_for_ladder(static_time)
        }
        (StaticLadderRole::Ceiling, _, ModelTime::At(model_time)) => {
            keep_rung_for_model(model_time)
        }

        (_, _, ModelTime::Declined(_)) => ModelDecision::LeftToFallback,
    }
}

// ---------------------------------------------------------------------------
// Retry-time prediction — the data-driven half of the Cascading strategy.
//
// Given a cluster's day-of-week / day-of-month / hour-of-day success stats (`StatsDocument`), the
// remaining retry budget, and the grace window, it returns the datetime to retry on. The caller
// takes this time as it stands; the MIT cascading ladder covers only the decisions this
// declines.
//
// The DAY is produced by two independently selectable stages — see `RetryModelVariant`: a COMBINE
// folding the weekday and month-day signals into one weight per candidate day, and a SELECTION
// drawing one day from those weights. The HOUR always uses the per-tick walk.
//
// Gives a time whenever the grace window has at least one retriable day, and declines only
// when the window is empty (`grace_days <= 1` — no future day to retry on). WITHIN a non-empty window
// the pick never fails: Laplace smoothing gives every slot a defined estimate, and both samplers
// always land on a day — the runway guard forces one for per-tick, and `Σπ = budget ≥ 1` puts at
// least one probe on the line for systematic-k.
//
// INDEXING (must match `retry_stats_document::EventSlots::from_utc`, which is how the stats are
// recorded):
//   * dow: `weekday().number_days_from_monday()`  →  MONDAY = 0 .. Sunday = 6
//   * dom: `day() - 1`                            →  0-indexed (0 = the 1st)
//   * hod: `hour()`                               →  0 .. 23 (UTC)
// ---------------------------------------------------------------------------

/// Clip C_ij to [CLIP, 1-CLIP] so near-certain comparisons don't send logit to +/- infinity.
const CLIP: f64 = 1e-4;
/// Max candidate-window length. Beyond ~a month the window only repeats weekday/month-day slots that
/// are already represented (all 7 weekdays — and all month-days except when the window spans February),
/// so a longer grace adds little new signal; this caps the work and guards a config typo. NOTE: the cap
/// is a behavior change (a grace > 31 can never propose days 32+), so it's logged where it triggers.
const MAX_GRACE_DAYS: u32 = 31;

/// Laplace-smoothed success rate: p̂ = (k+1)/(n+2). Callers must pass a well-formed counter (k ≤ n);
/// `slot_scores` DROPS corrupt `k > n` slots before this runs, so p̂ ∈ (0,1) strictly and `se` never
/// takes the sqrt of a negative. (Do NOT clamp k→n here — that reads as "all succeeded" and would make
/// a corrupt slot the best in the cluster; dropping degrades it to "no data" instead.)
// `u64 -> f64` has no lossless or checked conversion in std (no `From`/`TryFrom` for floats), so `as`
// is the only option — and it is EXACT for counts up to 2^53 (~9e15), far beyond any real retry tally.
#[allow(clippy::as_conversions)]
fn p_hat(c: SlotCounter) -> f64 {
    (c.k as f64 + 1.0) / (c.n as f64 + 2.0)
}

/// Beta-posterior standard deviation: SE = sqrt(p̂(1-p̂)/(n+3)).
#[allow(clippy::as_conversions)]
fn se(c: SlotCounter) -> f64 {
    let p = p_hat(c);
    (p * (1.0 - p) / (c.n as f64 + 3.0)).sqrt()
}

/// Standard normal cumulative distribution function: `Φ(x) = P(Z ≤ x)` for a standard normal
/// `Z ~ N(0, 1)` — the probability a bell-curve draw falls at or below `x`.
///
/// This is how [`slot_scores`] turns a rate gap into a confidence. Given two slots' Laplace rates
/// (`p̂ᵢ`, `p̂ⱼ`) and standard errors (`SEᵢ`, `SEⱼ`), `Φ((p̂ᵢ − p̂ⱼ) / √(SEᵢ² + SEⱼ²))` is the
/// probability that slot *i*'s TRUE success rate exceeds slot *j*'s — a big, well-separated lead
/// approaches 1, a shaky lead sits near 0.5. So it measures how *confidently* one slot beats
/// another, not just whether its point estimate is higher.
///
/// Uses the standard identity `Φ(x) = ½·(1 + erf(x/√2))` with `libm::erf` — a full-precision,
/// Rust-team-maintained error function (`std` has no stable `erf`).
fn normal_cdf(x: f64) -> f64 {
    0.5 * (1.0 + libm::erf(x / std::f64::consts::SQRT_2))
}

fn logit(c: f64) -> f64 {
    let c = c.clamp(CLIP, 1.0 - CLIP);
    (c / (1.0 - c)).ln()
}

/// Per-slot confidence score = average over the OTHER present slots of
/// `logit( P(this slot's true rate > that slot's true rate) )`.
///
/// `StatsDocument` stores each family as a fixed-length array, so the slot index IS the array
/// index — out-of-domain keys are impossible by construction. Two exclusions:
///  * `n == 0` — never attempted: excluded exactly like an absent slot (NOT treated as a
///    0.5-prior, which would beat real low-rate slots).
///  * `k > n`  — corrupt counters: dropped so garbage can't pollute real slots' scores as a peer.
fn slot_scores(slots: &[SlotCounter]) -> BTreeMap<u8, f64> {
    // Corrupt counters (k > n) are untrustworthy — exclude them from SCORING. This does NOT skip the
    // retry: the corrupt slot's days stay in the candidate window and still get picked, just at the
    // neutral "no data" weight (exp(0)=1) instead of a fabricated score. So even an all-corrupt cluster
    // still retries — uniformly, no preference — rather than being steered by garbage. (Do NOT clamp
    // k→n: that reads as "all succeeded" and lets a corrupt slot dominate the real ones.)
    // Logged at debug (not warn): a stale bad counter would otherwise fire per slot, per invoice,
    // forever — alert fatigue, no new info. TODO: emit a corrupt-slot metric as the durable signal.
    let corrupt: Vec<usize> = slots
        .iter()
        .enumerate()
        .filter(|(_, c)| c.k > c.n)
        .map(|(i, _)| i)
        .collect();
    if !corrupt.is_empty() {
        logger::debug!(
            slots = ?corrupt,
            "retry_stats: corrupt slot counters (k > n) excluded from scoring"
        );
    }
    let scored: Vec<(u8, f64, f64)> = slots
        .iter()
        .enumerate()
        .filter(|(_, c)| c.n > 0 && c.k <= c.n)
        .filter_map(|(i, c)| u8::try_from(i).ok().map(|i| (i, p_hat(*c), se(*c))))
        .collect();
    let mut out = BTreeMap::new();
    for &(i, pi, sei) in &scored {
        let mut sum = 0.0;
        let mut cnt = 0.0;
        for &(j, pj, sej) in &scored {
            if i == j {
                continue;
            }
            // denom > 0 always: Laplace smoothing keeps every scored slot's SE strictly positive.
            let denom = (sei * sei + sej * sej).sqrt();
            let c = normal_cdf((pi - pj) / denom);
            sum += logit(c);
            cnt += 1.0;
        }
        out.insert(i, if cnt > 0.0 { sum / cnt } else { 0.0 });
    }
    out
}

/// Which signal won the `max` for a candidate day. Carried through the pick so the log can name it
/// without re-deriving. `Tie` = both axes equal (e.g. a cold cluster: both uniform).
#[derive(Clone, Copy, Debug)]
enum DayAxis {
    Dow,
    Dom,
    Tie,
}

impl DayAxis {
    fn as_str(self) -> &'static str {
        match self {
            Self::Dow => "dow",
            Self::Dom => "dom",
            Self::Tie => "tie",
        }
    }
}

/// Why `pick_index` landed on the index it returned — so the caller can attribute the pick honestly
/// (a forced or exhausted pick must NOT be logged as if the weights drove it). `Weights` carries the
/// chosen item's tag, resolved AT pick time so the caller never re-indexes to find it.
#[derive(Clone, Copy, Debug)]
enum PickDriver<T> {
    Weights(T),  // the weights drove the choice; carries the chosen item's tag
    RunwayGuard, // forced fire: budget >= remaining candidates (spends the budget before the window ends)
}

impl PickDriver<DayAxis> {
    /// Log label: the winning axis when the weights drove the pick, else the forced-pick reason.
    fn label(self) -> &'static str {
        match self {
            Self::Weights(axis) => axis.as_str(),
            Self::RunwayGuard => "runway_guard",
        }
    }
}

/// Per-tick probabilistic pick over an ordered list of non-negative WEIGHTS, with the runway guard.
/// Serves the HOUR axis; the day axis draws its whole schedule at once via `select_systematic_k_day`.
/// Fires index k with probability `min(budget · weight_k / remaining_weight, 1)` (remaining_weight
/// via a suffix-sum); `budget >= remaining` forces a fire. Weights need not be normalized — only
/// their ratios matter. `tags` runs parallel to `weights`; the chosen index's tag rides back inside
/// `PickDriver::Weights`, so the caller never re-indexes to recover it. Returns the chosen index and
/// WHY (see `PickDriver`), or `None` when nothing fires — an empty list, or a run where every tick
/// missed. With `budget >= 1` the runway guard forces the last index to fire, so `None` means "no
/// candidate to schedule" (empty list or `budget == 0`); the caller treats it as "don't schedule".
fn pick_index<T: Copy + std::fmt::Debug>(
    weights: &[f64],
    tags: &[T],
    budget: u32,
    context: &'static str,
) -> Option<(usize, PickDriver<T>)> {
    let n = weights.len();
    if n == 0 {
        return None;
    }
    // suffix[k] = weights[k] + … + weights[n-1], accumulated over the reversed slice (no indexing).
    let suffix: Vec<f64> = {
        let mut acc = 0.0;
        let mut sums: Vec<f64> = weights
            .iter()
            .rev()
            .map(|&w| {
                acc += w;
                acc
            })
            .collect();
        sums.reverse();
        sums
    };
    let budget_slots = usize::try_from(budget).unwrap_or(usize::MAX);
    for (k, ((&w, &s), &tag)) in weights
        .iter()
        .zip(suffix.iter())
        .zip(tags.iter())
        .enumerate()
    {
        let remaining = n - k;
        let guard = budget_slots >= remaining; // runway guard forces the fire
        let p = if guard {
            1.0
        } else {
            (f64::from(budget) * w / s).min(1.0)
        };
        // Draw into a variable so the per-step decision is fully logged.
        let draw = common_utils::generate_random_f64_unit();
        let fired = draw < p;
        logger::debug!(
            context = context,
            index = k,
            tag = ?tag,
            weight = w,
            remaining_weight = s,
            guard = guard,
            fire_probability = p,
            rand_draw = draw,
            fired = fired,
            "retry model: pick step"
        );
        if fired {
            return Some((
                k,
                if guard {
                    PickDriver::RunwayGuard
                } else {
                    PickDriver::Weights(tag)
                },
            ));
        }
    }
    logger::debug!(
        context = context,
        "retry model: pick exhausted — no step fired (budget 0); no candidate to schedule"
    );
    None
}

/// Pick the hour the SAME way as days: per-tick over hours 0..23 with budget 1 (exactly one hour).
/// Missing hours score 0. Falls back to the caller-supplied `default_hour` when there is no USABLE
/// hour data — guard on the SCORED slots, not the raw counters, so all-corrupt counters still fall
/// back (an all-zero array yields empty scores too, so this one check covers all no-data shapes).
fn pick_hour(hod: &[SlotCounter], default_hour: u8) -> u8 {
    let scores = slot_scores(hod);
    if scores.is_empty() {
        // Without this the chosen hour is indistinguishable from one the model actually picked,
        // since a real pick can land on the default hour too.
        logger::debug!(
            default_hour = default_hour,
            "retry model: no usable hour-of-day history — falling back to the configured hour"
        );
        return default_hour;
    }
    let hours: Vec<u8> = (0u8..24).collect();
    let weights: Vec<f64> = hours
        .iter()
        .map(|&h| scores.get(&h).copied().unwrap_or(0.0).exp())
        .collect();
    // budget 1 over a non-empty list => the runway guard always fires (never None); the fallback to
    // default_hour is a defensive floor. `hours[idx]` IS the hour (a u8), fetched via `get` — no cast.
    pick_index(&weights, &hours, 1, "hour")
        .and_then(|(idx, _)| hours.get(idx).copied())
        .unwrap_or(default_hour)
}

/// Softmax `xs` (numerically stabilized by subtracting the max). `xs` is non-empty here.
fn softmax(xs: &[f64]) -> Vec<f64> {
    let m = xs.iter().copied().fold(f64::MIN, f64::max);
    let exps: Vec<f64> = xs.iter().map(|x| (x - m).exp()).collect();
    let z: f64 = exps.iter().sum();
    exps.iter().map(|e| e / z).collect()
}

/// THE COMBINE SEAM. Fold the day-of-week and day-of-month signals into one weight per candidate day.
///
/// Both variants say "this day is good if either its weekday OR its month-day is historically good";
/// they differ in whether the two axes are put on a common footing before the `max` (see
/// [`DayCombine`]). Shared trade-off: `max` optimism — a day strong on one axis but weak on the other
/// is picked on its strong side. A better combine (sum-of-logits, posterior sampling) changes ONLY
/// this function.
///
/// The softmax is kept in both arms even though `SystematicK` discards magnitudes, because
/// `PerTick` does not: the weights must be well-formed for whichever sampler runs.
///
/// Returns per-day `(weight, winning_axis)`; the winner lets the caller log which signal drove a pick.
/// Note the winner is decided on whatever the `max` compared, so it is NOT comparable across
/// variants — the same day can report a different axis under each.
fn combine_day_weight(
    dates: &[time::Date],
    dow: &BTreeMap<u8, f64>,
    dom: &BTreeMap<u8, f64>,
    combine: DayCombine,
) -> (Vec<f64>, Vec<DayAxis>) {
    let dow_sc: Vec<f64> = dates
        .iter()
        .map(|d| {
            dow.get(&d.weekday().number_days_from_monday())
                .copied()
                .unwrap_or(0.0)
        })
        .collect();
    let dom_sc: Vec<f64> = dates
        .iter()
        .map(|d| dom.get(&d.day().saturating_sub(1)).copied().unwrap_or(0.0))
        .collect();

    // Whichever pair the `max` compares — normalized per axis, or raw — decides both the weight and
    // the attributed axis.
    let (weekday_values, month_day_values) = match combine {
        DayCombine::MaxAtSoftmax => (softmax(&dow_sc), softmax(&dom_sc)),
        DayCombine::MaxAtScore => (dow_sc, dom_sc),
    };

    let (maxed, winners): (Vec<f64>, Vec<DayAxis>) = weekday_values
        .iter()
        .zip(month_day_values.iter())
        .map(|(&weekday, &month_day)| {
            let winner = if month_day > weekday {
                DayAxis::Dom
            } else if weekday > month_day {
                DayAxis::Dow
            } else {
                DayAxis::Tie // both axes equal (e.g. a cold cluster: both uniform) — neither "won"
            };
            (weekday.max(month_day), winner)
        })
        .unzip();

    let weights = match combine {
        DayCombine::MaxAtSoftmax => maxed, // already per-axis probabilities
        DayCombine::MaxAtScore => softmax(&maxed),
    };
    (weights, winners)
}

/// Per-day values → inclusion probabilities. Exact optimum of
///
/// ```text
///   maximise   Σ πᵢ·vᵢ      (spend the budget on the best days)
///   subject to Σ πᵢ = k     (spend it exactly)
///              πᵢ ≤ 1       (a day cannot be retried twice)
///              πᵢ ≥ ε       (every day stays reachable)
/// ```
///
/// The optimum is a greedy pour, no solver: floor every day at ε, then raise days to 1.0 in
/// descending value order until the budget runs out.
///
/// Two guards below fail SILENTLY if removed — the vector still sums to k and still yields k days:
///  * **ε capped at k/n.** Above it the problem is infeasible and the pour emits NEGATIVE
///    probabilities, breaking the monotone cumulative sum `systematic_sample` binary-searches.
///  * **Days within `tie_tolerance` split their share.** Ranking alone breaks ties by array
///    position, giving days of equal value wildly different probabilities. Splitting leaves the
///    group total untouched.
fn inclusion_probabilities(
    values: &[f64],
    budget: u32,
    epsilon: f64,
    tie_tolerance: f64,
) -> Vec<f64> {
    let n = values.len();
    if n == 0 {
        return Vec::new();
    }
    // `usize -> f64`. std offers no `From`/`TryFrom` here (a 64-bit `usize` exceeds f64's exact
    // range), and routing through `u32` would be WORSE than the cast: the fallback for an
    // out-of-range count returns a wrong magnitude, where `as` stays exact to 2^53 and merely
    // rounds beyond it. `n` is a candidate-day count, capped at `MAX_GRACE_DAYS` (31).
    #[allow(clippy::as_conversions)]
    let n_f = n as f64;
    // πᵢ ≤ 1 caps the total at n, so a budget wider than the window can only spend n — every day
    // pinned at 1.0, which is the old runway guard arrived at by arithmetic rather than by a rule.
    let k = f64::from(budget).min(n_f);
    let eps = epsilon.clamp(0.0, k / n_f);

    let mut pi = vec![eps; n];
    let mut remaining = k - eps * n_f;

    // (day index, value), best first. Carrying the value means neither the sort nor the grouping
    // below looks anything up again. `total_cmp` orders floats outright where `partial_cmp` has no
    // answer for NaN; `.reverse()` makes it descending.
    let mut ranked: Vec<(usize, f64)> = values.iter().copied().enumerate().collect();
    ranked.sort_by(|(_, value), (_, other_value)| value.total_cmp(other_value).reverse());

    for &(day, _) in &ranked {
        if remaining <= 1e-12 {
            break;
        }
        if let Some(slot) = pi.get_mut(day) {
            let take = (1.0 - eps).min(remaining);
            *slot += take;
            remaining -= take;
        }
    }

    // Split each tied group's share equally over its members (see the doc comment above). `ranked`
    // is sorted by value, so tied days are adjacent and `chunk_by` hands each run over as a slice.
    for tied_days in
        ranked.chunk_by(|(_, value), (_, other_value)| (value - other_value).abs() <= tie_tolerance)
    {
        if tied_days.len() > 1 {
            let total: f64 = tied_days.iter().filter_map(|&(day, _)| pi.get(day)).sum();
            // `usize -> f64`, exact: a tied group is a subset of the window, so at most 31.
            #[allow(clippy::as_conversions)]
            let share = total / tied_days.len() as f64;
            for &(day, _) in tied_days {
                if let Some(slot) = pi.get_mut(day) {
                    *slot = share;
                }
            }
        }
    }
    pi
}

/// Pick exactly k distinct days, each with probability exactly `pi[i]` — one uniform draw, one pass.
///
/// Lay the probabilities end to end on a line. They sum to k, so the line is exactly k units long;
/// take probes at `u, u+1, … u+(k−1)` and keep whichever day's segment each probe lands in.
///
/// Both guarantees are geometric, not statistical — they hold on every single draw, not on average:
///  * **exactly k distinct days** — the last probe sits at `u+k−1 < k`, so all k land on the line;
///    probes are exactly 1 apart and no segment exceeds length 1 (πᵢ ≤ 1), so no two share a day.
///  * **each day at exactly πᵢ** — wrap the line onto a circle of circumference 1 and all k probes
///    map to the same point, namely `u`, which is uniform; a segment of length πᵢ therefore catches
///    a probe with probability exactly πᵢ.
///
/// `order` lays the segments down shuffled, REDRAWN PER CALL. It changes neither guarantee (both
/// come from segment lengths) but it decides which day COMBINATIONS are reachable: in calendar
/// order a day at π = 1.00 fills a whole unit and is caught wherever `u` starts, collapsing the
/// joint distribution to a handful of schedules with many day-pairs at probability zero. A shuffle
/// computed once and reused is just a different fixed order and fixes nothing.
///
/// Numerical limit: accumulated edges drift ~1e-14, so for `u` within that of 1.0 the last probe
/// can fall past the final edge and collapse onto a taken segment, yielding k−1 days. Needs
/// `u > 1 − 1e-14` and the caller uses only the soonest day, so it is documented rather than
/// patched — the fixes for it (rescaling probes, normalising π) are what silently break G1/G2.
///
/// `probe_count` is `k`, passed rather than recovered from `Σπ`. The two are equal by construction
/// — `inclusion_probabilities` pours exactly `k` — but reading it back off the accumulated line
/// means a float round-trip, and an infinite or absurd `pi` would then produce a probe count to
/// match and loop on it. Being told how many probes to place removes that and the cast with it.
fn systematic_sample(pi: &[f64], u: f64, order: &[usize], probe_count: usize) -> Vec<usize> {
    // Right edge of each segment, accumulated along the shuffled line.
    let mut acc = 0.0;
    let edges: Vec<f64> = order
        .iter()
        .map(|&idx| {
            acc += pi.get(idx).copied().unwrap_or(0.0);
            acc
        })
        .collect();
    if edges.is_empty() {
        return Vec::new();
    }

    let mut selected: Vec<usize> = (0..probe_count)
        .filter_map(|step| {
            // `usize -> f64`, exact: `step` is bounded by `probe_count`, itself the budget.
            // Written `u + step` rather than an accumulated `+ 1.0` per probe: one rounding
            // instead of `step` of them, and the doc above records why probe arithmetic is
            // left alone.
            #[allow(clippy::as_conversions)]
            let probe = u + step as f64;
            // First segment whose right edge is strictly past the probe.
            let position = edges
                .partition_point(|&edge| edge <= probe)
                .min(edges.len().saturating_sub(1));
            order.get(position).copied()
        })
        .collect();
    // Calendar order, so the caller's "soonest" is the first. G1 already makes the days distinct;
    // the dedup covers the clamp above firing on a probe pushed past the last edge by drift.
    selected.sort_unstable();
    selected.dedup();
    selected
}

/// Choose which candidate day to schedule: draw a whole systematic-k schedule over the window, then
/// take the NEAREST day it selected.
///
/// The alternative to the per-day walk (`pick_index`), which decides a day at a time without seeing
/// the end of the window and so skips good days early, runs out of slack and hits the runway guard.
/// That guard is not patchable: at `days_remaining == budget_remaining` the constraints have one
/// feasible point. Deciding how MANY days before WHICH days makes the state unreachable, since
/// `Σπ = k` comes from the geometry of the line rather than a countdown.
///
/// Values enter only through the ranking, so magnitudes are discarded — deliberate, given the
/// upstream softmax turns small quality differences into enormous weight ratios.
///
/// NOTE — the ON-DEMAND form: the schedule is redrawn each decision and only its earliest day used.
/// Drawing once at first failure and persisting all k dates is the recommended design; on-demand
/// drifts from its promised marginals and starves the end of the window. What it costs is
/// measurability, not recovery. Upfront needs somewhere to persist the k dates and their πᵢ.
///
/// Returns the chosen index into `weights` together with its inclusion probability.
fn select_systematic_k_day(
    weights: &[f64],
    budget: u32,
    epsilon: f64,
    tie_tolerance: f64,
) -> Option<(usize, f64)> {
    if weights.is_empty() || budget == 0 {
        return None;
    }
    let pi = inclusion_probabilities(weights, budget, epsilon, tie_tolerance);

    // Redrawn per invoice — see `systematic_sample` on why a cached order fixes nothing.
    let order = common_utils::generate_random_permutation(weights.len());

    let u = common_utils::generate_random_f64_unit();
    // The same `k` the pour spends: the budget, capped by the window it has to spend it over.
    let probe_count = usize::try_from(budget)
        .unwrap_or(usize::MAX)
        .min(weights.len());
    let selected = systematic_sample(&pi, u, &order, probe_count);
    let chosen = selected.first().copied()?;
    let chosen_inclusion_probability = pi.get(chosen).copied().unwrap_or(0.0);

    logger::debug!(
        budget = budget,
        epsilon = epsilon,
        window_len = weights.len(),
        uniform_draw = u,
        scheduled_days = ?selected,
        chosen_index = chosen,
        chosen_inclusion_probability = chosen_inclusion_probability,
        "retry model: systematic-k selection"
    );

    Some((chosen, chosen_inclusion_probability))
}

/// Predict the retry datetime from cluster stats.
///
/// * `stats`      the cluster's parsed success stats (dow/dom/hod `{n,k}` counters)
/// * `budget`     retries remaining (the per-tick runway guard, and the k of systematic-k)
/// * `grace_days` grace period, in days, COUNTING the failure day (today). Retriable window = the
///                `grace_days - 1` future days, capped at 31.
/// * `default_hour` fallback hour-of-day (UTC) used when the cluster has no usable hour history
///                (from `revenue_recovery.default_retry_hour_utc` config).
///
/// The window starts on the **NEXT day** (failure day + 1), never on the failure day itself — the
/// charge just failed today, so a same-day retry is low value. That is also what keeps the result
/// in the future: nothing downstream re-checks it, and the only post-processing is a few seconds of
/// random jitter.
///
/// Declines with `NoRetriesLeft` when `budget == 0` and with `NoDayLeftInGrace` when
/// `grace_days <= 1` (no future day inside the grace period); otherwise gives a time.
/// V1 LIMITATION: a grace of 1 (today only) with retries still available is treated as "no retry"; a
/// later version will handle that edge (e.g. a same-day retry after a delay). The caller takes the
/// result as it stands, rather than bounding it by the cascading ladder.
#[instrument(skip_all)]
fn compute_predicted_retry_time(
    stats: &StatsDocument,
    budget: u32,
    grace_days: u32,
    default_hour: u8,
    variant: RetryModelVariant,
    exploration_floor: f64,
    tie_tolerance: f64,
) -> ModelTime {
    // `grace_days` COUNTS the failure day (today), which we never retry on — so the retriable window
    // is the `grace_days - 1` future days [failure_day + 1 .. failure_day + grace_days - 1]. When that
    // is empty (grace_days <= 1: no grace, or grace covers only today) there is no in-grace future day.
    // V1: decline here. A later version will handle "grace 1 but retries remain" (e.g. a same-day
    // retry after a delay) rather than skipping.
    let future_days = grace_days.saturating_sub(1);
    if future_days == 0 {
        logger::debug!(
            budget = budget,
            grace_days = grace_days,
            "retry model: declined — no future day inside the grace window (grace_days <= 1)"
        );
        return ModelTime::Declined(DeclineReason::NoDayLeftInGrace);
    }
    // No retries remaining: there is nothing to schedule. `pick_index` also finds no day on budget 0
    // (nothing fires), so this is really an early-out — it short-circuits before building the window
    // and emitting the per-day trace, and states the "no budget -> no retry" contract explicitly.
    if budget == 0 {
        logger::debug!(
            budget = budget,
            grace_days = grace_days,
            "retry model: declined — no retry budget remaining"
        );
        return ModelTime::Declined(DeclineReason::NoRetriesLeft);
    }
    let now = common_utils::date_time::now().assume_utc();
    let dow_scores = slot_scores(&stats.dow);
    let dom_scores = slot_scores(&stats.dom);

    // Cap the window at MAX_GRACE_DAYS: beyond ~a month it only repeats already-covered weekday/
    // month-day slots. Truncation is a behavior change (days beyond the cap are never proposed); log
    // at debug, not warn — it fires per invoice for a mis-configured profile and warn would spam.
    if future_days > MAX_GRACE_DAYS {
        logger::debug!(
            configured = grace_days,
            capped = MAX_GRACE_DAYS,
            "retry model: grace window capped"
        );
    }
    // future_days is capped at MAX_GRACE_DAYS (31), so this always fits usize; 0 is an unreachable
    // safe floor (would just leave the single seeded `start` day).
    let window_len = usize::try_from(future_days.min(MAX_GRACE_DAYS)).unwrap_or(0);
    let start = now.date().next_day().unwrap_or(now.date());
    let mut dates = vec![start];
    while dates.len() < window_len {
        match dates.last().and_then(|d| d.next_day()) {
            Some(next) => dates.push(next),
            None => break,
        }
    }

    logger::debug!(
        budget = budget,
        grace_days = grace_days,
        window_len = window_len,
        window_start = %start,
        default_hour = default_hour,
        exploration_floor = exploration_floor,
        tie_tolerance = tie_tolerance,
        combine = ?variant.combine,
        selection = ?variant.selection,
        "retry model: decision start"
    );

    let (day_weights, winners) =
        combine_day_weight(&dates, &dow_scores, &dom_scores, variant.combine);

    // Per-candidate-day scores: the day-of-week and day-of-month signals plus the combined weight the
    // pick is about to run on. Zipped (not indexed) over the parallel vectors.
    for ((date, &weight), &winner) in dates.iter().zip(&day_weights).zip(&winners) {
        let dow_score = dow_scores
            .get(&date.weekday().number_days_from_monday())
            .copied()
            .unwrap_or(0.0);
        let dom_score = dom_scores
            .get(&date.day().saturating_sub(1))
            .copied()
            .unwrap_or(0.0);
        logger::debug!(
            date = %date,
            weekday = date.weekday().number_days_from_monday(),
            day_of_month = date.day(),
            dow_score = dow_score,
            dom_score = dom_score,
            combined_weight = weight,
            winning_axis = winner.as_str(),
            "retry model: candidate day score"
        );
    }

    // `driver` names what settled the pick; `inclusion_probability` is only defined for the sampler
    // that computes one.
    let drawn_day = match variant.selection {
        DaySelection::PerTick => pick_index(&day_weights, &winners, budget, "day")
            .map(|(idx, pick_driver)| (idx, pick_driver.label(), None)),
        DaySelection::SystematicK => {
            select_systematic_k_day(&day_weights, budget, exploration_floor, tie_tolerance).map(
                |(idx, pi)| {
                    let axis = winners.get(idx).map_or("unknown", |axis| axis.as_str());
                    (idx, axis, Some(pi))
                },
            )
        }
    };
    let Some((day_idx, driver, day_inclusion_probability)) = drawn_day else {
        return ModelTime::Declined(DeclineReason::NoDayDrawn);
    };
    let hour = pick_hour(&stats.hod, default_hour);
    let time = time::Time::from_hms(hour, 0, 0).unwrap_or(time::Time::MIDNIGHT);

    // day_idx is always in range (both samplers index these vecs); `.get` keeps it panic-free.
    let Some(&chosen_date) = dates.get(day_idx) else {
        return ModelTime::Declined(DeclineReason::NoDayDrawn);
    };
    let chosen_weight = day_weights.get(day_idx).copied().unwrap_or(0.0);
    let retry_at = chosen_date.with_time(time).assume_offset(now.offset());

    // Final decision. The inclusion probability is logged because it is the propensity this draw was
    // made under: without it the schedule cannot be evaluated off-policy afterwards, and it cannot be
    // reconstructed at analysis time because the value surface drifts between draw and analysis.
    logger::debug!(
        chosen_day = %chosen_date,
        chosen_hour = hour,
        retry_at = %retry_at,
        combine = ?variant.combine,
        selection = ?variant.selection,
        driver = driver,
        inclusion_probability = ?day_inclusion_probability,
        weight = chosen_weight,
        "retry model: decision final"
    );

    ModelTime::At(common_utils::date_time::convert_to_pdt(retry_at))
}

#[cfg(test)]
mod retry_model_tests {
    use super::*;

    // The values the production config supplies, passed explicitly so the tests do not depend on
    // config plumbing. Kept in step with the defaults on `RevenueRecoverySettings`.
    const DEFAULT_RETRY_HOUR: u8 = 12;
    const EXPLORATION_FLOOR: f64 = 0.10;
    const TIE_TOLERANCE: f64 = 1e-4;

    fn ctr(n: u64, k: u64) -> SlotCounter {
        SlotCounter { n, k }
    }

    fn doc_with(
        dow: &[(usize, u64, u64)],
        dom: &[(usize, u64, u64)],
        hod: &[(usize, u64, u64)],
    ) -> StatsDocument {
        let mut doc = StatsDocument::default();
        for &(i, n, k) in dow {
            if let Some(slot) = doc.dow.get_mut(i) {
                *slot = ctr(n, k);
            }
        }
        for &(i, n, k) in dom {
            if let Some(slot) = doc.dom.get_mut(i) {
                *slot = ctr(n, k);
            }
        }
        for &(i, n, k) in hod {
            if let Some(slot) = doc.hod.get_mut(i) {
                *slot = ctr(n, k);
            }
        }
        doc
    }

    fn sample() -> StatsDocument {
        doc_with(
            &[(0, 1843, 512), (4, 1998, 671), (6, 987, 240)],
            &[(0, 2210, 1104), (14, 733, 156), (30, 1631, 799)],
            &[(9, 1120, 342), (10, 1345, 460), (22, 512, 108)],
        )
    }

    /// The pairing the hybrid adaptive retry arm runs, for tests that need any one variant.
    const HYBRID_ADAPTIVE_RETRY: RetryModelVariant = RetryModelVariant {
        combine: DayCombine::MaxAtSoftmax,
        selection: DaySelection::PerTick,
        ladder: StaticLadderRole::Ceiling,
    };

    /// The model's time, for a test that expects one.
    fn expect_retry_time(model_time: ModelTime) -> PrimitiveDateTime {
        match model_time {
            ModelTime::At(retry_time) => retry_time,
            ModelTime::Declined(reason) => {
                panic!("expected a retry time, but the model declined: {reason:?}")
            }
        }
    }

    fn approx(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol
    }

    // Every combine x selection x ladder-role triple. The contract tests below run over all eight,
    // because the guarantees they assert (in-window, never panics, declines only when it should)
    // must not depend on which variant an invoice was bucketed into.
    fn all_variants() -> [RetryModelVariant; 8] {
        use DayCombine::{MaxAtScore, MaxAtSoftmax};
        use DaySelection::{PerTick, SystematicK};
        use StaticLadderRole::{Ceiling, Standby};

        [
            (MaxAtSoftmax, PerTick, Standby),
            (MaxAtSoftmax, PerTick, Ceiling),
            (MaxAtSoftmax, SystematicK, Standby),
            (MaxAtSoftmax, SystematicK, Ceiling),
            (MaxAtScore, PerTick, Standby),
            (MaxAtScore, PerTick, Ceiling),
            (MaxAtScore, SystematicK, Standby),
            (MaxAtScore, SystematicK, Ceiling),
        ]
        .map(|(combine, selection, ladder)| RetryModelVariant {
            combine,
            selection,
            ladder,
        })
    }

    #[test]
    fn scores_match_hand_math() {
        let doc = sample();
        let sc = slot_scores(&doc.dow);
        let score = |slot: u8| sc.get(&slot).copied().expect("slot was scored");
        assert!(approx(score(4), 9.2103, 0.1), "score_4={}", score(4));
        assert!(approx(score(0), -2.73, 0.1), "score_0={}", score(0));
        assert!(approx(score(6), -6.48, 0.1), "score_6={}", score(6));
    }

    #[test]
    fn combine_maps_scores_to_the_right_weekday() {
        // Exercises the indexing contract (dow index = number_days_from_monday), not just the
        // `time` crate: give Monday (0) a dominant score, no month-day signal, and assert the Monday
        // date in the window wins the weight. Deterministic — combine_day_weight uses no RNG.
        let start = time::Date::from_calendar_date(2026, time::Month::August, 17)
            .expect("valid calendar date"); // a Monday
        let mut dates = vec![start];
        while dates.len() < 7 {
            let next = dates
                .last()
                .and_then(|d| d.next_day())
                .expect("next calendar day exists");
            dates.push(next);
        }
        let dow = BTreeMap::from([(0u8, 5.0)]); // Monday dominant
        let dom = BTreeMap::<u8, f64>::new(); // no month-day signal
        for combine in [DayCombine::MaxAtSoftmax, DayCombine::MaxAtScore] {
            let (weights, _) = combine_day_weight(&dates, &dow, &dom, combine);
            let argmax = weights
                .iter()
                .enumerate()
                .max_by(|(_, a), (_, b)| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
                .map(|(i, _)| i)
                .unwrap_or(0);
            let winning_date = dates.get(argmax).copied().expect("argmax within window");
            assert_eq!(
                winning_date, start,
                "{combine:?}: Monday's dominant score must make the Monday date win"
            );
            assert_eq!(winning_date.weekday().number_days_from_monday(), 0);
        }
    }

    fn window_from(year: i32, month: time::Month, day: u8, len: usize) -> Vec<time::Date> {
        let start = time::Date::from_calendar_date(year, month, day).expect("valid calendar date");
        let mut dates = vec![start];
        while dates.len() < len {
            let next = dates
                .last()
                .and_then(|d| d.next_day())
                .expect("next calendar day exists");
            dates.push(next);
        }
        dates
    }

    #[test]
    fn combines_disagree_because_recurrence_dilutes_the_weekday_axis() {
        // The two combines differ only by a per-axis offset, and under MaxAtSoftmax that offset
        // carries a structural term: softmaxing the weekday axis OVER THE CANDIDATE DAYS splits a
        // weekday's mass across its recurrences, while a day-of-month occurs once in any window of
        // <= 31 days and keeps all of its. So the same evidence ranks differently, and the gap grows
        // with the window. 2026-08-25 + 14 days holds two Fridays and one 1st.
        let dates = window_from(2026, time::Month::August, 25, 14);
        let dow = BTreeMap::from([(4u8, 9.21)]); // Friday, decisive within its axis
        let dom = BTreeMap::from([(0u8, 5.09)]); // the 1st, a narrower lead within its axis
        let top = |w: &[f64]| {
            w.iter()
                .enumerate()
                .max_by(|(_, a), (_, b)| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
                .map(|(i, _)| i)
                .unwrap_or(0)
        };

        let (a_weights, _) = combine_day_weight(&dates, &dow, &dom, DayCombine::MaxAtSoftmax);
        let (b_weights, _) = combine_day_weight(&dates, &dow, &dom, DayCombine::MaxAtScore);
        let a_top = dates.get(top(&a_weights)).copied().expect("top in window");
        let b_top = dates.get(top(&b_weights)).copied().expect("top in window");

        assert_eq!(a_top.day(), 1, "MaxAtSoftmax should favour the unique 1st");
        assert_eq!(
            b_top.weekday().number_days_from_monday(),
            4,
            "MaxAtScore compares raw scores, so the higher-scoring Friday should win"
        );
        assert_ne!(
            a_top, b_top,
            "the two combines must be distinguishable here"
        );
    }

    #[test]
    fn empty_axis_floors_the_ranking_under_max_at_softmax() {
        // COLD START. An axis with no recorded history scores 0.0 everywhere, and under
        // MaxAtSoftmax that softmaxes to a UNIFORM 1/n — which the `max` then applies as a floor.
        // Any preference the live axis expresses below 1/n is erased: here the Thursdays (score 2.0)
        // collapse onto days with no signal at all, leaving two distinct weights where the raw scores
        // have three. Under systematic-k those flattened days form one tie group and split their
        // probability equally, so the live axis's ordering among them is gone, not merely compressed.
        // MaxAtScore floors at a raw 0.0 instead and keeps the ordering.
        let dates = window_from(2026, time::Month::August, 25, 14);
        let dow_only = BTreeMap::from([(0u8, 5.0), (3u8, 2.0)]); // Monday strong, Thursday mild
        let empty = BTreeMap::<u8, f64>::new();
        let (a_weights, _) =
            combine_day_weight(&dates, &dow_only, &empty, DayCombine::MaxAtSoftmax);
        let (b_weights, _) = combine_day_weight(&dates, &dow_only, &empty, DayCombine::MaxAtScore);

        // index 2 = Thursday 27 Aug (score 2.0), index 0 = Tuesday 25 Aug (no signal).
        let a_thursday = a_weights.get(2).copied().expect("index in window");
        let a_unscored = a_weights.first().copied().expect("index in window");
        let b_thursday = b_weights.get(2).copied().expect("index in window");
        let b_unscored = b_weights.first().copied().expect("index in window");

        assert!(
            approx(a_thursday, a_unscored, 1e-12),
            "MaxAtSoftmax should floor both at the uniform 1/n: {a_thursday} vs {a_unscored}"
        );
        assert!(
            b_thursday > b_unscored,
            "MaxAtScore should keep the Thursday above an unscored day: {b_thursday} vs {b_unscored}"
        );

        let distinct = |w: &[f64]| {
            let mut v: Vec<u64> = w.iter().map(|x| x.to_bits()).collect();
            v.sort_unstable();
            v.dedup();
            v.len()
        };
        assert_eq!(distinct(&a_weights), 2, "A flattens to two levels");
        assert_eq!(distinct(&b_weights), 3, "B keeps all three levels");
    }

    #[test]
    fn pick_hour_is_valid_and_empty_defaults() {
        // No seed now, so assert only the invariant: a valid hour; no usable hour data -> default.
        let doc = sample();
        for _ in 0..100 {
            assert!(pick_hour(&doc.hod, DEFAULT_RETRY_HOUR) < 24);
        }
        assert_eq!(
            pick_hour(&[SlotCounter::default(); 24], DEFAULT_RETRY_HOUR),
            DEFAULT_RETRY_HOUR
        );
    }

    #[test]
    fn result_is_always_in_window() {
        // Invariant for EVERY random outcome: result date ∈ [tomorrow, today+grace], hour ∈ 0..23,
        // never panics — for both rich and empty stats. (Window starts on the NEXT day; the bounds
        // carry a 1-day slack so a midnight tick between captures can't flake it.)
        let grace: u32 = 14;
        for variant in all_variants() {
            for stats in [sample(), StatsDocument::default()] {
                for _ in 0..200 {
                    let before = common_utils::date_time::now().assume_utc();
                    let dt = expect_retry_time(compute_predicted_retry_time(
                        &stats,
                        3,
                        grace,
                        DEFAULT_RETRY_HOUR,
                        variant,
                        EXPLORATION_FLOOR,
                        TIE_TOLERANCE,
                    ));
                    let last = (before + time::Duration::days(i64::from(grace) + 1)).date();
                    assert!(
                        dt.date() > before.date() && dt.date() <= last,
                        "{variant:?}: date {} out of window",
                        dt.date()
                    );
                    assert!(dt.hour() < 24);
                }
            }
        }
    }

    #[test]
    fn window_starts_next_day() {
        // Failure day is excluded: the earliest candidate is tomorrow. grace COUNTS today, so grace 2
        // = today + 1 future day (tomorrow) — assert the pick is that next day, not the failure day.
        for variant in all_variants() {
            let before = common_utils::date_time::now().assume_utc();
            let dt = expect_retry_time(compute_predicted_retry_time(
                &sample(),
                3,
                2,
                DEFAULT_RETRY_HOUR,
                variant,
                EXPLORATION_FLOOR,
                TIE_TOLERANCE,
            ));
            assert!(
                dt.date() > before.date(),
                "{variant:?}: expected next day, got {} (today {})",
                dt.date(),
                before.date()
            );
            assert!(dt.date() <= (before + time::Duration::days(2)).date());
        }
    }

    #[test]
    fn grace_zero_and_one_decline_with_no_day_left() {
        // grace COUNTS today; grace 0 = no grace, grace 1 = today only -> no future day -> declined (v1).
        for variant in all_variants() {
            assert_eq!(
                compute_predicted_retry_time(
                    &sample(),
                    3,
                    0,
                    DEFAULT_RETRY_HOUR,
                    variant,
                    EXPLORATION_FLOOR,
                    TIE_TOLERANCE,
                ),
                ModelTime::Declined(DeclineReason::NoDayLeftInGrace)
            );
            assert_eq!(
                compute_predicted_retry_time(
                    &sample(),
                    3,
                    1,
                    DEFAULT_RETRY_HOUR,
                    variant,
                    EXPLORATION_FLOOR,
                    TIE_TOLERANCE,
                ),
                ModelTime::Declined(DeclineReason::NoDayLeftInGrace)
            );
        }
    }

    #[test]
    fn zero_budget_declines_with_no_retries_left() {
        // No retries left: the model must NOT hand back a date (pick_index with budget 0 would
        // otherwise fall through to the last grace day). Guard holds for any grace / stats shape.
        for variant in all_variants() {
            assert_eq!(
                compute_predicted_retry_time(
                    &sample(),
                    0,
                    14,
                    DEFAULT_RETRY_HOUR,
                    variant,
                    EXPLORATION_FLOOR,
                    TIE_TOLERANCE,
                ),
                ModelTime::Declined(DeclineReason::NoRetriesLeft)
            );
            assert_eq!(
                compute_predicted_retry_time(
                    &StatsDocument::default(),
                    0,
                    30,
                    DEFAULT_RETRY_HOUR,
                    variant,
                    EXPLORATION_FLOOR,
                    TIE_TOLERANCE,
                ),
                ModelTime::Declined(DeclineReason::NoRetriesLeft)
            );
        }
    }

    #[test]
    fn corrupt_counter_is_excluded_not_promoted() {
        // k > n is untrustworthy: the slot is DROPPED (not clamped to a perfect record), so it can't
        // dominate.
        let doc = doc_with(
            &[
                (0, 5, 5000),   // corrupt
                (4, 2000, 800), // real ~40%
                (6, 1800, 700), // real ~39%
            ],
            &[],
            &[],
        );
        let sc = slot_scores(&doc.dow);
        assert!(
            !sc.contains_key(&0),
            "corrupt slot must be excluded from scoring"
        );
        assert!(sc.contains_key(&4) && sc.contains_key(&6));
    }

    #[test]
    fn never_attempted_slots_are_excluded() {
        // n == 0 means "never attempted" (the array form of an absent slot): it must not
        // participate in scoring, otherwise its Laplace 0.5-prior would beat real low-rate slots.
        let doc = doc_with(&[(0, 1000, 100)], &[], &[]); // only Monday attempted, ~10%
        let sc = slot_scores(&doc.dow);
        assert_eq!(sc.len(), 1);
        assert!(!sc.contains_key(&1), "unattempted slot must be excluded");
    }

    #[test]
    fn all_corrupt_cluster_still_retries() {
        // Every slot corrupt (k > n) on all three axes -> all dropped -> uniform -> still a valid
        // in-window datetime, never a panic or a skipped retry.
        let corrupt = doc_with(&[(0, 1, 100), (3, 2, 50)], &[(5, 1, 80)], &[(9, 1, 30)]);
        let before = common_utils::date_time::now().assume_utc();
        for _ in 0..50 {
            let dt = expect_retry_time(compute_predicted_retry_time(
                &corrupt,
                3,
                14,
                DEFAULT_RETRY_HOUR,
                HYBRID_ADAPTIVE_RETRY,
                EXPLORATION_FLOOR,
                TIE_TOLERANCE,
            ));
            assert!(dt.date() > before.date() && dt.hour() < 24);
        }
    }

    #[test]
    fn corrupt_hod_falls_back_to_default() {
        // All-corrupt hour counters -> no usable scores -> deterministic noon, not a
        // uniform-random hour.
        let doc = doc_with(&[], &[], &[(9, 1, 30)]);
        assert_eq!(pick_hour(&doc.hod, DEFAULT_RETRY_HOUR), DEFAULT_RETRY_HOUR);
    }

    #[test]
    fn grace_is_capped_at_max() {
        let before = common_utils::date_time::now().assume_utc();
        let dt = expect_retry_time(compute_predicted_retry_time(
            &sample(),
            3,
            365,
            DEFAULT_RETRY_HOUR,
            HYBRID_ADAPTIVE_RETRY,
            EXPLORATION_FLOOR,
            TIE_TOLERANCE,
        ));
        let last = (before + time::Duration::days(i64::from(MAX_GRACE_DAYS) + 1)).date();
        assert!(
            dt.date() <= last,
            "date {} exceeds capped window",
            dt.date()
        );
    }

    #[test]
    fn runway_guard_is_attributed() {
        // budget >= number of slots => the guard forces index 0 and reports itself (not "weights").
        let (idx, driver) = pick_index(&[1.0, 1.0, 1.0], &[DayAxis::Tie; 3], 5, "test")
            .expect("guard forces a fire");
        assert_eq!(idx, 0);
        assert!(matches!(driver, PickDriver::RunwayGuard));
    }

    // A window of distinct descending values, so the greedy pour has an unambiguous ranking.
    fn descending_values(n: usize) -> Vec<f64> {
        let mut value = 1.0;
        (0..n)
            .map(|_| {
                let current = value;
                value -= 0.01;
                current
            })
            .collect()
    }

    #[test]
    fn inclusion_probabilities_spend_the_budget_exactly() {
        // The line must be exactly k units long and every segment a usable probability.
        // `expected` is written out, not recomputed, so the cap is asserted rather than mirrored.
        for (n, budget, eps, expected) in [
            (30, 15, 0.10, 15.0),
            (30, 15, 0.00, 15.0),
            (7, 3, 0.25, 3.0),
            (31, 1, 0.10, 1.0),
            (5, 5, 0.10, 5.0),
            (5, 9, 0.10, 5.0), // budget wider than the window: capped at n
        ] {
            let pi = inclusion_probabilities(&descending_values(n), budget, eps, TIE_TOLERANCE);
            let total: f64 = pi.iter().sum();
            assert!(
                approx(total, expected, 1e-9),
                "n={n} budget={budget} eps={eps}: Σπ={total}, expected {expected}"
            );
            assert!(
                pi.iter().all(|&p| (0.0..=1.0).contains(&p)),
                "n={n} budget={budget} eps={eps}: π outside [0,1]: {pi:?}"
            );
        }
    }

    #[test]
    fn epsilon_above_k_over_n_is_capped_not_trusted() {
        // ε > k/n makes the remainder negative, so the pour emits negative probabilities while
        // still summing to k and returning k days — nothing notices, but the cumsum stops rising.
        let n = 30;
        let budget = 15; // k/n = 0.5
        for eps in [0.55, 0.60, 0.95] {
            let pi = inclusion_probabilities(&descending_values(n), budget, eps, TIE_TOLERANCE);
            let min = pi.iter().copied().fold(f64::MAX, f64::min);
            assert!(
                min >= 0.0,
                "eps={eps} produced a negative probability: {min}"
            );
            assert!(approx(pi.iter().sum::<f64>(), f64::from(budget), 1e-9));
        }
    }

    #[test]
    fn tied_values_receive_equal_probability() {
        // Ranking alone breaks ties by array position. Equal evidence must mean equal odds.
        let values = vec![0.9, 0.1809, 0.1809, 0.1809, 0.1809, 0.05];
        let pi = inclusion_probabilities(&values, 3, 0.10, TIE_TOLERANCE);
        let tied = pi.get(1..5).expect("tied group within range");
        let first = tied.first().copied().expect("non-empty tied group");
        assert!(
            tied.iter().all(|&p| approx(p, first, 1e-12)),
            "tied days drew unequal probabilities: {tied:?}"
        );
        assert!(approx(pi.iter().sum::<f64>(), 3.0, 1e-9));
    }

    #[test]
    fn tie_tolerance_merges_only_within_its_own_width() {
        // Two days straddling the rank the pour runs out at — the only place merging changes
        // anything. Both directions asserted: swallowing the second would reallocate probability
        // between days the model does rank apart.
        let inside = vec![0.5 + TIE_TOLERANCE / 10.0, 0.5, 0.2, 0.1];
        let pi = inclusion_probabilities(&inside, 2, 0.10, TIE_TOLERANCE);
        let first = pi.first().copied().expect("index in range");
        let second = pi.get(1).copied().expect("index in range");
        assert!(
            approx(first, second, 1e-12),
            "values within the tolerance must split: {first} vs {second}"
        );

        let outside = vec![0.5 + TIE_TOLERANCE * 1000.0, 0.5, 0.2, 0.1];
        let pi = inclusion_probabilities(&outside, 2, 0.10, TIE_TOLERANCE);
        let first = pi.first().copied().expect("index in range");
        let second = pi.get(1).copied().expect("index in range");
        assert!(
            first > second,
            "values outside the tolerance must keep their order: {first} vs {second}"
        );

        // Splitting redistributes inside the group, so the budget is spent exactly either way.
        for values in [inside, outside] {
            let total: f64 = inclusion_probabilities(&values, 2, 0.10, TIE_TOLERANCE)
                .iter()
                .sum();
            assert!(
                approx(total, 2.0, 1e-9),
                "budget not spent exactly: {total}"
            );
        }
    }

    #[test]
    fn entropy_seams_match_what_the_sampler_assumes() {
        // Two `common_utils` contracts the exactly-k guarantee rests on and the type system does
        // not enforce, pinned here so a seam change fails in this module.

        // u ∈ [0, 1): at 1.0 the last probe sits at k, off the end of a k-unit line. Probed
        // statistically, so this catches a widened range, not the exact endpoint.
        for _ in 0..10_000 {
            let u = common_utils::generate_random_f64_unit();
            assert!((0.0..1.0).contains(&u), "u outside [0, 1): {u}");
        }

        // `order` addresses the line, so a duplicate would lay one day down twice and drop
        // another, breaking both the marginals and the distinct-days guarantee.
        for length in [1usize, 2, 7, 29, 31] {
            let order = common_utils::generate_random_permutation(length);
            assert_eq!(order.len(), length, "wrong length for {length}");
            let mut sorted = order.clone();
            sorted.sort_unstable();
            assert!(
                sorted.iter().copied().eq(0..length),
                "not a permutation of 0..{length}: {order:?}"
            );
        }
    }

    #[test]
    fn systematic_sample_always_returns_exactly_k_distinct_days() {
        // G1 is geometric, so it holds on EVERY draw, not on average — including the endpoints
        // u = 0 and u → 1⁻ where probes sit exactly on segment boundaries.
        let n = 30;
        let budget: u32 = 15;
        let pi = inclusion_probabilities(&descending_values(n), budget, 0.10, TIE_TOLERANCE);
        let order: Vec<usize> = (0..n).collect();
        let expected_days = usize::try_from(budget).unwrap_or(0);
        for step in 0..1000 {
            let u = f64::from(step) / 1000.0;
            let selected = systematic_sample(&pi, u, &order, expected_days);
            assert_eq!(
                selected.len(),
                expected_days,
                "u={u} selected {} days, expected {budget}",
                selected.len()
            );
            let mut distinct = selected.clone();
            distinct.dedup();
            assert_eq!(distinct.len(), selected.len(), "u={u} repeated a day");
        }
    }

    #[test]
    fn realised_selection_rate_matches_the_promised_probability() {
        // G2: day i is selected with probability exactly πᵢ. Checked as a frequency over draws, so
        // the tolerance is sampling noise on 20k draws, not the guarantee's own error.
        let n = 12;
        let values = descending_values(n);
        let pi = inclusion_probabilities(&values, 4, 0.10, TIE_TOLERANCE);
        let order: Vec<usize> = (0..n).collect();
        let draws: u32 = 20_000;
        let mut hits = vec![0u32; n];
        for step in 0..draws {
            let u = (f64::from(step) + 0.5) / f64::from(draws);
            for day in systematic_sample(&pi, u, &order, 4) {
                if let Some(count) = hits.get_mut(day) {
                    *count += 1;
                }
            }
        }
        for (day, (&count, &promised)) in hits.iter().zip(pi.iter()).enumerate() {
            let realised = f64::from(count) / f64::from(draws);
            assert!(
                approx(realised, promised, 0.01),
                "day {day}: realised {realised}, promised {promised}"
            );
        }
    }

    #[test]
    fn exploration_floor_keeps_every_day_reachable_in_the_schedule() {
        // What ε buys: every day lands in SOME schedule, including the worst-rated. Asserted on
        // the draw, since which day the caller acts on is a different question — see below.
        let n = 10;
        let pi = inclusion_probabilities(&descending_values(n), 3, 0.10, TIE_TOLERANCE);
        let order: Vec<usize> = (0..n).collect();
        let mut seen = vec![false; n];
        for step in 0..2_000 {
            let u = (f64::from(step) + 0.5) / 2000.0;
            for day in systematic_sample(&pi, u, &order, 3) {
                if let Some(hit) = seen.get_mut(day) {
                    *hit = true;
                }
            }
        }
        assert!(
            seen.iter().all(|&hit| hit),
            "a day was never reachable despite the exploration floor: {seen:?}"
        );
    }

    #[test]
    fn returned_day_is_the_nearest_one_drawn() {
        // On-demand returns the SOONEST day, so a day pinned at π = 1.0 near the front comes back
        // every time: ε spreads the schedule, not the day acted on. Front-loaded values make the
        // pick deterministic; only back-loaded ones let it move.
        let front_best = descending_values(10);
        for _ in 0..200 {
            let (idx, pi) =
                select_systematic_k_day(&front_best, 3, 0.10, TIE_TOLERANCE).expect("budget > 0");
            assert_eq!(
                idx, 0,
                "a pinned soonest day must always be the one returned"
            );
            assert!(approx(pi, 1.0, 1e-9), "day 0 should be pinned, got π={pi}");
        }

        let back_best: Vec<f64> = descending_values(10).into_iter().rev().collect();
        let mut distinct = std::collections::BTreeSet::new();
        for _ in 0..400 {
            let (idx, _) =
                select_systematic_k_day(&back_best, 3, 0.10, TIE_TOLERANCE).expect("budget > 0");
            distinct.insert(idx);
        }
        assert!(
            distinct.len() > 1,
            "back-loaded values should not pin the returned day: {distinct:?}"
        );
    }

    #[test]
    fn systematic_k_day_declines_only_when_there_is_nothing_to_schedule() {
        assert!(select_systematic_k_day(&[], 5, 0.10, TIE_TOLERANCE).is_none());
        assert!(select_systematic_k_day(&[1.0, 1.0], 0, 0.10, TIE_TOLERANCE).is_none());
        // Budget wider than the window pins every day at 1.0, so the soonest day is always day 0.
        let (idx, pi) =
            select_systematic_k_day(&[0.1, 0.2, 0.3], 9, 0.10, TIE_TOLERANCE).expect("budget > 0");
        assert_eq!(idx, 0);
        assert!(
            approx(pi, 1.0, 1e-9),
            "every day should be certain, got {pi}"
        );
    }

    // ---- the static ladder rule -------------------------------------------

    /// `hours` past a fixed epoch, so tests read as a timeline.
    fn at(hours: i64) -> PrimitiveDateTime {
        let epoch = PrimitiveDateTime::new(
            time::Date::from_calendar_date(2026, time::Month::January, 1)
                .expect("valid calendar date"),
            time::Time::MIDNIGHT,
        );
        epoch + time::Duration::hours(hours)
    }

    /// Every arm of both rules, with the roles interleaved: under `Ceiling` a model time on a later
    /// day than the ladder's is overridden, and only the ladder's time spends a rung. What follows
    /// when both decline is the framework's cascading fallback, tested with it.
    #[test]
    fn each_arm_picks_its_source_and_only_static_spends_a_position() {
        use StaticLadderRole::{Ceiling, Standby};

        // 2 rungs used throughout, so the queried rung is 3: a spent rung leaves the count at 3,
        // a kept one at 2.
        let static_ladder_progress = StaticLadderProgress { consumed_rungs: 2 };
        let model = |hours| ModelTime::At(at(hours));
        let declined = ModelTime::Declined(DeclineReason::NoStats);
        let ladder = |hours| StaticLadderTime::At(at(hours));
        let not_consulted = StaticLadderTime::NotConsulted;
        let allowance_spent = StaticLadderTime::HybridAllowanceSpent;
        let kept_for_model = |hours| {
            ModelDecision::Scheduled(ScheduleDecision::keep_rung(
                &static_ladder_progress,
                at(hours),
                ScheduleSource::Model,
            ))
        };
        let spent_on_ladder =
            |hours| ModelDecision::Scheduled(ScheduleDecision::spend_rung(3, at(hours)));

        #[rustfmt::skip]
        let cases = [
            // role,    model,       static ladder,     expected
            (Ceiling,   model(72),   ladder(240),       kept_for_model(72)),
            (Ceiling,   model(336),  ladder(240),       spent_on_ladder(240)),
            (Ceiling,   model(249),  ladder(258),       spent_on_ladder(258)),
            (Ceiling,   model(336),  allowance_spent,   kept_for_model(336)),
            (Ceiling,   declined,    ladder(240),       spent_on_ladder(240)),
            (Ceiling,   declined,    allowance_spent,   ModelDecision::LeftToFallback),
            (Standby,   model(336),  not_consulted,     kept_for_model(336)),
            (Standby,   declined,    not_consulted,     ModelDecision::LeftToFallback),
        ];

        for (role, model_time, static_time, expected) in cases {
            let row = format!("{role:?} model={model_time:?} static={static_time:?}");
            let decision =
                decide_next_retry(&static_ladder_progress, role, model_time, static_time);

            assert_eq!(decision, expected, "{row}");
        }
    }
}
