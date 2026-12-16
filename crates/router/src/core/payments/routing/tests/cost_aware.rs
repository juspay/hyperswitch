#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

//! Connector ordering through the router glue (`routing::cost_aware::rerank`), using the real
//! `RoutableConnectorChoice` type and config loaded the same way as `Settings`.

use api_models::routing::{RoutableChoiceKind, RoutableConnectorChoice};
use common_enums::{CardNetwork, Currency, PaymentMethod};
use common_utils::{id_type, types::MinorUnit};
use euclid::enums::RoutableConnectors;

use crate::{
    configs::settings::CostAwareRoutingConfig,
    core::payments::routing::cost_aware::{rerank, RankingInputs},
};

/// The `[cost_aware_routing]` example from `SPEC.md` section 4.
const SPEC_CONFIG: &str = r#"
[cost_aware_routing]
enabled = true
min_success_rate = 0.80
min_samples = 20

[[cost_aware_routing.fees]]
connector = "stripe_test"
fixed_minor = 30
bps = 290

[[cost_aware_routing.fees]]
connector = "adyen_test"
fixed_minor = 10
bps = 250

[[cost_aware_routing.fees]]
connector = "adyen_test"
currency = "INR"
card_network = "RuPay"
fixed_minor = 0
bps = 100

[[cost_aware_routing.fees]]
connector = "checkout_test"
bin_prefix = "411111"
fixed_minor = 0
bps = 150
"#;

#[derive(serde::Deserialize)]
struct Wrapper {
    #[serde(default)]
    cost_aware_routing: CostAwareRoutingConfig,
}

/// Loads TOML with the `config` crate, as `Settings::with_config_path` does.
fn load(toml: &str) -> CostAwareRoutingConfig {
    config::Config::builder()
        .add_source(config::File::from_str(toml, config::FileFormat::Toml))
        .build()
        .expect("config builds")
        .try_deserialize::<Wrapper>()
        .expect("config deserializes")
        .cost_aware_routing
}

fn enabled() -> CostAwareRoutingConfig {
    load(SPEC_CONFIG)
}

fn disabled() -> CostAwareRoutingConfig {
    CostAwareRoutingConfig {
        enabled: false,
        ..enabled()
    }
}

fn choice(connector: RoutableConnectors, mca_id: &str) -> RoutableConnectorChoice {
    RoutableConnectorChoice {
        choice_kind: RoutableChoiceKind::FullStruct,
        connector,
        merchant_connector_id: Some(
            id_type::MerchantConnectorAccountId::wrap(mca_id.to_string()).expect("valid mca id"),
        ),
    }
}

/// Eligible list as routing would produce it: stripe_test, adyen_test, checkout_test.
fn eligible() -> Vec<RoutableConnectorChoice> {
    vec![
        choice(RoutableConnectors::DummyConnector4, "mca_stripe"),
        choice(RoutableConnectors::DummyConnector5, "mca_adyen"),
        choice(RoutableConnectors::DummyConnector6, "mca_checkout"),
    ]
}

/// A 100.00 USD Visa card payment with BIN 424242.
fn card_inputs() -> RankingInputs {
    RankingInputs {
        amount: MinorUnit::new(10_000),
        currency: Currency::USD,
        payment_method: Some(PaymentMethod::Card),
        card_bin: Some("424242".to_string()),
        card_network: Some(CardNetwork::Visa),
    }
}

/// (connector, merchant_connector_id) pairs, so tests also prove the account ids travel with
/// their connector.
fn summary(list: &[RoutableConnectorChoice]) -> Vec<(String, String)> {
    list.iter()
        .map(|choice| {
            (
                choice.connector.to_string(),
                choice
                    .merchant_connector_id
                    .as_ref()
                    .map(|id| id.get_string_repr().to_string())
                    .unwrap_or_default(),
            )
        })
        .collect()
}

fn order(list: &[RoutableConnectorChoice]) -> Vec<String> {
    list.iter().map(|c| c.connector.to_string()).collect()
}

// --- Disabled: routing must be untouched -------------------------------------------------------

#[test]
fn disabled_returns_the_list_unchanged() {
    let input = eligible();
    let output = rerank(&disabled(), input.clone(), &card_inputs(), false);
    assert_eq!(summary(&output), summary(&input));
    assert!(output
        .iter()
        .all(|c| c.choice_kind == RoutableChoiceKind::FullStruct));
}

#[test]
fn missing_config_section_means_disabled() {
    let config = load("");
    assert!(!config.enabled);
    let output = rerank(&config, eligible(), &card_inputs(), false);
    assert_eq!(summary(&output), summary(&eligible()));
}

// --- Happy path ---------------------------------------------------------------------------------

