#![cfg(feature = "v1")]

use api_models::payment_methods::{PaymentMethodMigrate, PaymentMethodRecord};
use common_utils::id_type;
use hyperswitch_masking::PeekInterface;
use serde_json::json;

fn record() -> PaymentMethodRecord {
    serde_json::from_value(json!({
        "customer_id": "cus_000007",
        "name": "Customer name",
        "raw_card_number": "4242424242424242",
        "card_expiry_month": "01",
        "card_expiry_year": "2039",
        "payment_method": "card",
        "payment_instrument_id": "card_synthetic",
        "connector_customer_id": "cus_000007",
        "original_transaction_id": "000007_NETWORK_REF",
        "billing_address_zip": "00007"
    }))
    .expect("synthetic record")
}

fn convert(record: &PaymentMethodRecord) -> PaymentMethodMigrate {
    let merchant: id_type::MerchantId =
        serde_json::from_value(json!("merchant_synthetic")).unwrap();
    let mcas: Vec<id_type::MerchantConnectorAccountId> =
        serde_json::from_value(json!(["mca_synthetic"])).unwrap();
    PaymentMethodMigrate::try_from((record, merchant, Some(&mcas))).expect("migration conversion")
}

#[test]
fn legacy_conversion_remains_unchanged_when_opt_in_is_absent() {
    let source = record();
    assert!(!source.preserve_source_data);
    let request = convert(&source);
    assert!(request.billing.is_none());
    assert_eq!(
        request.card.unwrap().card_holder_name.unwrap().peek(),
        "Customer name"
    );
    assert!(request.network_token.is_some());
    let wire = serde_json::to_value(request.connector_mandate_details.unwrap()).unwrap();
    assert!(wire.to_string().contains("card_synthetic"));
    assert!(!wire.to_string().contains("cus_000007"));
}

#[test]
fn strict_conversion_preserves_partial_billing_and_separate_names_without_a_network_token() {
    let mut source = record();
    source.preserve_source_data = true;
    let request = convert(&source);
    assert_eq!(request.customer_id.unwrap().get_string_repr(), "cus_000007");
    assert_eq!(
        request.network_transaction_id.as_deref(),
        Some("000007_NETWORK_REF")
    );
    assert!(request.network_token.is_none());
    assert!(request.card.unwrap().card_holder_name.is_none());
    let address = request.billing.unwrap().address.unwrap();
    assert_eq!(address.zip.unwrap().peek(), "00007");
    assert!(address.first_name.is_none() && address.line1.is_none() && address.country.is_none());
    let wire = serde_json::to_value(request.connector_mandate_details.unwrap()).unwrap();
    let serialized = wire.to_string();
    assert!(serialized.contains("card_synthetic") && serialized.contains("cus_000007"));
    assert!(serialized.contains("mca_synthetic"));
}

#[test]
fn strict_conversion_does_not_invent_empty_billing_or_missing_ntid() {
    let mut source = record();
    source.preserve_source_data = true;
    source.billing_address_zip = None;
    source.original_transaction_id = None;
    let request = convert(&source);
    assert!(request.billing.is_none());
    assert!(request.network_transaction_id.is_none());
    assert!(request.network_token.is_none());
}

#[test]
fn strict_holder_name_is_preserved_when_supplied() {
    let mut source = record();
    source.preserve_source_data = true;
    source.card_holder_name = Some("Separate holder".to_string().into());
    assert_eq!(
        convert(&source)
            .card
            .unwrap()
            .card_holder_name
            .unwrap()
            .peek(),
        "Separate holder"
    );
}

#[test]
fn every_partial_address_component_can_be_preserved_without_a_first_name() {
    for (field, value) in [
        ("billing_address_line1", "Partial line"),
        ("billing_address_line2", "Suite"),
        ("billing_address_line3", "Extra"),
        ("billing_address_city", "City"),
        ("billing_address_state", "CA"),
        ("billing_address_zip", "00007"),
        ("billing_address_country", "US"),
        ("billing_address_last_name", "Name"),
    ] {
        let mut wire = json!({"customer_id":"cus_000007"});
        wire[field] = json!(value);
        let mut source: PaymentMethodRecord = serde_json::from_value(wire.take()).unwrap();
        source.preserve_source_data = true;
        let address = convert(&source).billing.unwrap().address.unwrap();
        assert!(address.first_name.is_none());
        assert!(serde_json::to_string(&address).unwrap().contains(value));
    }
}

#[test]
fn a_csv_field_cannot_enable_strict_mode() {
    let csv = b"customer_id,preserve_source_data\ncus_000007,true\n";
    let source = csv::Reader::from_reader(csv.as_slice())
        .deserialize::<PaymentMethodRecord>()
        .next()
        .unwrap()
        .unwrap();
    assert!(!source.preserve_source_data);
}

#[test]
fn partial_network_token_input_fails_without_fabricated_fields() {
    let mut source = record();
    source.preserve_source_data = true;
    source.network_token_expiry_month = Some("01".to_string().into());
    let merchant: id_type::MerchantId =
        serde_json::from_value(json!("merchant_synthetic")).unwrap();
    let mcas = serde_json::from_value::<Vec<id_type::MerchantConnectorAccountId>>(json!([
        "mca_synthetic"
    ]))
    .unwrap();
    assert!(PaymentMethodMigrate::try_from((&source, merchant, Some(&mcas))).is_err());
}

#[test]
fn complete_explicit_network_token_still_converts() {
    let mut source = record();
    source.preserve_source_data = true;
    source.network_token_number = Some("4242424242424242".parse().unwrap());
    source.network_token_expiry_month = Some("01".to_string().into());
    source.network_token_expiry_year = Some("2039".to_string().into());
    source.network_token_requestor_ref_id = Some("synthetic_requestor".into());
    assert!(convert(&source).network_token.is_some());
}

#[test]
fn ach_preserves_secret_strings_holder_and_connector_references_without_card_data() {
    for holder in ["personal", "business"] {
        let mut source: PaymentMethodRecord = serde_json::from_value(json!({
            "customer_id":"cus_000007", "payment_method":"bank_debit", "payment_method_type":"ach",
            "payment_instrument_id":"ba_synthetic", "connector_customer_id":"cus_000007",
            "account_number":"000123456789", "routing_number":"001234561",
            "bank_holder_type":holder, "bank_account_holder_name":"Separate bank holder"
        }))
        .unwrap();
        source.preserve_source_data = true;
        let request = convert(&source);
        assert!(
            request.card.is_none() && request.network_token.is_none() && request.billing.is_none()
        );
        assert_eq!(request.customer_id.unwrap().get_string_repr(), "cus_000007");
        let data = serde_json::to_string(&request.payment_method_data.unwrap()).unwrap();
        for expected in ["000123456789", "001234561", holder, "Separate bank holder"] {
            assert!(data.contains(expected));
        }
        assert!(!data.contains("country") && !data.contains("currency"));
        let mandate = serde_json::to_string(&request.connector_mandate_details.unwrap()).unwrap();
        for expected in ["ba_synthetic", "cus_000007", "ach", "mca_synthetic"] {
            assert!(mandate.contains(expected));
        }
    }
}
