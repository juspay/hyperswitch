#![cfg(feature = "v2")]

use api_models::proxy::{ProxySignEncoding, ProxyTransformInstruction as Instruction};
use utoipa::openapi::{ArrayBuilder, Ref, RefOr, Schema};

// Keep the scalar encoding on the original sign instruction. A oneOf on the
// encoding field makes oasdiff report that the API no longer accepts base64.
pub(crate) struct ProxyTransformInstruction;

impl<'s> utoipa::ToSchema<'s> for ProxyTransformInstruction {
    fn schema() -> (&'s str, RefOr<Schema>) {
        let (name, mut schema) = Instruction::schema();
        if let RefOr::T(Schema::OneOf(steps)) = &mut schema {
            steps
                .items
                .push(Ref::from_schema_name(stringify!(ProxySignSequenceInstruction)).into());
        }
        (name, schema)
    }
}

pub(crate) struct ProxySignSequenceInstruction;

impl<'s> utoipa::ToSchema<'s> for ProxySignSequenceInstruction {
    fn schema() -> (&'s str, RefOr<Schema>) {
        let (_, schema) = Instruction::schema();
        // Stop generation rather than publish a spec that omits a supported signing format.
        #[allow(clippy::expect_used)]
        let sequence = sign_sequence(schema).expect("Expected a sign instruction with an encoding");
        (stringify!(ProxySignSequenceInstruction), sequence)
    }
}

// Reuse every field of the derived sign variant. Only the encoding changes.
fn sign_sequence(schema: RefOr<Schema>) -> Option<RefOr<Schema>> {
    let RefOr::T(Schema::OneOf(steps)) = schema else {
        return None;
    };
    steps.items.into_iter().find_map(|step| {
        let RefOr::T(Schema::Object(mut sign)) = step else {
            return None;
        };
        let RefOr::T(Schema::Object(operation)) = sign.properties.get("operation")? else {
            return None;
        };
        if operation.enum_values.as_deref()? != ["sign"] {
            return None;
        }
        let encoding = sign.properties.get_mut("encoding")?;
        *encoding = ArrayBuilder::new()
            .items(encoding.clone())
            .min_items(Some(1))
            .max_items(Some(ProxySignEncoding::MAX_ENCODINGS))
            .description(Some("Encodings applied in order to the signature."))
            .into();
        Some(sign.into())
    })
}

///Proxy
///
/// Create a proxy request
#[utoipa::path(
    post,
    path = "/v2/proxy",
    request_body(
        content = ProxyRequest,
        examples((
            "Create a proxy request" = (
                value = json!({
                    "request_body": {
                        "source": {
                            "type": "card",
                            "number": "{{$card_number}}",
                            "expiry_month": "{{$card_exp_month}}",
                            "expiry_year": "{{$card_exp_year}}",
                            "billing_address": {
                                "address_line1": "123 High St.",
                                "city": "London",
                                "country": "GB"
                            }
                        },
                        "amount": 6540,
                        "currency": "USD",
                        "reference": "ORD-5023-4E89",
                        "capture": true
                    },
                    "destination_url": "https://api.example.com/payments",
                    "headers": {
                        "Content-Type": "application/json",
                        "Authorization": "Bearer sk_test_example"
                    },
                    "token": "pm_0196ea5a42a67583863d5b1253d62931",
                    "token_type": "PaymentMethodId",
                    "method": "POST"
                })
            )
        ), (
            "Create a proxy request that encrypts and signs" = (
                value = json!({
                    "request_body": {
                        "amount": { "total": 12.04, "currency": "USD" },
                        "source": {
                            "sourceType": "PaymentCard",
                            "encryptionData": {
                                "encryptionType": "RSA",
                                "encryptionTarget": "MANUAL",
                                "encryptionBlock": "{{$card_number}}{{$card_holder_name}}{{$card_exp_month}}{{$card_exp_year | exp_year_4}}{{$card_cvc}}",
                                "encryptionBlockFields": "card.cardData:{{$card_number | byte_length}},card.nameOnCard:{{$card_holder_name | byte_length}},card.expirationMonth:{{$card_exp_month | byte_length}},card.expirationYear:4,card.securityCode:{{$card_cvc | byte_length}}",
                                "keyId": "88000000022"
                            }
                        }
                    },
                    "destination_url": "https://api.example.com/payments",
                    "headers": {
                        "Content-Type": "application/json",
                        "Api-Key": "api_key_example",
                        "Client-Request-Id": "client_request_id_example",
                        "Timestamp": "1763900000000",
                        "Auth-Token-Type": "HMAC"
                    },
                    "token": "pm_example_payment_method_id",
                    "token_type": "payment_method_id",
                    "method": "POST",
                    "transformation": {
                        "steps": [
                            {
                                "operation": "encrypt",
                                "field": "/source/encryptionData/encryptionBlock",
                                "scheme": "rsa_oaep_sha256",
                                "key": "<base64 DER SubjectPublicKeyInfo public key>",
                                "encoding": "base64"
                            },
                            { "operation": "serialize", "format": "json" },
                            {
                                "operation": "sign",
                                "message": [
                                    { "header": "Api-Key" },
                                    { "header": "Client-Request-Id" },
                                    { "header": "Timestamp" },
                                    "body"
                                ],
                                "scheme": "hmac_sha256",
                                "key": "<signing secret>",
                                "encoding": "base64",
                                "header": "Authorization"
                            }
                        ]
                    }
                })
            )
        ))
    ),
    responses(
        (status = 200, description = "Proxy request", body = ProxyResponse),
        (status = 400, description = "Invalid data")
    ),
    params(
        ("X-Profile-Id" = String, Header, description = "Profile ID for authentication"),
    ),
    tag = "Proxy",
    operation_id = "Proxy Request",
    security(("api_key" = []))
)]

pub async fn proxy_core() {}

/// Forward a PSP request with stored payment details
///
/// Create a proxy request
#[utoipa::path(
    post,
    path = "/v1/proxy",
    request_body(
        content = ProxyRequest,
        examples((
            "Create a proxy request" = (
                value = json!({
                    "request_body": {
                        "source": {
                            "type": "card",
                            "number": "{{$card_number}}",
                            "expiry_month": "{{$card_exp_month}}",
                            "expiry_year": "{{$card_exp_year}}",
                            "billing_address": {
                                "address_line1": "123 High St.",
                                "city": "London",
                                "country": "GB"
                            }
                        },
                        "amount": 6540,
                        "currency": "USD",
                        "reference": "ORD-5023-4E89",
                        "capture": true
                    },
                    "destination_url": "https://api.example.com/payments",
                    "headers": {
                        "Content-Type": "application/json",
                        "Authorization": "Bearer sk_test_example"
                    },
                    "token": "pm_0196ea5a42a67583863d5b1253d62931",
                    "token_type": "PaymentMethodId",
                    "method": "POST"
                })
            )
        ))
    ),
    responses(
        (status = 200, description = "Proxy request", body = ProxyResponse),
        (status = 400, description = "Invalid data")
    ),
    params(
        ("X-Profile-Id" = String, Header, description = "Profile ID for authentication"),
    ),
    tag = "Proxy",
    operation_id = "Proxy Request",
    security(("api_key" = []))
)]

pub async fn proxy_core_v1() {}