#[test]
fn cheapest_priced_connector_goes_first_and_unpriced_last() {
    // stripe 30 + 2.90% = 320, adyen 10 + 2.50% = 260, checkout has no rule for BIN 424242.
    let output = rerank(&enabled(), eligible(), &card_inputs(), false);
    assert_eq!(
        summary(&output),
        vec![
            ("adyen_test".to_string(), "mca_adyen".to_string()),
            ("stripe_test".to_string(), "mca_stripe".to_string()),
            ("checkout_test".to_string(), "mca_checkout".to_string()),
        ]
    );
}

#[test]
fn bin_rule_from_real_card_bin_wins() {
    // checkout 1.50% = 150 on BIN 411111 is now the cheapest.
    let inputs = RankingInputs {
        card_bin: Some("411111".to_string()),
        ..card_inputs()
    };
    let output = rerank(&enabled(), eligible(), &inputs, false);
    assert_eq!(
        order(&output),
        vec!["checkout_test", "adyen_test", "stripe_test"]
    );
}

#[test]
fn hyperswitch_card_network_and_currency_match_fee_rules() {
    // `CardNetwork::RuPay` and `Currency::INR` must match the "RuPay" / "INR" rule (1.00% = 100).
    let inputs = RankingInputs {
        currency: Currency::INR,
        card_network: Some(CardNetwork::RuPay),
        ..card_inputs()
    };
    let output = rerank(&enabled(), eligible(), &inputs, false);
    assert_eq!(
        order(&output),
        vec!["adyen_test", "stripe_test", "checkout_test"]
    );
}

// --- Edge cases: order kept ---------------------------------------------------------------------

#[test]
fn straight_through_routing_keeps_the_merchants_order() {
    let output = rerank(&enabled(), eligible(), &card_inputs(), true);
    assert_eq!(summary(&output), summary(&eligible()));
}

#[test]
fn non_card_payment_keeps_the_order() {
    let inputs = RankingInputs {
        payment_method: Some(PaymentMethod::Wallet),
        card_bin: None,
        card_network: None,
        ..card_inputs()
    };
    let output = rerank(&enabled(), eligible(), &inputs, false);
    assert_eq!(summary(&output), summary(&eligible()));
}

#[test]
fn single_connector_is_returned_as_is() {
    let input = vec![choice(RoutableConnectors::DummyConnector4, "mca_stripe")];
    let output = rerank(&enabled(), input.clone(), &card_inputs(), false);
    assert_eq!(summary(&output), summary(&input));
}

#[test]
fn empty_list_stays_empty() {
    assert!(rerank(&enabled(), Vec::new(), &card_inputs(), false).is_empty());
}

// --- Failure modes: never fail the payment, keep the order --------------------------------------

#[test]
fn malformed_card_bin_keeps_the_order() {
    let inputs = RankingInputs {
        card_bin: Some("41x1".to_string()),
        ..card_inputs()
    };
    let output = rerank(&enabled(), eligible(), &inputs, false);
    assert_eq!(summary(&output), summary(&eligible()));
}

#[test]
fn negative_amount_keeps_the_order() {
    let inputs = RankingInputs {
        amount: MinorUnit::new(-1),
        ..card_inputs()
    };
    let output = rerank(&enabled(), eligible(), &inputs, false);
    assert_eq!(summary(&output), summary(&eligible()));
}

#[test]
fn invalid_config_at_request_time_keeps_the_order() {
    // Startup validation should stop this; if it ever slips through, payments still route.
    let mut config = enabled();
    config.min_success_rate = 2.0;
    let output = rerank(&config, eligible(), &card_inputs(), false);
    assert_eq!(summary(&output), summary(&eligible()));
}

#[test]
fn output_is_always_a_permutation_of_the_input() {
    let bins = [None, Some("424242"), Some("411111"), Some("bad")];
    let networks = [None, Some(CardNetwork::Visa), Some(CardNetwork::RuPay)];
    let currencies = [Currency::USD, Currency::INR];
    for bin in bins {
        for network in &networks {
            for currency in currencies {
                for explicit in [false, true] {
                    let inputs = RankingInputs {
                        currency,
                        card_bin: bin.map(str::to_string),
                        card_network: network.clone(),
                        ..card_inputs()
                    };
                    let mut output = summary(&rerank(&enabled(), eligible(), &inputs, explicit));
                    let mut input = summary(&eligible());
                    output.sort();
                    input.sort();
                    assert_eq!(output, input);
                }
            }
        }
    }
}

// --- Startup validation -------------------------------------------------------------------------

#[test]
fn spec_example_config_passes_validation() {
    enabled().validate().expect("SPEC example is valid");
}

#[test]
fn out_of_range_bps_fails_validation() {
    let config = load(
        r#"
[[cost_aware_routing.fees]]
connector = "stripe_test"
fixed_minor = 0
bps = 20000
"#,
    );
    let error = config
        .validate()
        .expect_err("bps above 10000 must be rejected");
    assert!(error.to_string().contains("cost_aware_routing.fees"));
}

#[test]
fn invalid_floor_fails_validation_even_when_disabled() {
    let config = CostAwareRoutingConfig {
        min_success_rate: 1.5,
        ..disabled()
    };
    assert!(config.validate().is_err());
}
