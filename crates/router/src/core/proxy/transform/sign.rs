//! Sign steps: sign a message built from request headers and the body bytes, and write the
//! encoded signature to a header. The body bytes are not changed.

use std::collections::HashSet;

use api_models::proxy::{Headers, ProxyEncoding, ProxyMessagePart, ProxySignScheme};
use common_utils::{crypto, fp_utils::when};
use hyperswitch_masking::{Mask, PeekInterface, Secret};

use super::{Body, EncodedAlgorithm, Payload, Step, TransformError};
use crate::consts::proxy::{CONTENT_LENGTH, MIN_HMAC_KEY_BYTES, TRANSFER_ENCODING, VIA};

/// A signing algorithm with its key, checked when the algorithm is built.
pub trait Signing: std::fmt::Debug + Send + Sync {
    /// Sign the message, given as its parts in order.
    fn sign(&self, parts: &[&[u8]]) -> Result<Vec<u8>, TransformError>;
}

/// HMAC with SHA-256.
#[derive(Debug)]
struct HmacSha256 {
    key: Secret<Vec<u8>>,
}

impl HmacSha256 {
    /// The key must be at least [`MIN_HMAC_KEY_BYTES`] long.
    fn new(key: &Secret<String>) -> Result<Self, TransformError> {
        when(key.peek().len() < MIN_HMAC_KEY_BYTES, || {
            Err(TransformError::WeakKey)
        })?;
        Ok(Self {
            key: Secret::new(key.peek().as_bytes().to_vec()),
        })
    }
}

impl Signing for HmacSha256 {
    fn sign(&self, parts: &[&[u8]]) -> Result<Vec<u8>, TransformError> {
        Ok(crypto::HmacSha256.sign_parts(self.key.peek(), parts))
    }
}

/// The algorithm a scheme names, built with its key.
fn algorithm(
    scheme: ProxySignScheme,
    key: &Secret<String>,
) -> Result<Box<dyn Signing>, TransformError> {
    match scheme {
        ProxySignScheme::HmacSha256 => {
            HmacSha256::new(key).map(|hmac| -> Box<dyn Signing> { Box::new(hmac) })
        }
    }
}

impl EncodedAlgorithm<Box<dyn Signing>> {
    /// Sign the message and encode the signature.
    fn sign(&self, parts: &[&[u8]]) -> Result<String, TransformError> {
        self.algorithm
            .sign(parts)
            .map(|signature| self.encode(&signature))
    }
}

/// A part of the signed message. Header values are read before the vault is read, as they do
/// not change.
#[derive(Debug)]
enum Part {
    Text(Secret<String>),
    Body,
    /// The length of the body that is sent, as the decimal Content-Length value
    BodyLength,
}

/// Signs the concatenated message parts and writes the signature to `header`.
#[derive(Debug)]
pub struct SignStep {
    message: Vec<Part>,
    scheme: EncodedAlgorithm<Box<dyn Signing>>,
    header: String,
}

impl SignStep {
    /// The message must not be empty or repeat a part, every header in it except Content-Length
    /// must be in the request once and sent as it is, and the key must be valid for the scheme.
    /// One copy of each part keeps the signed bytes within the body and headers' size.
    pub fn new(
        message: &[ProxyMessagePart],
        scheme: ProxySignScheme,
        key: &Secret<String>,
        encoding: ProxyEncoding,
        header: &str,
        headers: &Headers,
    ) -> Result<Self, TransformError> {
        let distinct = message
            .iter()
            .map(|part| match part {
                ProxyMessagePart::Header(name) => Some(name.to_ascii_lowercase()),
                ProxyMessagePart::Body => None,
            })
            .collect::<HashSet<_>>();
        when(
            message.is_empty() || distinct.len() != message.len(),
            || Err(TransformError::InvalidMessage),
        )?;
        let scheme = EncodedAlgorithm {
            algorithm: algorithm(scheme, key)?,
            encoding,
        };
        message
            .iter()
            .map(|part| match part {
                ProxyMessagePart::Header(name) if name.eq_ignore_ascii_case(CONTENT_LENGTH) => {
                    Ok(Part::BodyLength)
                }
                ProxyMessagePart::Header(name) => {
                    when(
                        [TRANSFER_ENCODING, VIA]
                            .iter()
                            .any(|unsent| name.eq_ignore_ascii_case(unsent)),
                        || Err(TransformError::InvalidMessage),
                    )?;
                    // Names differing only in case are all sent, so the destination would see
                    // the header more than once while the signature covers it once.
                    let values: Vec<_> = headers
                        .as_map()
                        .iter()
                        .filter(|(key, _)| key.eq_ignore_ascii_case(name))
                        .map(|(_, value)| value)
                        .collect();
                    match *values {
                        [value] => Ok(Part::Text(value.clone())),
                        [] => Err(TransformError::MissingHeader),
                        _ => Err(TransformError::ConflictingHeader),
                    }
                }
                ProxyMessagePart::Body => Ok(Part::Body),
            })
            .collect::<Result<_, _>>()
            .map(|message| Self {
                message,
                scheme,
                header: header.to_owned(),
            })
    }
}

impl Step for SignStep {
    fn execute(&self, payload: Payload) -> Result<Payload, TransformError> {
        let bytes = match &payload.body {
            Body::Bytes(bytes) => Ok(bytes),
            Body::Json(_) => Err(TransformError::InvalidOrder),
        }?;
        let length = bytes.len().to_string();
        let parts: Vec<&[u8]> = self
            .message
            .iter()
            .map(|part| match part {
                Part::Text(text) => text.peek().as_bytes(),
                Part::Body => bytes.as_slice(),
                Part::BodyLength => length.as_bytes(),
            })
            .collect();
        let signature = self.scheme.sign(&parts)?;
        let headers = payload
            .headers
            .into_iter()
            .chain([(self.header.clone(), signature.into_masked())])
            .collect();
        Ok(Payload {
            body: payload.body,
            headers,
        })
    }
}
