#![cfg(feature = "v1")]

use api_models::payment_methods::PaymentMethodRecord;
use common_utils::id_type;
use hyperswitch_domain_models::payment_methods::{
    validate_migration_connector_customer_reuse, ConnectorCustomerDetails,
    PaymentMethodCustomerMigrate,
};
use serde_json::json;

fn incoming() -> Vec<ConnectorCustomerDetails> {
    vec![ConnectorCustomerDetails {
        connector_customer_id: "cus_000007".into(),
        merchant_connector_id: serde_json::from_value(json!("mca_synthetic")).unwrap(),
    }]
}

#[test]
fn exact_matching_reference_reuses_customer_without_changing_other_connector_entries() {
    let existing = json!({"mca_synthetic":"cus_000007", "mca_other":"cus_other"});
    let before = existing.clone();
    assert!(validate_migration_connector_customer_reuse(Some(&existing), &incoming()).is_ok());
    assert_eq!(existing, before);
}

#[test]
fn missing_malformed_or_conflicting_mappings_require_reconciliation() {
    for existing in [
        None,
        Some(json!({})),
        Some(json!([])),
        Some(json!({"mca_synthetic":null})),
        Some(json!({"mca_synthetic":"cus_DIFFERENT_PRIVATE"})),
    ] {
        let error = validate_migration_connector_customer_reuse(existing.as_ref(), &incoming())
            .unwrap_err();
        assert!(!error.to_string().contains("cus_DIFFERENT_PRIVATE"));
        assert!(!error.to_string().contains("cus_000007"));
    }
}

#[test]
fn exact_customer_id_and_strict_flag_survive_customer_conversion_for_cards_and_ach() {
    let merchant: id_type::MerchantId =
        serde_json::from_value(json!("merchant_synthetic")).unwrap();
    let mcas: Vec<id_type::MerchantConnectorAccountId> =
        serde_json::from_value(json!(["mca_synthetic"])).unwrap();
    for method in ["card", "bank_debit"] {
        let mut record: PaymentMethodRecord = serde_json::from_value(json!({
            "customer_id":"cus_000007", "connector_customer_id":"cus_000007", "payment_method":method
        })).unwrap();
        record.preserve_source_data = true;
        let customer =
            PaymentMethodCustomerMigrate::try_from((record, merchant.clone(), Some(&mcas)))
                .unwrap();
        assert!(customer.preserve_source_data);
        assert_eq!(
            customer.customer.customer_id.unwrap().get_string_repr(),
            "cus_000007"
        );
        assert!(customer.customer.name.is_none() && customer.customer.email.is_none());
        let details = customer.connector_customer_details.unwrap();
        assert_eq!(details[0].connector_customer_id, "cus_000007");
        assert_eq!(
            details[0].merchant_connector_id.get_string_repr(),
            "mca_synthetic"
        );
    }
}
