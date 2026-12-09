//! deja: stand-ins for secret JSON that has no type for its fields.
//!
//! Hyperswitch encrypts some values as `Secret<serde_json::Value>`. A typed value is encoded to
//! JSON before it is encrypted (`create_encrypted_data`, `#[encrypt(ty = Value)]`) and parsed
//! back into its type only by whoever reads it (`parse_value`). At the encryption boundary the
//! type is gone, so a recording cannot tell the document's secrets from its tags.
//!
//! This module finds the type again. The document is tried against each type hyperswitch stores
//! this way, and its stand-in is taken from the type it is exactly: parsed into the type and
//! encoded back, it is the same document. The fields that type marks secret are replaced; the
//! others, such as `auth_type` or `card_network`, are kept.
//!
//! A `#[serde(untagged)]` enum is how hyperswitch usually parses one of several shapes. It is
//! not used here because it takes the first variant that parses, and a type whose fields are all
//! optional (`Address`, `CustomerData`) parses almost any object. The check has to be that the
//! type describes every field of the document, and to move on to the next type when it does not.
//!
//! A document no listed type is exactly is not guessed at: the caller withholds it from the
//! recording.

use common_utils::{
    crypto::deja_capture::{kinds, typed_into},
    errors::{CustomResult, ParsingError},
};
use error_stack::{report, ResultExt};
use serde::{de::DeserializeOwned, Serialize};

