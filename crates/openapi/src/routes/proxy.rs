#![cfg(feature = "v2")]

use api_models::proxy::{ProxyEncoding, ProxyMessagePart, ProxySignScheme};
use utoipa::openapi::{Ref, RefOr, Schema};

// Keep the scalar encoding on the original sign instruction. A oneOf on the
// encoding field makes oasdiff report that the API no longer accepts base64.
pub(crate) struct ProxyTransformInstruction;

impl<'s> utoipa::ToSchema<'s> for ProxyTransformInstruction {
    fn schema() -> (&'s str, RefOr<Schema>) {
        let (name, mut schema) = api_models::proxy::ProxyTransformInstruction::schema();
        if let RefOr::T(Schema::OneOf(steps)) = &mut schema {
            steps
                .items
                .push(Ref::from_schema_name(stringify!(ProxySignSequenceInstruction)).into());
        }
        (name, schema)
    }
}

/// Sign a message built from literals, request headers, the signing key, or the serialized body.
/// Write the encoded signature to a header.
#[derive(utoipa::ToSchema)]
pub(crate) struct ProxySignSequenceInstruction {
    /// Supply at least one part. The proxy concatenates the parts in order.
    /// Each literal must contain 1 to 256 bytes. Use `signing_key` at most once per message.
    message: Vec<ProxyMessagePart>,
    scheme: ProxySignScheme,
    /// The signing secret
    key: String,
    /// One or two encodings applied in order to the signature.
    #[schema(min_items = 1, max_items = 2)]
    encoding: Vec<ProxyEncoding>,
    /// The header the signature is written to; it must not already be in the request
    header: String,
    #[schema(inline)]
    operation: SignOperation,
}

#[derive(utoipa::ToSchema)]
#[schema(rename_all = "lowercase")]
enum SignOperation {
    Sign,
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
