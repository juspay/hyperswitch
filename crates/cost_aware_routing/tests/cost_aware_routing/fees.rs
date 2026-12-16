use cost_aware_routing::{FeeRuleConfig, Quote};

use crate::support::{fees, name, rule, txn, with_card};

fn narrowed(
    connector: &str,
    currency: Option<&str>,
    card_network: Option<&str>,
    bin_prefix: Option<&str>,
    bps: u16,
) -> FeeRuleConfig {
    FeeRuleConfig {
        currency: currency.map(str::to_owned),
        card_network: card_network.map(str::to_owned),
        bin_prefix: bin_prefix.map(str::to_owned),
        ..rule(connector, 0, bps)
    }
}

#[test]
fn cost_is_fixed_plus_percentage_rounded_up() {
    let table = fees(vec![rule("c", 30, 290)]);

    // 10_000 * 2.90% = 290, + 30 fixed.
    assert_eq!(
        table.quote(&name("c"), &txn(10_000, "USD")).cost_minor(),
        Some(320)
    );
    // 1 * 2.90% = 0.029, rounded up to 1 (never under-estimate cost), + 30.
    assert_eq!(
        table.quote(&name("c"), &txn(1, "USD")).cost_minor(),
        Some(31)
    );
}

#[test]
fn most_specific_rule_wins() {
    let table = fees(vec![
        rule("c", 0, 500),
        narrowed("c", Some("INR"), None, None, 400),
        narrowed("c", None, Some("RuPay"), None, 300),
        narrowed("c", Some("INR"), Some("RuPay"), None, 200),
        narrowed("c", None, None, Some("6080"), 100),
    ]);
    let quote_bps = |t| table.quote(&name("c"), &t).cost_minor().unwrap() / 100;

    let inr = txn(10_000, "INR");
    assert_eq!(quote_bps(txn(10_000, "USD")), 5, "default");
    assert_eq!(quote_bps(inr.clone()), 4, "currency");
    assert_eq!(
        quote_bps(with_card(txn(10_000, "USD"), "652150", "RuPay")),
        3,
        "network"
    );
    assert_eq!(
        quote_bps(with_card(inr.clone(), "652150", "RuPay")),
        2,
        "network+currency"
    );
    assert_eq!(
        quote_bps(with_card(inr, "608001", "RuPay")),
        1,
        "bin prefix beats all"
    );
}

#[test]
fn longer_bin_prefix_beats_shorter() {
    let table = fees(vec![
        narrowed("c", None, None, Some("4"), 300),
        narrowed("c", None, None, Some("411111"), 100),
    ]);
    let quote = table.quote(
        &name("c"),
        &with_card(txn(10_000, "USD"), "41111111", "Visa"),
    );

    assert_eq!(
        quote,
        Quote::Priced {
            cost_minor: 100,
            rule: "bin_prefix=411111".to_owned()
        }
    );
}

#[test]
fn bin_rule_does_not_match_when_card_bin_is_missing_or_shorter() {
    let table = fees(vec![narrowed("c", None, None, Some("41111111"), 100)]);

    assert_eq!(
        table.quote(&name("c"), &txn(10_000, "USD")),
        Quote::Unpriced
    );
    let six_digit_bin = with_card(txn(10_000, "USD"), "411111", "Visa");
    assert_eq!(table.quote(&name("c"), &six_digit_bin), Quote::Unpriced);
}

#[test]
fn card_network_and_currency_match_case_insensitively() {
    let table = fees(vec![narrowed("c", Some("inr"), Some("rupay"), None, 100)]);
    let quote = table.quote(
        &name("c"),
        &with_card(txn(10_000, "INR"), "608001", "RuPay"),
    );

    assert_eq!(quote.rule(), Some("card_network=RUPAY+currency=INR"));
}

#[test]
fn unknown_connector_is_unpriced() {
    assert_eq!(
        fees(vec![]).quote(&name("c"), &txn(10_000, "USD")),
        Quote::Unpriced
    );
}
