use cost_aware_routing::{
    rank, CandidateStatus, Decision, Outcome, SkipReason, SrStatus, StatsSnapshot,
};

use crate::support::{
    candidates, fees, no_stats, policy, rank_names, rule, stats, three_priced, txn, ORIGINAL,
};

// ---------- happy path ----------

#[test]
fn cheapest_connector_goes_first_and_rest_follow_by_cost() {
    let decision = rank_names(&ORIGINAL, &txn(10_000, "USD"), &three_priced(), &no_stats());

    assert_eq!(
        decision.ordered,
        ["checkout_test", "adyen_test", "stripe_test"]
    );
    assert_eq!(decision.trace.outcome, Outcome::Reranked);
    assert_eq!(
        decision.trace.chosen_connector.unwrap().as_str(),
        "checkout_test"
    );

    let costs: Vec<_> = decision
        .trace
        .candidates
        .iter()
        .map(|c| c.cost_minor)
        .collect();
    assert_eq!(costs, [Some(150), Some(260), Some(320)]);
    let original_ranks: Vec<_> = decision
        .trace
        .candidates
        .iter()
        .map(|c| c.original_rank)
        .collect();
    assert_eq!(original_ranks, [3, 2, 1]);
}

#[test]
fn already_optimal_order_is_reported_as_unchanged() {
    let order = ["checkout_test", "adyen_test", "stripe_test"];
    let decision = rank_names(&order, &txn(10_000, "USD"), &three_priced(), &no_stats());

    assert_eq!(decision.ordered, order);
    assert_eq!(decision.trace.outcome, Outcome::Unchanged);
}

// ---------- success-rate floor ----------

#[test]
fn connector_below_floor_moves_to_the_end_but_is_kept() {
    // checkout_test is cheapest but succeeds only 10 of 30 times (33% < 80%).
    let stats = stats(&[("checkout_test", 10, 30), ("adyen_test", 28, 30)]);
    let decision = rank_names(&ORIGINAL, &txn(10_000, "USD"), &three_priced(), &stats);

    assert_eq!(
        decision.ordered,
        ["adyen_test", "stripe_test", "checkout_test"]
    );
    assert_eq!(decision.trace.outcome, Outcome::Reranked);
    let last = decision.trace.candidates.last().unwrap();
    assert_eq!(last.status, CandidateStatus::BelowFloor);
    assert_eq!(last.sr_status, SrStatus::Known);
    assert_eq!(last.success_rate, Some(0.3333));
}

#[test]
fn floor_is_ignored_until_min_samples_is_reached() {
    // 0 of 19 is a 0% rate, but 19 < min_samples (20): not enough data to exclude it.
    let stats = stats(&[("checkout_test", 0, 19)]);
    let decision = rank_names(&ORIGINAL, &txn(10_000, "USD"), &three_priced(), &stats);

    assert_eq!(decision.ordered[0], "checkout_test");
    let chosen = &decision.trace.candidates[0];
    assert_eq!(chosen.sr_status, SrStatus::Insufficient);
    assert_eq!(chosen.samples, Some(19));
    assert_eq!(chosen.status, CandidateStatus::Eligible);
}

#[test]
fn rate_exactly_at_floor_is_eligible() {
    // 16 / 20 = 80% exactly: not below the floor.
    let stats = stats(&[("checkout_test", 16, 20)]);
    let decision = rank_names(&ORIGINAL, &txn(10_000, "USD"), &three_priced(), &stats);

    assert_eq!(decision.ordered[0], "checkout_test");
    assert_eq!(
        decision.trace.candidates[0].status,
        CandidateStatus::Eligible
    );
}

// ---------- tie-breaks and edge cases ----------

#[test]
fn equal_cost_prefers_higher_known_success_rate() {
    let fees = fees(vec![rule("a", 0, 100), rule("b", 0, 100)]);
    let stats = stats(&[("a", 18, 20), ("b", 20, 20)]);
    let decision = rank_names(&["a", "b"], &txn(10_000, "USD"), &fees, &stats);

    assert_eq!(decision.ordered, ["b", "a"]);
}

