//! Verify migration conversion preserves supported fields without inventing CVC.
use super::*;

// Preserve JSON indexing's missing-field-as-null behavior using checked access.
fn json_at(value: &serde_json::Value, pointer: &str) -> serde_json::Value {
    value.pointer(pointer).cloned().unwrap_or_default()
}

fn record() -> pm_api::PaymentMethodRecord {
    serde_json::from_value(serde_json::json!({
        "customer_id": "45630_source_customer", "name": "Customer Name", "email": "customer@example.com",
        "raw_card_number": "4242424242424242", "card_expiry_month": "7", "card_expiry_year": "35",
        "card_holder_name": "Cardholder Name", "nick_name": "Original Nickname", "card_scheme": "visa",
        "payment_method": "card", "payment_method_type": "credit",
        "billing_address_line1": "Address line one", "billing_address_line2": "Address line two",
        "billing_address_line3": "Address line three", "billing_address_city": "City", "billing_address_country": "CA",
        "billing_address_zip": "Zip", "billing_address_state": "State",
        "billing_address_first_name": "Billing First", "billing_address_last_name": "Billing Last"
    })).expect("fixture")
}

#[test]
fn migration_card_payload_uses_global_customer_and_never_fabricates_cvc() {
    let card = MigrationCardInput::try_from(&record()).expect("card");
    let customer = id_type::GlobalCustomerId::new_unchecked(
        "0a_cus_01926c58bc6e77c09e809964e72af8c8".to_string(),
    );
    let payload = serde_json::to_value(card.payload(customer.clone())).expect("payload");
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/card.json")).expect("wire fixture");
    fn assert_fixture(expected: &serde_json::Value, actual: &serde_json::Value) {
        if let serde_json::Value::Object(fields) = expected {
            for (key, value) in fields {
                let actual_field = actual.get(key).cloned().unwrap_or_default();
                assert_fixture(value, &actual_field);
            }
        } else {
            assert_eq!(expected, actual);
        }
    }
    assert_fixture(&fixture, &payload);
    assert_eq!(
        json_at(&payload, "/customer_id"),
        customer.get_string_repr()
    );
    assert_eq!(json_at(&payload, "/storage_type"), "persistent");
    assert_eq!(json_at(&payload, "/payment_method_type"), "card");
    assert_eq!(json_at(&payload, "/payment_method_subtype"), "credit");
    assert_eq!(
        json_at(&payload, "/payment_method_data/card/card_cvc"),
        serde_json::Value::Null
    );
    assert_eq!(
        json_at(&payload, "/payment_method_data/card/card_number"),
        "4242424242424242"
    );
    assert_eq!(
        json_at(&payload, "/payment_method_data/card/card_exp_month"),
        "07"
    );
    assert_eq!(
        json_at(&payload, "/payment_method_data/card/card_exp_year"),
        "2035"
    );
    assert_eq!(
        json_at(&payload, "/payment_method_data/card/card_holder_name"),
        "Cardholder Name"
    );
    assert_eq!(
        json_at(&payload, "/payment_method_data/card/nick_name"),
        "Original Nickname"
    );
    assert_eq!(
        json_at(&payload, "/billing/address/first_name"),
        "Billing First"
    );
    assert_eq!(
        json_at(&payload, "/billing/address/line3"),
        "Address line three"
    );
    assert_eq!(json_at(&payload, "/billing/address/country"), "CA");
    assert_eq!(
        json_at(&payload, "/network_tokenization"),
        serde_json::Value::Null
    );
}

#[test]
fn unsupported_fields_are_explicitly_rejected() {
    let fixture = serde_json::to_value(record()).expect("record");
    for (field, value) in [
        (
            "connector_mandate_request_reference_id",
            serde_json::json!("reference"),
        ),
        ("original_transaction_amount", serde_json::json!(100)),
        (
            "network_token_number",
            serde_json::json!("4242424242424242"),
        ),
        ("account_number", serde_json::json!("bank_account")),
        ("phone", serde_json::json!("phone_number")),
        ("card_number_masked", serde_json::json!("4242XXXX4242")),
    ] {
        let mut value_with_field = fixture.clone();
        *value_with_field.get_mut(field).expect("fixture field") = value;
        let row: pm_api::PaymentMethodRecord =
            serde_json::from_value(value_with_field).expect("record");
        let error = MigrationCardInput::try_from(&row).expect_err("unsupported");
        assert_eq!(error.code.to_string(), "migration_card_input_unsupported");
        assert_eq!(error.stage, pm_api::ModularMigrationStage::Input);
        assert_eq!(error.fields, vec![field]);
    }
}

