use cost_aware_routing::{FeeRuleConfig, FeeTable, Policy, SuccessStats, ValidationError};
use serde::Deserialize;

use crate::support::{name, rule, txn, with_card};

#[derive(Deserialize)]
struct Section {
    fees: Vec<FeeRuleConfig>,
}

/// The fee rules exactly as written in SPEC.md section 4 must parse and validate.
#[test]
fn spec_example_config_parses() {
    let toml_text = r#"
        [[fees]]
        connector = "stripe_test"
        fixed_minor = 30
        bps = 290

        [[fees]]
        connector = "adyen_test"
        fixed_minor = 10
        bps = 250

        [[fees]]
        connector = "adyen_test"
        currency = "INR"
        card_network = "RuPay"
        fixed_minor = 0
        bps = 100

        [[fees]]
        connector = "checkout_test"
        bin_prefix = "411111"
        fixed_minor = 0
        bps = 150
    "#;
    let section: Section = toml::from_str(toml_text).unwrap();
    let table = FeeTable::from_config(section.fees).unwrap();

    let rupay = with_card(txn(10_000, "INR"), "608001", "RuPay");
    assert_eq!(
        table.quote(&name("adyen_test"), &rupay).cost_minor(),
        Some(100)
    );
}

#[test]
fn unknown_config_field_is_rejected() {
    let result: Result<Section, _> =
        toml::from_str("[[fees]]\nconnector = \"a\"\nfixed_minor = 0\nbps = 1\nbsp = 2\n");
    assert!(
        result.is_err(),
        "a typo like `bsp` must not be silently ignored"
    );
}

#[test]
fn invalid_fee_rules_are_rejected() {
    let cases = [
        (rule("c", 0, 10_001), "bps above 100%"),
        (
            FeeRuleConfig {
                currency: Some("RUPEE".into()),
                ..rule("c", 0, 1)
            },
            "bad currency",
        ),
        (
            FeeRuleConfig {
                bin_prefix: Some("41x".into()),
                ..rule("c", 0, 1)
            },
            "non-digit BIN",
        ),
        (
            FeeRuleConfig {
                bin_prefix: Some("123456789".into()),
                ..rule("c", 0, 1)
            },
            "9-digit BIN",
        ),
        (
            FeeRuleConfig {
                card_network: Some(" ".into()),
                ..rule("c", 0, 1)
            },
            "blank network",
        ),
        (rule(" ", 0, 1), "blank connector"),
    ];
    for (bad_rule, why) in cases {
        assert!(
            FeeTable::from_config(vec![bad_rule]).is_err(),
            "{why} should be rejected"
        );
    }
}

#[test]
fn duplicate_rules_for_same_connector_are_rejected() {
    let result = FeeTable::from_config(vec![rule("c", 0, 100), rule("c", 5, 200)]);

    assert_eq!(
        result.unwrap_err(),
        ValidationError::DuplicateFeeRule {
            connector: "c".into(),
            matcher: "default".into()
        }
    );
}

#[test]
fn policy_bounds_are_enforced() {
    assert!(Policy::new(0.0, 1).is_ok());
    assert!(Policy::new(1.0, 1).is_ok());
    assert_eq!(Policy::new(0.8, 20).unwrap().min_success_rate_bps(), 8_000);
    for bad in [-0.1, 1.01, f64::NAN, f64::INFINITY] {
        assert!(Policy::new(bad, 1).is_err(), "{bad} should be rejected");
    }
    assert_eq!(Policy::new(0.8, 0), Err(ValidationError::InvalidMinSamples));
}

#[test]
fn stats_with_more_successes_than_attempts_are_rejected() {
    assert!(SuccessStats::new(3, 2).is_err());
    assert_eq!(SuccessStats::new(0, 0).unwrap().rate(), None);
}
