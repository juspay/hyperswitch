//! The recipient's email and date of birth, and Stripe's digital asset category.

use hyperswitch_masking::{masked_serialize, PeekInterface};
use serde_json::json;

use super::super::*;

fn recipient(fields: serde_json::Value) -> serde_json::Result<RecipientDetails> {
    serde_json::from_value(fields)
}

/// A recipient as it was stored before the email and the date of birth existed.
fn old_recipient() -> serde_json::Value {
    json!({
        "account": {"type": "wallet", "wallet_id": "wallet_8891"},
        "phone_number": "9123456789",
        "tax_id": null,
        "address": {"first_name": "Jane", "last_name": "Doe", "city": "Paris", "country": "FR"}
    })
}

fn with_field(mut recipient: serde_json::Value, field: &str, value: &str) -> serde_json::Value {
    recipient
        .as_object_mut()
        .unwrap()
        .insert(field.to_string(), json!(value));
    recipient
}

fn full_recipient() -> serde_json::Value {
    with_field(
        with_field(old_recipient(), "email", "jane@example.com"),
        "date_of_birth",
        "1990-06-15",
    )
}

#[test]
fn recipient_email_and_date_of_birth_are_parsed_and_stored() {
    let parsed = recipient(full_recipient()).unwrap();

    assert_eq!(
        parsed.email.as_ref().unwrap().peek(),
        &"jane@example.com".to_string()
    );
    assert_eq!(
        parsed.date_of_birth.as_ref().unwrap().peek(),
        &time::macros::date!(1990 - 06 - 15)
    );

    // The payment intent stores the recipient as this JSON, encrypted.
    let stored = parsed.encode_to_value().unwrap();
    assert_eq!(stored.get("email"), Some(&json!("jane@example.com")));
    assert_eq!(stored.get("date_of_birth"), Some(&json!("1990-06-15")));
    assert_eq!(recipient(stored).unwrap(), parsed);
}

#[test]
fn recipient_stored_without_the_new_fields_still_loads() {
    let parsed = recipient(old_recipient()).unwrap();

    assert!(parsed.email.is_none());
    assert!(parsed.date_of_birth.is_none());
    assert_eq!(parsed.phone_number.unwrap().peek(), "9123456789");
}

#[test]
fn recipient_response_masks_the_email_and_omits_the_date_of_birth() {
    let parsed = recipient(full_recipient()).unwrap();
    let response = MaskedRecipientDetails::from(parsed.clone());
    let body = serde_json::to_value(&response).unwrap();

    assert_eq!(body.get("email"), Some(&json!("ja**@example.com")));
    assert!(body.get("date_of_birth").is_none());

    // Logs use Debug and the masked serializer, for the request as well as the response.
    for logged in [
        body.to_string(),
        format!("{response:?}"),
        format!("{parsed:?}"),
        masked_serialize(&parsed).unwrap().to_string(),
    ] {
        assert!(!logged.contains("jane@"), "email is exposed: {logged}");
        assert!(
            !logged.contains("1990"),
            "date of birth is exposed: {logged}"
        );
    }
}

#[test]
fn invalid_recipient_fields_are_rejected() {
    for (field, value) in [
        ("email", "not-an-email"),
        ("email", ""),
        ("date_of_birth", "15-06-1990"),
        ("date_of_birth", "1990-02-30"),
        ("date_of_birth", ""),
    ] {
        assert!(
            recipient(with_field(old_recipient(), field, value)).is_err(),
            "{field}: {value:?}"
        );
    }
}

#[test]
fn stripe_digital_asset_category_uses_stripes_names() {
    for (category, name) in [
        (StripeDigitalAssetCategory::Stablecoin, "stablecoin"),
        (
            StripeDigitalAssetCategory::BlockchainNative,
            "blockchain_native",
        ),
        (StripeDigitalAssetCategory::Nft, "nft"),
        (StripeDigitalAssetCategory::OtherNonFiat, "other_non_fiat"),
    ] {
        assert_eq!(serde_json::to_value(category).unwrap(), json!(name));
        let metadata: StripeConnectorMetadata =
            serde_json::from_value(json!({"digital_asset_category": name})).unwrap();
        assert_eq!(metadata.digital_asset_category, Some(category));
    }
}

#[test]
fn stripe_metadata_without_the_category_is_unchanged() {
    // Both what merchants send today and what is already stored.
    let stored = json!({"error_on_requires_action": true});
    let metadata: StripeConnectorMetadata = serde_json::from_value(stored.clone()).unwrap();

    assert!(metadata.digital_asset_category.is_none());
    assert_eq!(metadata.encode_to_value().unwrap(), stored);

    // Unknown keys stay accepted, so a wrongly named category key is dropped, not rejected.
    let wrongly_named = json!({"digital_asset_type": "nft"});
    let metadata: StripeConnectorMetadata = serde_json::from_value(wrongly_named).unwrap();
    assert!(metadata.digital_asset_category.is_none());
}

#[test]
fn unknown_digital_asset_category_is_rejected_with_the_allowed_values() {
    let error = serde_json::from_value::<StripeConnectorMetadata>(
        json!({"digital_asset_category": "bitcoin"}),
    )
    .unwrap_err()
    .to_string();

    for expected in [
        "bitcoin",
        "stablecoin",
        "blockchain_native",
        "nft",
        "other_non_fiat",
    ] {
        assert!(error.contains(expected), "{expected} is missing: {error}");
    }
}

#[cfg(feature = "v1")]
#[test]
fn payments_request_accepts_the_new_fields_and_works_without_them() {
    let request = |recipient: serde_json::Value, stripe: serde_json::Value| {
        serde_json::from_value::<PaymentsRequest>(json!({
            "amount": 10000, "currency": "EUR", "is_account_funded_transaction": true,
            "recipient_details": recipient, "connector_metadata": {"stripe": stripe}
        }))
        .unwrap()
    };

    let with_fields = request(
        full_recipient(),
        json!({"digital_asset_category": "blockchain_native"}),
    );
    assert_eq!(
        with_fields.recipient_details,
        Some(recipient(full_recipient()).unwrap())
    );
    // This is the value stored on the payment intent.
    let stored_metadata = with_fields.get_connector_metadata_as_value().unwrap();
    assert_eq!(
        stored_metadata
            .as_ref()
            .and_then(|value| value.get("stripe")),
        Some(
            &json!({"error_on_requires_action": null, "digital_asset_category": "blockchain_native"})
        )
    );

    let without_fields = request(old_recipient(), json!({"error_on_requires_action": true}));
    assert!(without_fields.recipient_details.unwrap().email.is_none());
}
