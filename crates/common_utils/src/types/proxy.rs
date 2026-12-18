//! Transformation instructions for the vault proxy, shared by the proxy API and the injector so
//! callers build them with the same types the proxy accepts.

use hyperswitch_masking::Secret;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Steps run in order: encrypt steps, then exactly one serialize step, then sign steps.
#[derive(Debug, ToSchema, Clone, Deserialize, Serialize)]
pub struct ProxyTransformation {
    /// The steps to run on the body
    pub steps: Vec<ProxyTransformInstruction>,
}

/// One transformation step
#[derive(Debug, ToSchema, Clone, Deserialize, Serialize)]
#[serde(tag = "operation", rename_all = "snake_case")]
pub enum ProxyTransformInstruction {
    /// Encrypt a string field of the JSON body and replace it with the encoded ciphertext
    Encrypt {
        /// JSON Pointer to the string field to encrypt, such as
        /// `/source/encryptionData/encryptionBlock`. Its value after vault substitution is the
        /// plaintext; it is replaced in place by the encoded ciphertext.
        field: String,
        /// The encryption algorithm
        scheme: ProxyEncryptScheme,
        /// The base64-encoded encryption key: the public key for an asymmetric scheme, or the secret
        /// key for a symmetric one. `rsa_oaep_sha256` takes a DER SubjectPublicKeyInfo (SPKI) RSA
        /// public key of at least 2048 bits.
        #[schema(value_type = String)]
        key: Secret<String>,
        /// The encoding of the ciphertext. Only `base64` is valid for encryption.
        #[schema(schema_with = encrypt_encoding_schema)]
        encoding: ProxyEncoding,
    },
    /// Serialize the JSON body to the bytes that are signed and sent
    Serialize {
        /// The serialization format
        format: ProxySerializeFormat,
    },
    /// Sign a message built from literals, request headers, the signing key, or the serialized body.
    /// Write the encoded signature to a header.
    Sign {
        /// Supply at least one part. The proxy concatenates the parts in order.
        /// Each literal must contain 1 to 256 bytes. Use `signing_key` at most once per message.
        message: Vec<ProxyMessagePart>,
        /// The signing algorithm
        scheme: ProxySignScheme,
        /// The signing secret
        #[schema(value_type = String)]
        key: Secret<String>,
        /// One encoding or a nonempty list of encodings applied in order.
        #[schema(schema_with = sign_encoding_schema)]
        encoding: ProxySignEncoding,
        /// The header the signature is written to; it must not already be in the request
        header: String,
    },
}

/// Encryption algorithms
#[derive(Debug, ToSchema, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxyEncryptScheme {
    /// RSA-OAEP with SHA-256
    RsaOaepSha256,
}

/// Signing algorithms
#[derive(Debug, ToSchema, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxySignScheme {
    /// HMAC with SHA-256
    HmacSha256,
}

/// Serialization formats
#[derive(Debug, ToSchema, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxySerializeFormat {
    /// JSON
    Json,
}

/// Encodings for ciphertexts and signatures
#[derive(Debug, ToSchema, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxyEncoding {
    /// Standard base64 with padding
    Base64,
    /// Lowercase hexadecimal
    LowerHex,
    /// URL-safe base64 with padding
    Base64UrlPadded,
}

/// A scalar preserves the original wire format for a single encoding.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(untagged)]
pub enum ProxySignEncoding {
    /// Apply one encoding specified as a scalar.
    Single(ProxyEncoding),
    /// Apply the encodings in the order listed.
    Multiple(Vec<ProxyEncoding>),
}

impl ProxySignEncoding {
    /// Limit signature growth. Each hexadecimal encoding doubles the input size.
    pub const MAX_ENCODINGS: usize = 5;
}

fn sign_encoding_schema() -> utoipa::openapi::RefOr<utoipa::openapi::Schema> {
    use utoipa::openapi::{ArrayBuilder, OneOfBuilder, Ref};

    let encoding = Ref::from_schema_name(stringify!(ProxyEncoding));
    OneOfBuilder::new()
        .item(encoding.clone())
        .item(
            ArrayBuilder::new()
                .items(encoding)
                .min_items(Some(1))
                .max_items(Some(ProxySignEncoding::MAX_ENCODINGS)),
        )
        .description(Some(
            "One encoding or a list of encodings applied in order.",
        ))
        .into()
}

// Keep the shared injector type, but exclude signature-only encodings from encryption requests.
fn encrypt_encoding_schema() -> utoipa::openapi::RefOr<utoipa::openapi::Schema> {
    use utoipa::openapi::{RefOr, Schema};

    let mut schema = ProxyEncoding::schema().1;
    if let RefOr::T(Schema::Object(object)) = &mut schema {
        object.enum_values = Some(vec![serde_json::json!(ProxyEncoding::Base64)]);
    }
    schema
}

/// A part of a signed message.
#[derive(Debug, ToSchema, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxyMessagePart {
    /// Non-secret text of 1 to 256 bytes, such as an HTTP method and path.
    Literal(String),
    /// Include the signing key in the message once, without a separate header.
    SigningKey,
    /// Name of a request header whose value is signed. `Content-Length` signs the length of the
    /// body that is sent, which the proxy computes, as the caller's value no longer matches the
    /// changed body. `Transfer-Encoding` cannot be signed, as the body is not sent chunked.
    Header(String),
    /// The serialized body bytes
    Body,
}
