//! Instructions the vault proxy runs on a JSON body after vault data is substituted and before
//! it is sent: encrypt fields, serialize once, then sign the bytes.
//!
//! Each step implements [`Step`] and runs one algorithm through its operation's trait
//! ([`encrypt::Encryption`], [`serialize::Serialization`], [`sign::Signing`]). Each algorithm is
//! a struct implementing that trait and checking its key when built. The request names it with
//! an enum variant, mapped to the struct in one match per operation, so a new algorithm is a new
//! variant, its struct and its match arm.

use std::str::FromStr;

use api_models::proxy::{
    Headers, ProxyEncoding, ProxySignEncoding, ProxyTransformInstruction, ProxyTransformation,
};
use base64::Engine;
use common_utils::{
    consts::{BASE64_ENGINE, BASE64_ENGINE_URL_SAFE},
    fp_utils::when,
};
use hyperswitch_masking::Maskable;
use reqwest::header::HeaderName;
use serde_json::Value;

use super::body::ProxyBody;
use crate::consts::proxy::BODY_HEADERS;

mod encrypt;
mod serialize;
mod sign;

/// Errors omit keys, field values and vault data.
#[derive(Debug, thiserror::Error)]
pub enum TransformError {
    /// Transformation applies to JSON bodies only.
    #[error("Transformation is supported for JSON bodies only")]
    UnsupportedBody,
    /// The steps are not encrypt steps, then one serialize step, then sign steps.
    #[error(
        "Transformation steps must be encrypt steps, then one serialize step, then sign steps"
    )]
    InvalidOrder,
    /// An encrypt step specifies an encoding other than `base64`.
    #[error("Encrypt steps only support base64 encoding")]
    InvalidEncoding,
    /// The list of signature encodings is empty or too long.
    #[error(
        "Sign steps require 1 to {} encodings",
        ProxySignEncoding::MAX_ENCODINGS
    )]
    InvalidSignatureEncoding,
    /// An encrypt field is missing or not a string.
    #[error("Encrypt field is missing or not a string")]
    InvalidField,
    /// A field is encrypted by more than one step.
    #[error("A field is encrypted more than once")]
    DuplicateField,
    /// A key cannot be decoded or parsed for its scheme.
    #[error("Invalid transformation key")]
    InvalidKey,
    /// A key is shorter than its scheme accepts.
    #[error("Transformation key is too short for its scheme")]
    WeakKey,
    /// A signed message references a header that is not in the request.
    #[error("Signed message references a header that is not in the request")]
    MissingHeader,
    /// A signed message is empty or references `Transfer-Encoding`.
    #[error("Invalid signed message")]
    InvalidMessage,
    /// A literal is empty or exceeds the byte limit.
    #[error("Signed message literals must contain 1 to 256 bytes")]
    InvalidLiteralLength,
    /// A signed message references the signing key more than once.
    #[error("A signed message cannot reference the signing key more than once")]
    DuplicateSigningKey,
    /// A signature header name is not a valid HTTP header name.
    #[error("Invalid signature header name")]
    InvalidHeader,
    /// A header is set more than once, or a signature header is already set.
    #[error("Conflicting transformation header")]
    ConflictingHeader,
    /// An algorithm failed.
    #[error("Transformation failed")]
    Failed,
}

/// The body as it moves through the steps: JSON until serialized, then bytes.
#[derive(Debug)]
enum Body {
    Json(Value),
    Bytes(Vec<u8>),
}

/// What each step receives and returns: the body and the headers added so far.
#[derive(Debug)]
struct Payload {
    body: Body,
    headers: Vec<(String, Maskable<String>)>,
}

/// An algorithm and the ordered encodings for its output.
#[derive(Debug)]
struct EncodedAlgorithm<A> {
    algorithm: A,
    encodings: Vec<ProxyEncoding>,
}

impl<A> EncodedAlgorithm<A> {
    /// Encode the algorithm's output as text.
    fn encode(&self, bytes: &[u8]) -> Result<String, TransformError> {
        let encode = |encoding, input: &[u8]| match encoding {
            ProxyEncoding::Base64 => BASE64_ENGINE.encode(input),
            ProxyEncoding::LowerHex => hex::encode(input),
            ProxyEncoding::Base64UrlPadded => BASE64_ENGINE_URL_SAFE.encode(input),
        };
        let (first, rest) = self.encodings.split_first().ok_or(TransformError::Failed)?;
        Ok(rest
            .iter()
            .fold(encode(*first, bytes), |output, &encoding| {
                encode(encoding, output.as_bytes())
            }))
    }
}

/// One executable transformation step.
trait Step: std::fmt::Debug + Send + Sync {
    /// Apply this step to the payload.
    fn execute(&self, payload: Payload) -> Result<Payload, TransformError>;
}

/// The transformed body bytes and the headers the steps added.
#[derive(Debug)]
pub struct TransformOutput {
    pub(super) body: Vec<u8>,
    pub(super) headers: Vec<(String, Maskable<String>)>,
}

/// Steps whose instructions passed every check that needs no vault data. It is only built by
/// [`ValidatedPlan::new`], so an unchecked plan never runs.
#[derive(Debug)]
pub struct ValidatedPlan(Vec<Box<dyn Step>>);

