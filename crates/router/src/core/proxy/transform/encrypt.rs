//! Encrypt steps: encrypt a string field of the JSON body in place.

use api_models::proxy::{ProxyEncoding, ProxyEncryptScheme};
use base64::Engine;
use common_utils::{consts::BASE64_ENGINE, crypto, fp_utils::when};
use hyperswitch_masking::{ExposeInterface, PeekInterface, Secret};
use serde_json::Value;

use super::{Body, EncodedAlgorithm, Payload, Step, TransformError};
use crate::{consts::proxy::MIN_RSA_KEY_BITS, core::proxy::body::placeholder::literal_len};

/// An encryption algorithm with its key, checked when the algorithm is built.
pub trait Encryption: std::fmt::Debug + Send + Sync {
    /// Encrypt the plaintext.
    fn encrypt(&self, plaintext: &[u8]) -> Result<Vec<u8>, TransformError>;

    /// The longest plaintext the algorithm can encrypt with its key, in bytes.
    fn max_plaintext_len(&self) -> usize;
}

/// RSA-OAEP with SHA-256 for the hash and MGF1, and no label.
#[derive(Debug)]
struct RsaOaepSha256 {
    /// The parsed public key, checked once and reused for every encryption
    public_key: crypto::RsaOaepSha256PublicKey,
}

impl RsaOaepSha256 {
    /// The key must be a DER SubjectPublicKeyInfo RSA public key of at least 2048 bits.
    fn new(public_key: Vec<u8>) -> Result<Self, TransformError> {
        let public_key = crypto::RsaOaepSha256PublicKey::from_der(&public_key)
            .map_err(|_| TransformError::InvalidKey)?;
        when(public_key.bits() < MIN_RSA_KEY_BITS, || {
            Err(TransformError::WeakKey)
        })?;
        Ok(Self { public_key })
    }
}

impl Encryption for RsaOaepSha256 {
    fn encrypt(&self, plaintext: &[u8]) -> Result<Vec<u8>, TransformError> {
        self.public_key
            .encrypt(plaintext)
            .map_err(|_| TransformError::Failed)
    }

    fn max_plaintext_len(&self) -> usize {
        self.public_key.max_plaintext_len()
    }
}

/// The algorithm a scheme names, built with its key.
fn algorithm(
    scheme: ProxyEncryptScheme,
    key: Secret<Vec<u8>>,
) -> Result<Box<dyn Encryption>, TransformError> {
    match scheme {
        // An RSA public key is not secret.
        ProxyEncryptScheme::RsaOaepSha256 => {
            RsaOaepSha256::new(key.expose()).map(|rsa| -> Box<dyn Encryption> { Box::new(rsa) })
        }
    }
}

impl EncodedAlgorithm<Box<dyn Encryption>> {
    /// A plaintext of `length` bytes must not be longer than the algorithm can encrypt.
    fn check_length(&self, length: usize) -> Result<(), TransformError> {
        when(length > self.algorithm.max_plaintext_len(), || {
            Err(TransformError::PlaintextTooLong)
        })
    }

    /// Encrypt the plaintext and encode the ciphertext.
    fn encrypt(&self, plaintext: &[u8]) -> Result<String, TransformError> {
        self.check_length(plaintext.len())?;
        self.algorithm
            .encrypt(plaintext)
            .map(|ciphertext| self.encode(&ciphertext))
    }
}

/// Replaces the string at `field` with its encoded ciphertext.
#[derive(Debug)]
pub struct EncryptStep {
    field: String,
    scheme: EncodedAlgorithm<Box<dyn Encryption>>,
}

impl EncryptStep {
    /// The field must be a string in the body template, and the key is base64-encoded and valid
    /// for the scheme. A field whose text without placeholders is already too long for the key
    /// is rejected here, before the vault is read; vault values can still make it too long.
    pub fn new(
        field: &str,
        scheme: ProxyEncryptScheme,
        key: &Secret<String>,
        encoding: ProxyEncoding,
        template: &Value,
    ) -> Result<Self, TransformError> {
        let text = template
            .pointer(field)
            .and_then(Value::as_str)
            .ok_or(TransformError::InvalidField)?;
        let key = BASE64_ENGINE
            .decode(key.peek())
            .map(Secret::new)
            .map_err(|_| TransformError::InvalidKey)?;
        let scheme = EncodedAlgorithm {
            algorithm: algorithm(scheme, key)?,
            encoding,
        };
        let literal = literal_len(text).map_err(|_| TransformError::InvalidField)?;
        scheme.check_length(literal)?;
        Ok(Self {
            field: field.to_owned(),
            scheme,
        })
    }
}

impl Step for EncryptStep {
    fn execute(&self, payload: Payload) -> Result<Payload, TransformError> {
        let mut json = match payload.body {
            Body::Json(json) => Ok(json),
            Body::Bytes(_) => Err(TransformError::InvalidOrder),
        }?;
        let field = json
            .pointer_mut(&self.field)
            .ok_or(TransformError::InvalidField)?;
        let plaintext = field.as_str().ok_or(TransformError::InvalidField)?;
        let ciphertext = self.scheme.encrypt(plaintext.as_bytes())?;
        *field = Value::String(ciphertext);
        Ok(Payload {
            body: Body::Json(json),
            headers: payload.headers,
        })
    }
}