#[test]
fn equal_cost_prefers_known_rate_over_insufficient_data() {
    let fees = fees(vec![rule("a", 0, 100), rule("b", 0, 100)]);
    let stats = stats(&[("a", 1, 1), ("b", 17, 20)]);
    let decision = rank_names(&["a", "b"], &txn(10_000, "USD"), &fees, &stats);

    assert_eq!(decision.ordered, ["b", "a"]);
}

#[test]
fn full_tie_keeps_original_order() {
    let fees = fees(vec![
        rule("a", 5, 100),
        rule("b", 5, 100),
        rule("c", 5, 100),
    ]);
    let decision = rank_names(&["c", "a", "b"], &txn(10_000, "USD"), &fees, &no_stats());

    assert_eq!(decision.ordered, ["c", "a", "b"]);
    assert_eq!(decision.trace.outcome, Outcome::Unchanged);
}

#[test]
fn unpriced_connectors_go_after_priced_ones_in_original_order() {
    let fees = fees(vec![rule("priced", 999, 0)]);
    let decision = rank_names(
        &["unpriced_1", "priced", "unpriced_2"],
        &txn(10_000, "USD"),
        &fees,
        &no_stats(),
    );

    assert_eq!(decision.ordered, ["priced", "unpriced_1", "unpriced_2"]);
    assert_eq!(decision.trace.candidates[1].fee_rule, None);
}

#[test]
fn single_candidate_is_not_ranked() {
    let decision = rank_names(
        &["stripe_test"],
        &txn(10_000, "USD"),
        &three_priced(),
        &no_stats(),
    );

    assert_eq!(decision.ordered, ["stripe_test"]);
    assert_eq!(decision.trace.outcome, Outcome::SkippedSingleCandidate);
}

#[test]
fn no_candidates_returns_empty_order() {
    let decision = rank_names(&[], &txn(10_000, "USD"), &three_priced(), &no_stats());

    assert!(decision.ordered.is_empty());
    assert_eq!(decision.trace.chosen_connector, None);
}

#[test]
fn no_pricing_for_any_candidate_keeps_order() {
    let decision = rank_names(
        &["x", "y"],
        &txn(10_000, "USD"),
        &three_priced(),
        &no_stats(),
    );

    assert_eq!(decision.ordered, ["x", "y"]);
    assert_eq!(decision.trace.outcome, Outcome::SkippedNoPricing);
}

// ---------- floor without pricing (outcome `floor_only`) ----------

/// No fee rule covers these connectors (`three_priced` prices other names).
/// `b` is known to be failing; `d` has too few samples to judge.
#[test]
fn floor_applies_without_pricing_and_others_keep_original_order() {
    let stats = stats(&[("a", 19, 20), ("b", 3, 20), ("c", 20, 20), ("d", 0, 5)]);
    let decision = rank_names(
        &["a", "b", "c", "d"],
        &txn(10_000, "USD"),
        &three_priced(),
        &stats,
    );

    // Only `b` moves; a, c, d keep their relative order. `c` (100%) is NOT promoted
    // above `a` (95%): without pricing there is no success-rate re-sorting.
    assert_eq!(decision.ordered, ["a", "c", "d", "b"]);
    assert_eq!(decision.trace.outcome, Outcome::FloorOnly);

    let statuses: Vec<_> = decision.trace.candidates.iter().map(|c| c.status).collect();
    assert_eq!(
        statuses,
        [
            CandidateStatus::Eligible,
            CandidateStatus::Eligible,
            CandidateStatus::Eligible,
            CandidateStatus::BelowFloor
        ]
    );
    assert!(decision
        .trace
        .candidates
        .iter()
        .all(|c| c.cost_minor.is_none()));
}

