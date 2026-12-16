//! The decision trace is stored and served over the API, so it must never contain a card number.

use cost_aware_routing::{CardBin, ValidationError};

use crate::support::{no_stats, rank_names, three_priced, txn, with_card, ORIGINAL};

const PAN: &str = "4111111111111111";

#[test]
fn card_bin_rejects_a_full_card_number_without_echoing_it() {
    let error = CardBin::new(PAN).unwrap_err();

    assert_eq!(
        error,
        ValidationError::InvalidCardBin("<16 characters>".into())
    );
    assert!(!error.to_string().contains(PAN));
}

#[test]
fn serialized_trace_contains_only_the_bin() {
    let payment = with_card(txn(10_000, "USD"), &PAN[..8], "Visa");
    let decision = rank_names(&ORIGINAL, &payment, &three_priced(), &no_stats());
    let json = serde_json::to_string(&decision.trace).unwrap();

    assert!(json.contains("\"card_bin\":\"41111111\""));
    assert!(!json.contains(PAN));
    assert!(!json.contains(&PAN[..9]), "nothing beyond the 8-digit BIN");
}

#[test]
fn trace_round_trips_through_json() {
    let payment = with_card(txn(10_000, "USD"), "411111", "Visa");
    let decision = rank_names(&ORIGINAL, &payment, &three_priced(), &no_stats());
    let json = serde_json::to_string(&decision.trace).unwrap();

    assert_eq!(
        serde_json::from_str::<cost_aware_routing::DecisionTrace>(&json).unwrap(),
        decision.trace
    );
}
