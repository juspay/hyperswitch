#![cfg(feature = "v1")]

use actix_multipart::form::{bytes::Bytes, text::Text};
use payment_methods::core::migration::PaymentMethodsMigrateForm;
use serde_json::json;

fn form(csv: &'static str, strict: Option<bool>) -> PaymentMethodsMigrateForm {
    PaymentMethodsMigrateForm {
        file: Bytes {
            data: bytes::Bytes::from_static(csv.as_bytes()),
            content_type: None,
            file_name: None,
        },
        merchant_id: Text(serde_json::from_value(json!("merchant_synthetic")).unwrap()),
        merchant_connector_id: Some(Text(
            serde_json::from_value(json!("mca_synthetic")).unwrap(),
        )),
        merchant_connector_ids: None,
        preserve_source_data: strict.map(Text),
    }
}

#[test]
fn strict_form_sets_internal_conversion_flag_but_csv_cannot() {
    let csv = "customer_id,preserve_source_data\ncus_000007,true\n";
    for strict in [None, Some(false), Some(true)] {
        let (_, records, _) = form(csv, strict)
            .validate_and_get_payment_method_records()
            .unwrap();
        assert_eq!(records[0].preserve_source_data, strict == Some(true));
    }
}

#[test]
fn strict_form_accepts_matching_single_mca_and_exact_customer() {
    let (_, records, _) = form("customer_id,merchant_connector_id,merchant_id\ncus_000007,mca_synthetic,merchant_synthetic\n", Some(true))
        .validate_and_get_payment_method_records().unwrap();
    assert_eq!(records[0].customer_id.get_string_repr(), "cus_000007");
    assert!(records[0].preserve_source_data);
}

#[test]
fn strict_form_rejects_different_row_merchant_or_mca_before_writes() {
    for csv in [
        "customer_id,merchant_connector_id\ncus_000007,mca_other\n",
        "customer_id,merchant_id\ncus_000007,merchant_other\n",
    ] {
        assert!(form(csv, Some(true))
            .validate_and_get_payment_method_records()
            .is_err());
        // Preserve the old parser contract for callers that did not opt in.
        assert!(form(csv, None)
            .validate_and_get_payment_method_records()
            .is_ok());
    }
}

#[test]
fn strict_form_does_not_fan_out_a_token_to_multiple_mcas() {
    let mut value = form("customer_id\ncus_000007\n", Some(true));
    value.merchant_connector_id = None;
    value.merchant_connector_ids = Some(Text("mca_first,mca_second".into()));
    assert!(value.validate_and_get_payment_method_records().is_err());
}