/// A type's name and the stand-in for a document, when the document is exactly that type.
type Exact = fn(&serde_json::Value) -> Option<(&'static str, serde_json::Value)>;

/// The types hyperswitch encrypts as untyped JSON. A type missing here is safe: its documents
/// are withheld until it is added.
const SECRET_JSON_TYPES: &[Exact] = &[
    // `merchant_connector_account.connector_account_details`
    exactly::<crate::router_data::ConnectorAuthType>,
    // `payment_methods.payment_method_data`, `payment_attempt.encrypted_payment_method_data`
    exactly::<crate::payment_method_data::PaymentMethodsData>,
    // billing and shipping details of a payment, a payment method's billing address
    exactly::<crate::address::Address>,
    // a customer's default billing and shipping address
    exactly::<api_models::payments::AddressDetails>,
    // `payment_intent.customer_details`
    exactly::<crate::payments::payment_intent::CustomerData>,
    // `customers.document_details`
    exactly::<api_models::customers::CustomerDocumentDetails>,
    // `merchant_account.merchant_details`
    exactly::<api_models::admin::MerchantDetails>,
    // `merchant_connector_account.connector_wallets_details`
    exactly::<api_models::admin::ConnectorWalletDetails>,
    // Columns the storage models type as secret JSON and hyperswitch reads back by type.
    // `payment_attempt.payment_method_data`
    exactly::<api_models::payments::AdditionalPaymentData>,
    // `payment_attempt.customer_acceptance`, `payment_methods.customer_acceptance`
    exactly::<common_types::payments::CustomerAcceptance>,
    // `payment_intent.feature_metadata`
    exactly::<diesel_models::types::FeatureMetadata>,
    // `business_profile.default_fallback_routing`
    exactly::<Vec<api_models::routing::RoutableConnectorChoice>>,
    // `customers.connector_customer`
    connector_customers,
];

/// [`stand_in`] for a document already parsed: its stand-in by the type it is exactly, or
/// `None`. Registered with `router_env` at boot, for the captures below this crate.
pub fn typed_value(document: &serde_json::Value) -> Option<serde_json::Value> {
    typed(document).ok()
}

/// The stand-in for `real`, the bytes of secret JSON: every field its type marks secret
/// replaced, the rest kept. An error when it is not JSON, or is a document no type in
/// [`SECRET_JSON_TYPES`] is exactly.
pub fn stand_in(real: &[u8]) -> CustomResult<Vec<u8>, ParsingError> {
    let document: serde_json::Value = serde_json::from_slice(real)
        .change_context(ParsingError::StructParseFailure("secret JSON"))?;
    let stand_in = match &document {
        serde_json::Value::Object(_) | serde_json::Value::Array(_) => typed(&document)?,
        // A single value is a secret of its own, not a document.
        serde_json::Value::String(text) => String::from_utf8(kinds::text(text.as_bytes())?)
            .map(serde_json::Value::String)
            .change_context(ParsingError::EncodeError("json"))?,
        serde_json::Value::Number(number) => router_env::stand_in_values::json_number(number)
            .map_or(document.clone(), serde_json::Value::Number),
        serde_json::Value::Null | serde_json::Value::Bool(_) => document,
    };
    serde_json::to_vec(&stand_in).change_context(ParsingError::EncodeError("json"))
}

/// The stand-in for a document, from the type it is exactly. Several types may be exactly the
/// same document: an email alone is an address, customer data, and a map of strings. The one
/// that marks the most of it secret is taken, so no field a type declares secret is kept.
fn typed(document: &serde_json::Value) -> CustomResult<serde_json::Value, ParsingError> {
    SECRET_JSON_TYPES
        .iter()
        .filter_map(|exactly| exactly(document))
        .map(|(_, stand_in)| (replaced_leaves(document, &stand_in), stand_in))
        // The first of the types that replace the most.
        .reduce(|most, next| if next.0 > most.0 { next } else { most })
        .map(|(_, stand_in)| stand_in)
        .ok_or_else(|| {
            report!(ParsingError::StructParseFailure("secret JSON"))
                .attach_printable("no type hyperswitch stores as JSON is exactly this document")
        })
}

/// `customers.connector_customer`: a connector's customer id per merchant connector account,
/// none of it secret. In v1 it has no type of its own, and a map of strings would be exactly
/// any flat document, so it is told by its keys, which are merchant connector account ids.
fn connector_customers(document: &serde_json::Value) -> Option<(&'static str, serde_json::Value)> {
    let ids = document.as_object().filter(|ids| !ids.is_empty())?;
    ids.iter()
        .all(|(account, customer)| account.starts_with("mca_") && customer.is_string())
        .then(|| ("connector customers", document.clone()))
}

/// How many values of `document` its `stand_in` replaced.
fn replaced_leaves(document: &serde_json::Value, stand_in: &serde_json::Value) -> usize {
    match (document, stand_in) {
        (serde_json::Value::Object(real), serde_json::Value::Object(replaced)) => real
            .iter()
            .filter_map(|(key, member)| Some(replaced_leaves(member, replaced.get(key)?)))
            .sum(),
        (serde_json::Value::Array(real), serde_json::Value::Array(replaced)) => real
            .iter()
            .zip(replaced)
            .map(|(item, replaced)| replaced_leaves(item, replaced))
            .sum(),
        (real, replaced) => usize::from(real != replaced),
    }
}

/// The stand-in for `document` by `T`, when `document` parses into `T` and `T` encodes back to
/// it. Members that are null are the same as members that are absent.
fn exactly<T: Serialize + DeserializeOwned>(
    document: &serde_json::Value,
) -> Option<(&'static str, serde_json::Value)> {
    // Not `parse_value`: a type that does not fit is expected here, and is no error to report.
    let typed = serde_json::from_value::<T>(document.clone()).ok()?;
    let encoded = serde_json::to_value(&typed).ok()?;
    (without_nulls(&encoded) == without_nulls(document)).then_some(())?;
    let mut stand_in = document.clone();
    typed_into(&typed, &mut stand_in).then_some((std::any::type_name::<T>(), stand_in))
}

fn without_nulls(value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(members) => members
            .iter()
            .filter(|(_, member)| !member.is_null())
            .map(|(key, member)| (key.clone(), without_nulls(member)))
            .collect::<serde_json::Map<_, _>>()
            .into(),
        serde_json::Value::Array(items) => items.iter().map(without_nulls).collect(),
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::*;

    fn stand_in_of(document: serde_json::Value) -> serde_json::Value {
        let real = serde_json::to_vec(&document).unwrap();
        serde_json::from_slice(&stand_in(&real).unwrap()).unwrap()
    }

    fn type_names(document: &serde_json::Value) -> Vec<&'static str> {
        SECRET_JSON_TYPES
            .iter()
            .filter_map(|exactly| exactly(document))
            .map(|(name, _)| name)
            .collect()
    }

    #[test]
    fn connector_credentials_keep_their_tag() {
        let real = serde_json::json!({ "auth_type": "HeaderKey", "api_key": "sk_test_abc123" });
        assert_eq!(
            type_names(&real),
            [std::any::type_name::<crate::router_data::ConnectorAuthType>()]
        );
        let stand_in = stand_in_of(real);
        assert_eq!(stand_in["auth_type"], "HeaderKey");
        assert_ne!(stand_in["api_key"], "sk_test_abc123");
    }

    #[test]
    fn an_address_has_its_secret_fields_replaced_and_the_rest_kept() {
        let real = serde_json::json!({
            "address": {
                "city": "London", "country": "US", "line1": "221B Baker Street", "line2": null,
                "line3": null, "zip": "560001", "state": null, "first_name": "Jane",
                "last_name": "Carter", "origin_zip": null
            },
            "phone": { "number": "9876543210", "country_code": "+1" },
            "email": "jane.carter@example.com"
        });
        let stand_in = stand_in_of(real.clone());
        for secret in ["line1", "zip", "first_name", "last_name"] {
            assert_ne!(
                stand_in["address"][secret], real["address"][secret],
                "{secret}"
            );
        }
        assert_ne!(stand_in["email"], real["email"]);
        assert_ne!(stand_in["phone"]["number"], real["phone"]["number"]);
        // Not marked secret by the type, so kept, nulls and all.
        assert_eq!(stand_in["address"]["city"], "London");
        assert_eq!(stand_in["address"]["country"], "US");
        assert_eq!(stand_in["phone"]["country_code"], "+1");
        assert!(stand_in["address"]["line2"].is_null());
    }

    #[test]
    fn customer_data_and_card_details_are_each_exactly_one_type() {
        let customer = serde_json::json!({
            "name": "Jane Carter", "email": "jane.carter@example.com", "phone": null,
            "phone_country_code": null, "tax_registration_id": null,
            "customer_document_details": null, "date_of_birth": null
        });
        assert_eq!(
            type_names(&customer),
            [std::any::type_name::<
                crate::payments::payment_intent::CustomerData,
            >()]
        );
        let stand_in = stand_in_of(customer);
        assert_ne!(stand_in["name"], "Jane Carter");
        assert_ne!(stand_in["email"], "jane.carter@example.com");

        let card = serde_json::json!({ "Card": {
            "last4_digits": "4242", "expiry_month": "10", "expiry_year": "40",
            "card_holder_name": "Jane Carter", "card_isin": "424242", "card_network": "Visa",
            "saved_to_locker": true
        }});
        assert_eq!(
            type_names(&card),
            [std::any::type_name::<
                crate::payment_method_data::PaymentMethodsData,
            >()]
        );
        let stand_in = stand_in_of(card);
        assert_ne!(stand_in["Card"]["card_holder_name"], "Jane Carter");
        assert_eq!(stand_in["Card"]["card_network"], "Visa");
        assert_eq!(stand_in["Card"]["last4_digits"], "4242");
    }

    #[test]
    fn a_document_no_type_is_exactly_is_an_error() {
        // `Address` and `CustomerData` both parse this loosely; neither is exactly it.
        let unknown = serde_json::json!({ "email": "jane.carter@example.com", "ssn": "078051120" });
        assert!(type_names(&unknown).is_empty());
        assert!(stand_in(&serde_json::to_vec(&unknown).unwrap()).is_err());
        assert!(stand_in(b"not json").is_err());
    }

    #[test]
    fn of_the_types_that_share_a_document_the_one_marking_most_secret_is_taken() {
        // Every listed type with only optional fields is exactly an empty document.
        assert_eq!(stand_in_of(serde_json::json!({})), serde_json::json!({}));
        // An email alone is an address and customer data, where it is a secret, and a map of
        // strings, where it is not.
        let email = serde_json::json!({ "email": "jane.carter@example.com" });
        assert!(type_names(&email).len() > 1);
        assert_ne!(stand_in_of(email.clone())["email"], email["email"]);
    }

    #[test]
    fn storage_columns_typed_as_secret_json_keep_what_hyperswitch_reads() {
        let routing = serde_json::json!([
            { "connector": "stripe", "merchant_connector_id": "mca_AfVV0EoQPoON6sFcPnHm" }
        ]);
        assert_eq!(stand_in_of(routing.clone()), routing);

        let customers = serde_json::json!({ "mca_AfVV0EoQPoON6sFcPnHm": "cus_Vlom3dcc5w7xbE" });
        assert_eq!(stand_in_of(customers.clone()), customers);

        let acceptance = serde_json::json!({
            "acceptance_type": "online", "accepted_at": "2026-12-01T00:00:00.000Z",
            "online": { "ip_address": "203.0.113.7", "user_agent": "Mozilla/5.0" }
        });
        let stand_in = stand_in_of(acceptance.clone());
        assert_eq!(stand_in["acceptance_type"], "online");
        assert_eq!(stand_in["accepted_at"], acceptance["accepted_at"]);
        assert_ne!(stand_in["online"]["ip_address"], "203.0.113.7");
        assert_eq!(typed_value(&acceptance), Some(stand_in));
    }

    #[test]
    fn a_single_value_is_a_secret_of_its_own() {
        assert_ne!(stand_in_of(serde_json::json!("Jane")), "Jane");
        assert_eq!(
            stand_in_of(serde_json::json!(null)),
            serde_json::Value::Null
        );
    }
}