fn invalid_fields(row: &pm_api::PaymentMethodRecord) -> (String, Vec<String>) {
    let error = MigrationCardInput::try_from(row).expect_err("invalid card");
    (error.code.to_string(), error.fields)
}

#[test]
fn raw_pan_expiry_and_card_network_are_validated() {
    let invalid = |field: &str| {
        (
            "migration_card_input_invalid".to_string(),
            vec![field.to_string()],
        )
    };
    let mut row = record();
    row.raw_card_number = None;
    assert_eq!(invalid_fields(&row), invalid("raw_card_number"));
    row = record();
    row.raw_card_number = Some("4242424242424243".to_string().into());
    assert_eq!(invalid_fields(&row), invalid("raw_card_number"));
    row = record();
    row.card_expiry_month = Some("13".to_string().into());
    assert_eq!(invalid_fields(&row), invalid("card_expiry"));
    row = record();
    row.card_expiry_month = None;
    assert_eq!(invalid_fields(&row), invalid("card_expiry_month"));
    row = record();
    row.card_expiry_year = Some("2000".to_string().into());
    assert_eq!(invalid_fields(&row), invalid("card_expiry"));
    row = record();
    row.card_scheme = Some("unsupported_network".to_string());
    assert_eq!(invalid_fields(&row), invalid("card_scheme"));
}

#[test]
fn a_card_expiring_this_month_is_valid_and_last_month_is_not() {
    let now = date_time::now();
    let expiry = |date: time::PrimitiveDateTime| {
        let mut row = record();
        row.card_expiry_month = Some(u8::from(date.month()).to_string().into());
        row.card_expiry_year = Some(date.year().to_string().into());
        MigrationCardInput::try_from(&row)
    };
    assert!(expiry(now).is_ok());
    let last_month = now.replace_day(1).expect("first day") - time::Duration::days(1);
    assert!(expiry(last_month).is_err());
}

#[test]
fn unsupported_payment_method_and_subtype_are_rejected() {
    let unsupported = |field: &str| {
        (
            "migration_card_input_unsupported".to_string(),
            vec![field.to_string()],
        )
    };
    let mut row = record();
    row.payment_method = Some(common_enums::PaymentMethod::BankDebit);
    assert_eq!(invalid_fields(&row), unsupported("payment_method"));
    row = record();
    row.payment_method_type = Some(common_enums::PaymentMethodType::Ach);
    assert_eq!(invalid_fields(&row), unsupported("payment_method_type"));
}

#[test]
fn migration_transport_uses_existing_modular_path_and_json_contract() {
    use hyperswitch_interfaces::micro_service::ClientOperation;
    assert_eq!(CreateMigrationPaymentMethod::METHOD, request::Method::Post);
    assert_eq!(
        CreateMigrationPaymentMethod::PATH_TEMPLATE,
        "/{prefix}/payment-methods"
    );
    let request = CreateMigrationPaymentMethodRequest {
        card: MigrationCardInput::try_from(&record()).expect("card"),
        customer_id: id_type::GlobalCustomerId::new_unchecked(
            "0a_cus_01926c58bc6e77c09e809964e72af8c8".to_string(),
        ),
        modular_service_prefix: "v1".to_string(),
    };
    let payload = CreateMigrationPaymentMethod
        .transform_request(&request)
        .expect("conversion");
    assert_eq!(
        payload.storage_type,
        Some(common_enums::StorageType::Persistent)
    );
    assert!(CreateMigrationPaymentMethod.body(payload).is_some());
}

// ---- Network transaction ID and connector token ----

const NTID: &str = "123456789012345";
const TOKEN: &str = "pm_synthetic_token_one";
const CONNECTOR_CUSTOMER: &str = "cus_synthetic_one";

fn record_with(fields: serde_json::Value) -> pm_api::PaymentMethodRecord {
    let mut value = serde_json::to_value(record()).expect("record");
    for (field, field_value) in fields.as_object().expect("fields") {
        *value.get_mut(field).expect("record field") = field_value.clone();
    }
    serde_json::from_value(value).expect("record")
}

fn connector() -> id_type::MerchantConnectorAccountId {
    id_type::MerchantConnectorAccountId::wrap("mca_one".to_string()).expect("connector")
}

fn update_payload(fields: serde_json::Value) -> Option<serde_json::Value> {
    MigrationCardInput::try_from(&record_with(fields))
        .expect("card")
        .connector_details
        .update_payload(Some(&connector()))
        .map(|payload| serde_json::to_value(payload).expect("payload"))
}

#[test]
fn rows_without_connector_details_need_no_update() {
    assert!(update_payload(serde_json::json!({})).is_none());
}

