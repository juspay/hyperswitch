//! Sign steps concatenate the message parts in order and write the encoded signature to a header.
//! They do not change the body bytes.

use api_models::proxy::{Headers, ProxyMessagePart, ProxySignEncoding, ProxySignScheme};
use common_utils::{
    crypto::{self, SignMessage},
    fp_utils::when,
    secret::PeekInterface,
};
use hyperswitch_masking::{Mask, Secret};

use super::{Body, EncodedAlgorithm, Payload, Step, TransformError};
use crate::consts::proxy::{CONTENT_LENGTH, TRANSFER_ENCODING};

const MAX_LITERAL_BYTES: usize = 256;

/// A signing algorithm with its key, checked when the algorithm is built.
pub trait Signing: std::fmt::Debug + Send + Sync {
    /// Sign the message.
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, TransformError>;
}

/// HMAC with SHA-256.
#[derive(Debug)]
struct HmacSha256 {
    key: Secret<Vec<u8>>,
}

impl HmacSha256 {
    /// The key must not be empty.
    fn new(key: &Secret<String>) -> Result<Self, TransformError> {
        when(key.peek().is_empty(), || Err(TransformError::InvalidKey))?;
        Ok(Self {
            key: Secret::new(key.peek().as_bytes().to_vec()),
        })
    }
}

impl Signing for HmacSha256 {
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, TransformError> {
        crypto::HmacSha256
            .sign_message(self.key.peek(), message)
            .map_err(|_| TransformError::Failed)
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
    fn sign(&self, message: &[u8]) -> Result<String, TransformError> {
        self.algorithm
            .sign(message)
            .and_then(|signature| self.encode(&signature))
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
    /// The message must contain at least one part and at most one `signing_key` reference.
    /// Each literal must contain 1 to 256 bytes. The key must be valid for the scheme.
    /// The proxy computes `Content-Length`. It must send all other referenced headers unchanged.
    pub fn new(
        message: &[ProxyMessagePart],
        scheme: ProxySignScheme,
        key: &Secret<String>,
        encoding: &ProxySignEncoding,
        header: &str,
        headers: &Headers,
    ) -> Result<Self, TransformError> {
        when(message.is_empty(), || Err(TransformError::InvalidMessage))?;
        let encodings = match encoding {
            ProxySignEncoding::Single(encoding) => vec![*encoding],
            ProxySignEncoding::Multiple(encodings) => {
                when(
                    !(1..=ProxySignEncoding::MAX_ENCODINGS).contains(&encodings.len()),
                    || Err(TransformError::InvalidSignatureEncoding),
                )?;
                encodings.clone()
            }
        };
        let scheme = EncodedAlgorithm {
            algorithm: algorithm(scheme, key)?,
            encodings,
        };
        message
            .iter()
            .enumerate()
            .map(|(index, part)| match part {
                ProxyMessagePart::Literal(text) => {
                    when(text.is_empty() || text.len() > MAX_LITERAL_BYTES, || {
                        Err(TransformError::InvalidLiteralLength)
                    })?;
                    Ok(Part::Text(Secret::new(text.clone())))
                }
                ProxyMessagePart::SigningKey => {
                    let repeated = message
                        .iter()
                        .take(index)
                        .any(|part| matches!(part, ProxyMessagePart::SigningKey));
                    when(repeated, || Err(TransformError::DuplicateSigningKey))?;
                    Ok(Part::Text(key.clone()))
                }
                ProxyMessagePart::Header(name) if name.eq_ignore_ascii_case(CONTENT_LENGTH) => {
                    Ok(Part::BodyLength)
                }
                ProxyMessagePart::Header(name) => {
                    when(name.eq_ignore_ascii_case(TRANSFER_ENCODING), || {
                        Err(TransformError::InvalidMessage)
                    })?;
                    headers
                        .get(name)
                        .map_err(|_| TransformError::ConflictingHeader)?
                        .map(|value| Part::Text(Secret::new(value.to_owned())))
                        .ok_or(TransformError::MissingHeader)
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
        let message: Vec<u8> = self
            .message
            .iter()
            .flat_map(|part| match part {
                Part::Text(text) => text.peek().as_bytes(),
                Part::Body => bytes.as_slice(),
                Part::BodyLength => length.as_bytes(),
            })
            .copied()
            .collect();
        let signature = self.scheme.sign(&message)?;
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