impl ValidatedPlan {
    /// Check the instructions against the body template and the request headers. Runs before
    /// the vault is read, as reading it consumes the single-use CVC.
    pub fn new(
        transformation: &ProxyTransformation,
        body: &ProxyBody,
        headers: &Headers,
    ) -> Result<Self, TransformError> {
        let template = match body {
            ProxyBody::Json(template) => Ok(template),
            ProxyBody::Xml(_) | ProxyBody::FormUrlEncoded(_) => {
                Err(TransformError::UnsupportedBody)
            }
        }?;
        validate_order(&transformation.steps)?;
        validate_encrypt_fields(&transformation.steps)?;
        validate_signature_headers(&transformation.steps, headers)?;
        transformation
            .steps
            .iter()
            .map(|instruction| step(instruction, template, headers))
            .collect::<Result<_, _>>()
            .map(Self)
    }

    /// Run the steps on the substituted JSON body.
    pub fn execute(&self, body: Value) -> Result<TransformOutput, TransformError> {
        let payload = Payload {
            body: Body::Json(body),
            headers: Vec::new(),
        };
        let payload = self
            .0
            .iter()
            .try_fold(payload, |payload, step| step.execute(payload))?;
        match payload.body {
            Body::Bytes(body) => Ok(TransformOutput {
                body,
                headers: payload.headers,
            }),
            Body::Json(_) => Err(TransformError::InvalidOrder),
        }
    }
}

/// The executable step for an instruction.
fn step(
    instruction: &ProxyTransformInstruction,
    template: &Value,
    headers: &Headers,
) -> Result<Box<dyn Step>, TransformError> {
    match instruction {
        ProxyTransformInstruction::Encrypt {
            field,
            scheme,
            key,
            encoding,
        } => encrypt::EncryptStep::new(field, *scheme, key, *encoding, template)
            .map(|step| -> Box<dyn Step> { Box::new(step) }),
        ProxyTransformInstruction::Serialize { format } => {
            Ok(Box::new(serialize::SerializeStep::new(*format)))
        }
        ProxyTransformInstruction::Sign {
            message,
            scheme,
            key,
            encoding,
            header,
        } => sign::SignStep::new(message, *scheme, key, encoding, header, headers)
            .map(|step| -> Box<dyn Step> { Box::new(step) }),
    }
}

/// Encrypt steps change the JSON body, so they come before the one serialize step, and nothing
/// may change the bytes once they can be signed.
fn validate_order(steps: &[ProxyTransformInstruction]) -> Result<(), TransformError> {
    let phase = |instruction: &ProxyTransformInstruction| match instruction {
        ProxyTransformInstruction::Encrypt { .. } => 0,
        ProxyTransformInstruction::Serialize { .. } => 1,
        ProxyTransformInstruction::Sign { .. } => 2,
    };
    let ordered = steps
        .iter()
        .zip(steps.iter().skip(1))
        .all(|(current, next)| phase(current) <= phase(next));
    let serializations = steps
        .iter()
        .filter(|step| matches!(step, ProxyTransformInstruction::Serialize { .. }))
        .count();
    when(!ordered || serializations != 1, || {
        Err(TransformError::InvalidOrder)
    })
}

/// Each field is encrypted at most once: a second step would encrypt the first one's ciphertext,
/// so the connector would receive a doubly encrypted value. With an asymmetric scheme such as
/// RSA, it would also fail after the vault read, as that ciphertext is too long for the key.
fn validate_encrypt_fields(steps: &[ProxyTransformInstruction]) -> Result<(), TransformError> {
    let fields: Vec<&str> = steps
        .iter()
        .filter_map(|step| match step {
            ProxyTransformInstruction::Encrypt {
                field, encoding, ..
            } => Some(match encoding {
                ProxyEncoding::Base64 => Ok(field.as_str()),
                ProxyEncoding::LowerHex | ProxyEncoding::Base64UrlPadded => {
                    Err(TransformError::InvalidEncoding)
                }
            }),
            ProxyTransformInstruction::Serialize { .. }
            | ProxyTransformInstruction::Sign { .. } => None,
        })
        .collect::<Result<_, _>>()?;
    let repeated = fields
        .iter()
        .enumerate()
        .any(|(index, field)| fields.iter().skip(index + 1).any(|other| other == field));
    when(repeated, || Err(TransformError::DuplicateField))
}

/// A signature header must be a valid name, must not already be in the request or be set by the
/// proxy itself, and must not be written by two steps.
fn validate_signature_headers(
    steps: &[ProxyTransformInstruction],
    headers: &Headers,
) -> Result<(), TransformError> {
    let targets: Vec<&str> = steps
        .iter()
        .filter_map(|step| match step {
            ProxyTransformInstruction::Sign { header, .. } => Some(header.as_str()),
            ProxyTransformInstruction::Encrypt { .. }
            | ProxyTransformInstruction::Serialize { .. } => None,
        })
        .collect();
    targets
        .iter()
        .try_for_each(|target| HeaderName::from_str(target).map(|_| ()))
        .map_err(|_| TransformError::InvalidHeader)?;
    let conflict = targets.iter().enumerate().any(|(index, target)| {
        headers
            .as_map()
            .keys()
            .map(String::as_str)
            .chain(BODY_HEADERS)
            .chain(targets.iter().skip(index + 1).copied())
            .any(|name| name.eq_ignore_ascii_case(target))
    });
    when(conflict, || Err(TransformError::ConflictingHeader))
}