#[test]
fn ntid_only_updates_only_the_ntid() {
    let payload =
        update_payload(serde_json::json!({ "original_transaction_id": NTID })).expect("update");
    assert_eq!(json_at(&payload, "/network_transaction_id"), NTID);
    assert!(json_at(&payload, "/connector_token_details").is_null());
}

#[test]
fn token_only_is_stored_under_the_one_connector() {
    let payload = update_payload(serde_json::json!({
        "payment_instrument_id": TOKEN, "connector_customer_id": CONNECTOR_CUSTOMER
    }))
    .expect("update");
    assert!(json_at(&payload, "/network_transaction_id").is_null());
    assert_eq!(
        json_at(&payload, "/connector_token_details"),
        serde_json::json!({
            "connector_id": "mca_one", "token_type": "multi_use", "status": "active",
            "connector_token_request_reference_id": null,
            "original_payment_authorized_amount": null,
            "original_payment_authorized_currency": null, "metadata": null,
            "connector_customer_id": CONNECTOR_CUSTOMER, "token": TOKEN
        })
    );
}

#[test]
fn ntid_and_token_go_in_one_update_that_matches_the_wire_fixture() {
    let payload = update_payload(serde_json::json!({
        "original_transaction_id": NTID,
        "payment_instrument_id": TOKEN, "connector_customer_id": CONNECTOR_CUSTOMER
    }))
    .expect("update");
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/update.json")).expect("wire fixture");
    assert_eq!(payload, fixture);
}

#[test]
fn a_token_is_never_sent_without_its_connector() {
    let details = MigrationCardInput::try_from(&record_with(serde_json::json!({
        "payment_instrument_id": TOKEN, "connector_customer_id": CONNECTOR_CUSTOMER
    })))
    .expect("card")
    .connector_details;
    assert!(details.update_payload(None).is_none());
}

#[test]
fn token_and_connector_customer_come_together() {
    let invalid = |field: &str| {
        (
            "migration_card_input_invalid".to_string(),
            vec![field.to_string()],
        )
    };
    assert_eq!(
        invalid_fields(&record_with(
            serde_json::json!({ "payment_instrument_id": TOKEN })
        )),
        invalid("connector_customer_id")
    );
    assert_eq!(
        invalid_fields(&record_with(
            serde_json::json!({ "connector_customer_id": CONNECTOR_CUSTOMER })
        )),
        invalid("payment_instrument_id")
    );
}

#[test]
fn bad_connector_values_name_the_field_and_never_the_value() {
    let too_long_token = format!("pm_{}", "a".repeat(126));
    let too_long_ntid = "9".repeat(256);
    let cases = [
        (
            serde_json::json!({ "original_transaction_id": "1045 57651805572" }),
            "original_transaction_id",
            "1045 57651805572".to_string(),
        ),
        (
            serde_json::json!({ "original_transaction_id": too_long_ntid }),
            "original_transaction_id",
            too_long_ntid.clone(),
        ),
        (
            serde_json::json!({
                "payment_instrument_id": " pm_padded", "connector_customer_id": CONNECTOR_CUSTOMER
            }),
            "payment_instrument_id",
            "pm_padded".to_string(),
        ),
        (
            serde_json::json!({
                "payment_instrument_id": too_long_token, "connector_customer_id": CONNECTOR_CUSTOMER
            }),
            "payment_instrument_id",
            too_long_token.clone(),
        ),
        (
            serde_json::json!({
                "payment_instrument_id": TOKEN, "connector_customer_id": "cus_with\u{0007}bell"
            }),
            "connector_customer_id",
            "cus_with".to_string(),
        ),
        (
            serde_json::json!({
                "payment_instrument_id": TOKEN, "connector_customer_id": "cus_tab\tbed"
            }),
            "connector_customer_id",
            "cus_tab".to_string(),
        ),
    ];
    for (fields, field, value) in cases {
        let error = MigrationCardInput::try_from(&record_with(fields)).expect_err("invalid");
        assert_eq!(error.code.to_string(), "migration_card_input_invalid");
        assert_eq!(error.stage, pm_api::ModularMigrationStage::Input);
        assert_eq!(error.fields, vec![field]);
        let reported = serde_json::to_string(&error).expect("error");
        assert!(!reported.contains(&value), "leaked {value}: {reported}");
    }
    // At the column limits the values are accepted.
    assert!(
        MigrationCardInput::try_from(&record_with(serde_json::json!({
            "original_transaction_id": "9".repeat(255),
            "payment_instrument_id": format!("pm_{}", "a".repeat(125)),
            "connector_customer_id": format!("cus_{}", "a".repeat(124))
        })))
        .is_ok()
    );
}
