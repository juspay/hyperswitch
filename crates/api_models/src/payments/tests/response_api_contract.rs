use super::super::*;

#[derive(Debug, serde::Serialize)]
struct TestPaymentsResponse {
    #[serde(serialize_with = "serialize_payment_method_data_response")]
    payment_method_data: Option<PaymentMethodDataResponseWithBilling>,
}

#[test]
fn test_reward_payment_response() {
    let payment_method_response_with_billing = PaymentMethodDataResponseWithBilling {
        payment_method_data: Some(PaymentMethodDataResponse::Reward {}),
        billing: None,
    };

    let payments_response = TestPaymentsResponse {
        payment_method_data: Some(payment_method_response_with_billing),
    };

    let expected_response = r#"{"payment_method_data":"reward"}"#;

    let stringified_payments_response = payments_response.encode_to_string_of_json();
    assert_eq!(stringified_payments_response.unwrap(), expected_response);
}

#[cfg(feature = "v1")]
#[test]
fn test_fingerprint_type_serialization() {
    assert_eq!(
        serde_json::to_value(FingerprintType::Dpan).unwrap(),
        serde_json::json!("dpan")
    );
    assert_eq!(
        serde_json::to_value(FingerprintType::Fpan).unwrap(),
        serde_json::json!("fpan")
    );
}

#[cfg(feature = "v1")]
#[test]
fn test_connector_request_reference_id_serialization() {
    let now = common_utils::date_time::now();
    let mut attempt = PaymentAttemptResponse {
        attempt_id: "pay_example_payment_id_1".to_string(),
        status: enums::AttemptStatus::Charged,
        amount: MinorUnit::new(1000),
        order_tax_amount: None,
        currency: Some(enums::Currency::USD),
        connector: Some("stripe".to_string()),
        error_message: None,
        payment_method: Some(enums::PaymentMethod::Card),
        connector_transaction_id: Some("txn_123".to_string()),
        capture_method: Some(enums::CaptureMethod::Automatic),
        authentication_type: Some(enums::AuthenticationType::NoThreeDs),
        created_at: now,
        modified_at: now,
        cancellation_reason: None,
        mandate_id: None,
        error_code: None,
        payment_token: None,
        connector_metadata: None,
        payment_experience: None,
        payment_method_type: Some(enums::PaymentMethodType::Credit),
        reference_id: Some("order_123".to_string()),
        connector_request_reference_id: Some("example_connector_request_ref_123".to_string()),
        unified_code: None,
        unified_message: None,
        client_source: None,
        client_version: None,
        error_details: None,
    };

    let with_ref = serde_json::to_value(&attempt).unwrap();
    assert_eq!(
        with_ref.get("connector_request_reference_id"),
        Some(&serde_json::json!("example_connector_request_ref_123"))
    );

    attempt.connector_request_reference_id = None;
    let without_ref = serde_json::to_value(&attempt).unwrap();
    assert!(without_ref.get("connector_request_reference_id").is_none());
}