#[test]
fn several_below_floor_without_pricing_keep_their_relative_order_at_the_end() {
    let stats = stats(&[("a", 1, 20), ("b", 2, 20)]);
    let decision = rank_names(
        &["a", "b", "c"],
        &txn(10_000, "USD"),
        &three_priced(),
        &stats,
    );

    assert_eq!(decision.ordered, ["c", "a", "b"]);
    assert_eq!(decision.trace.outcome, Outcome::FloorOnly);
}

#[test]
fn no_pricing_with_below_floor_already_last_is_reported_as_skipped() {
    // The failing connector is already at the end: the order does not change.
    let stats = stats(&[("b", 1, 20)]);
    let decision = rank_names(&["a", "b"], &txn(10_000, "USD"), &three_priced(), &stats);

    assert_eq!(decision.ordered, ["a", "b"]);
    assert_eq!(decision.trace.outcome, Outcome::SkippedNoPricing);
    assert_eq!(
        decision.trace.candidates[1].status,
        CandidateStatus::BelowFloor
    );
}

#[test]
fn no_pricing_and_all_below_floor_keeps_order() {
    let stats = stats(&[("a", 1, 20), ("b", 2, 20)]);
    let decision = rank_names(&["a", "b"], &txn(10_000, "USD"), &three_priced(), &stats);

    assert_eq!(decision.ordered, ["a", "b"]);
    assert_eq!(decision.trace.outcome, Outcome::AllBelowFloor);
}

#[test]
fn no_pricing_and_stats_unavailable_keeps_order() {
    let decision = rank_names(
        &["a", "b"],
        &txn(10_000, "USD"),
        &three_priced(),
        &StatsSnapshot::Unavailable,
    );

    assert_eq!(decision.ordered, ["a", "b"]);
    assert_eq!(decision.trace.outcome, Outcome::SkippedNoPricing);
}

#[test]
fn zero_amount_ranks_by_fixed_fee() {
    let decision = rank_names(&ORIGINAL, &txn(0, "USD"), &three_priced(), &no_stats());

    // Fixed fees only: checkout_test 0, adyen_test 10, stripe_test 30.
    assert_eq!(
        decision.ordered,
        ["checkout_test", "adyen_test", "stripe_test"]
    );
}

// ---------- failure modes ----------

#[test]
fn all_candidates_below_floor_keeps_original_order_and_never_blocks() {
    let stats = stats(&[
        ("stripe_test", 1, 20),
        ("adyen_test", 2, 20),
        ("checkout_test", 3, 20),
    ]);
    let decision = rank_names(&ORIGINAL, &txn(10_000, "USD"), &three_priced(), &stats);

    assert_eq!(decision.ordered, ORIGINAL);
    assert_eq!(decision.trace.outcome, Outcome::AllBelowFloor);
    assert!(decision
        .trace
        .candidates
        .iter()
        .all(|c| c.status == CandidateStatus::BelowFloor));
}

#[test]
fn stats_unavailable_falls_back_to_cost_only() {
    let decision = rank_names(
        &ORIGINAL,
        &txn(10_000, "USD"),
        &three_priced(),
        &StatsSnapshot::Unavailable,
    );

    assert_eq!(
        decision.ordered,
        ["checkout_test", "adyen_test", "stripe_test"]
    );
    assert_eq!(decision.trace.outcome, Outcome::StatsUnavailable);
    assert!(decision
        .trace
        .candidates
        .iter()
        .all(|c| c.sr_status == SrStatus::Unavailable && c.status == CandidateStatus::Eligible));
}

#[test]
fn cost_overflow_is_treated_as_unpriced() {
    let fees = fees(vec![
        rule("huge", u64::MAX, 10_000),
        rule("normal", 10, 100),
    ]);
    let decision = rank_names(
        &["huge", "normal"],
        &txn(u64::MAX, "USD"),
        &fees,
        &no_stats(),
    );

    assert_eq!(decision.ordered, ["normal", "huge"]);
    let huge = &decision.trace.candidates[1];
    assert!(huge.cost_overflow);
    assert_eq!(huge.cost_minor, None);
    assert_eq!(huge.fee_rule.as_deref(), Some("default"));
}

#[test]
fn passthrough_keeps_order_and_records_reason() {
    let decision: Decision<String> = Decision::passthrough(
        candidates(&ORIGINAL),
        Some(&txn(10_000, "USD")),
        &policy(),
        SkipReason::ExplicitConnector,
    );

    assert_eq!(decision.ordered, ORIGINAL);
    assert_eq!(decision.trace.outcome, Outcome::SkippedExplicitConnector);
    assert!(decision
        .trace
        .candidates
        .iter()
        .all(|c| c.status == CandidateStatus::NotEvaluated));
}

// ---------- invariants ----------

/// Small deterministic generator, so the invariant tests need no extra dependency and never flake.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self, bound: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (self.0 >> 33) % bound
    }
}

#[test]
fn output_is_always_a_permutation_of_input_and_deterministic() {
    let pool = ["a", "b", "c", "d", "e", "f"];
    let mut rng = Lcg(42);

    for _ in 0..500 {
        let count = usize::try_from(rng.next(7)).unwrap();
        let names: Vec<&str> = pool.iter().take(count).copied().collect();

        let mut rules = Vec::new();
        for n in &names {
            if rng.next(4) != 0 {
                // roughly one in four connectors stays unpriced
                rules.push(rule(n, rng.next(50), u16::try_from(rng.next(400)).unwrap()));
            }
        }
        let fees = fees(rules);

        let mut entries: Vec<(&str, u64, u64)> = Vec::new();
        for n in &names {
            let total = rng.next(40);
            entries.push((n, rng.next(total + 1), total));
        }
        let stats = if rng.next(5) == 0 {
            StatsSnapshot::Unavailable
        } else {
            stats(&entries)
        };
        let txn = txn(rng.next(1_000_000), "INR");

        let first = rank(candidates(&names), &txn, &fees, &stats, &policy());
        let second = rank(candidates(&names), &txn, &fees, &stats, &policy());

        let mut sorted_output = first.ordered.clone();
        sorted_output.sort();
        let mut sorted_input: Vec<String> = names.iter().map(|n| (*n).to_owned()).collect();
        sorted_input.sort();
        assert_eq!(
            sorted_output, sorted_input,
            "connectors dropped or duplicated"
        );
        assert_eq!(
            first.ordered, second.ordered,
            "ranking is not deterministic"
        );
        assert_eq!(first.trace, second.trace);

        // A below-floor connector is never placed before an eligible one, unless all are below.
        if first.trace.outcome != Outcome::AllBelowFloor {
            let statuses: Vec<_> = first.trace.candidates.iter().map(|c| c.status).collect();
            let first_below = statuses
                .iter()
                .position(|s| *s == CandidateStatus::BelowFloor);
            if let Some(index) = first_below {
                assert!(statuses[index..]
                    .iter()
                    .all(|s| *s == CandidateStatus::BelowFloor));
            }
        }

        // Without pricing, the floor is the only thing allowed to change the order: eligible
        // connectors, and below-floor ones, each keep their original relative order.
        if matches!(
            first.trace.outcome,
            Outcome::FloorOnly | Outcome::SkippedNoPricing
        ) {
            for status in [CandidateStatus::Eligible, CandidateStatus::BelowFloor] {
                let original_ranks: Vec<_> = first
                    .trace
                    .candidates
                    .iter()
                    .filter(|c| c.status == status)
                    .map(|c| c.original_rank)
                    .collect();
                assert!(
                    original_ranks.windows(2).all(|w| w[0] < w[1]),
                    "relative order changed without pricing: {original_ranks:?}"
                );
            }
        }
    }
}
