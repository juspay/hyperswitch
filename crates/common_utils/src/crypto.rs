//! Utilities for cryptographic algorithms
use std::ops::Deref;

use base64::Engine;
use error_stack::ResultExt;
use hyperswitch_masking::{ExposeInterface, PeekInterface, Secret};
use ring::{
    aead::{self, BoundKey, OpeningKey, SealingKey, UnboundKey},
    hmac, rand as ring_rand,
    signature::{RsaKeyPair, RSA_PSS_SHA256},
};
#[cfg(feature = "logs")]
use router_env::logger;
use rsa::{
    pkcs1::DecodeRsaPrivateKey,
    pkcs8::{DecodePrivateKey, DecodePublicKey},
    signature::Verifier,
    traits::PublicKeyParts,
    Oaep,
};

use crate::{
    consts::{BASE64_ENGINE, BASE64_ENGINE_URL_SAFE_NO_PAD},
    errors::{self, CustomResult},
    pii::{self, EncryptionStrategy},
};

/// deja: the crypto primitives below are recorded boundaries. Their result depends on a key, and
/// replay has no production key, so replay is handed the recorded result instead of running them.
/// A recording holds the algorithm and the message, never the key. Bytes that are text are
/// recorded as text, other bytes as base64.
///
/// AES is recorded by type. A primitive sees bytes, so its typed caller says what the plaintext
/// is ([`deja_capture::plaintext`]), and the boundary records the stand-in for it; the ciphertext
/// is typed by the primitive itself and is recorded as its stand-in. Plaintext nobody named is
/// withheld, never recorded.
#[cfg(feature = "deja")]
pub mod deja_capture {
    use base64::Engine;
    use deja::codec::{ReplayCodec, ResultCodec};

    use crate::{
        consts::BASE64_ENGINE,
        errors::{CryptoError, CustomResult},
    };

    /// `bytes` as a recording holds them: `{"text": …}` when UTF-8, else `{"base64": …}`.
    pub fn bytes(bytes: &[u8]) -> serde_json::Value {
        match std::str::from_utf8(bytes) {
            Ok(text) => serde_json::json!({ "text": text }),
            Err(_) => serde_json::json!({ "base64": BASE64_ENGINE.encode(bytes) }),
        }
    }

    fn from_recorded(value: &serde_json::Value) -> Option<Vec<u8>> {
        match (value.get("text"), value.get("base64")) {
            (Some(serde_json::Value::String(text)), _) => Some(text.as_bytes().to_vec()),
            (_, Some(serde_json::Value::String(encoded))) => BASE64_ENGINE.decode(encoded).ok(),
            _ => None,
        }
    }

    pub use router_env::request_id::stand_in::plaintext::typed_into;
    use router_env::request_id::stand_in::{is_recording, plaintext as stand_in};

    use crate::errors::ParsingError;

    router_env::global_meter!(DEJA_METER, "COMMON_UTILS_DEJA");
    // AES plaintext a recording did not get, because no kind was named for it or its kind could
    // not stand in for it.
    router_env::counter_metric!(DEJA_PLAINTEXT_WITHHELD, DEJA_METER);

    /// How the typed caller of an AES primitive stands in for its plaintext: one of [`kinds`],
    /// or a function of its own. An error withholds the plaintext from the recording.
    pub type Plaintext = fn(&[u8]) -> CustomResult<Vec<u8>, ParsingError>;

    /// The kinds of plaintext a typed caller can name.
    pub mod kinds {
        use serde::{de::DeserializeOwned, Serialize};

        use super::stand_in;
        use crate::errors::{CustomResult, ParsingError};

        /// A secret that is text (`Secret<String, _>`).
        pub fn text(real: &[u8]) -> CustomResult<Vec<u8>, ParsingError> {
            Ok(stand_in::text(real))
        }

        /// A secret that is bytes (`Secret<Vec<u8>, _>`): key material.
        pub fn key(real: &[u8]) -> CustomResult<Vec<u8>, ParsingError> {
            Ok(stand_in::key(real))
        }

        /// A secret that is the JSON of `T` (`EncryptedJsonType<T>`).
        pub fn typed<T: Serialize + DeserializeOwned>(
            real: &[u8],
        ) -> CustomResult<Vec<u8>, ParsingError> {
            Ok(stand_in::typed::<T>(real))
        }
    }

    thread_local! {
        static PLAINTEXT: std::cell::Cell<Option<Plaintext>> =
            const { std::cell::Cell::new(None) };
    }

    /// Names the plaintext of the AES calls made while it lives; see [`plaintext`].
    #[must_use]
    #[derive(Debug)]
    pub struct Named(Option<Plaintext>);

    impl Drop for Named {
        fn drop(&mut self) {
            PLAINTEXT.with(|named| named.set(self.0));
        }
    }

    /// Says what the plaintext of the AES calls made on this thread is, until the returned value
    /// is dropped. A caller further out wins: `EncryptedJsonType<T>` names its JSON by `T` and
    /// then encrypts through the bytes implementation, which would name it bytes.
    ///
    /// The local AES path does not suspend between here and the primitive, which is what makes a
    /// thread-local the right scope; the key manager path does, and is typed at its own boundary.
    pub fn plaintext(kind: Plaintext) -> Named {
        PLAINTEXT.with(|named| {
            let outer = named.get();
            if outer.is_none() {
                named.set(Some(kind));
            }
            Named(outer)
        })
    }

    #[cfg(test)]
    pub(super) fn named() -> Option<Plaintext> {
        PLAINTEXT.with(std::cell::Cell::get)
    }

    /// AES plaintext as a recording holds it: its stand-in, by the kind its caller named.
    fn recorded_plaintext(real: &[u8]) -> serde_json::Value {
        if !is_recording() {
            return bytes(real);
        }
        let stand_in: CustomResult<Vec<u8>, ParsingError> =
            match PLAINTEXT.with(std::cell::Cell::get) {
                Some(kind) => kind(real),
                None => Err(error_stack::report!(ParsingError::UnknownError)
                    .attach_printable("no kind was named for this plaintext")),
            };
        match stand_in {
            Ok(stand_in) => bytes(&stand_in),
            Err(error) => {
                // The report names types and reasons, never the plaintext.
                router_env::logger::warn!(
                    ?error,
                    "deja: AES plaintext withheld from the recording"
                );
                DEJA_PLAINTEXT_WITHHELD.add(1, &[]);
                serde_json::json!({ "withheld": real.len() })
            }
        }
    }

    /// AES ciphertext as a recording holds it: its stand-in.
    fn recorded_ciphertext(real: &[u8]) -> serde_json::Value {
        if is_recording() {
            bytes(&router_env::stand_in_values::ciphertext(real))
        } else {
            bytes(real)
        }
    }

    /// The args of an AES encryption: its algorithm and its plaintext.
    pub fn plain_args(algorithm: &str, plaintext: &[u8]) -> serde_json::Value {
        serde_json::json!({ "algorithm": algorithm, "message": recorded_plaintext(plaintext) })
    }

    /// The args of an AES decryption: its algorithm and its ciphertext.
    pub fn sealed_args(algorithm: &str, ciphertext: &[u8]) -> serde_json::Value {
        serde_json::json!({ "algorithm": algorithm, "message": recorded_ciphertext(ciphertext) })
    }

    /// The args of a primitive: its algorithm and its message.
    pub fn args(algorithm: &str, message: &[u8]) -> serde_json::Value {
        serde_json::json!({ "algorithm": algorithm, "message": bytes(message) })
    }

    /// The args of a signature check: its algorithm, its message and the signature checked.
    pub fn verify_args(algorithm: &str, signature: &[u8], message: &[u8]) -> serde_json::Value {
        serde_json::json!({
            "algorithm": algorithm,
            "message": bytes(message),
            "signature": bytes(signature),
        })
    }

    /// What replay returns when the recording has no result for the call.
    pub fn missed<T>(error: CryptoError) -> CustomResult<T, CryptoError> {
        Err(error_stack::report!(error).attach_printable("deja: no recorded result for this call"))
    }

    type Envelope = ResultCodec<serde_json::Value, CryptoError>;

    /// The recorded result of a primitive that returns bytes.
    #[derive(Debug)]
    pub struct BytesCodec;

    impl ReplayCodec for BytesCodec {
        type Value = CustomResult<Vec<u8>, CryptoError>;

        fn capture(value: &Self::Value) -> (serde_json::Value, bool) {
            match value {
                Ok(output) => (Envelope::ok_envelope(&bytes(output)), false),
                Err(report) => (Envelope::err_envelope(report), true),
            }
        }

        fn reconstruct(recorded: serde_json::Value) -> Option<Self::Value> {
            reconstruct_bytes(recorded)
        }
    }

    fn reconstruct_bytes(
        recorded: serde_json::Value,
    ) -> Option<CustomResult<Vec<u8>, CryptoError>> {
        match Envelope::reconstruct(recorded)? {
            Ok(value) => from_recorded(&value).map(Ok),
            Err(report) => Some(Err(report)),
        }
    }

    /// The recorded result of an AES encryption: the ciphertext's stand-in.
    #[derive(Debug)]
    pub struct CiphertextCodec;

    impl ReplayCodec for CiphertextCodec {
        type Value = CustomResult<Vec<u8>, CryptoError>;

        fn capture(value: &Self::Value) -> (serde_json::Value, bool) {
            match value {
                Ok(output) => (Envelope::ok_envelope(&recorded_ciphertext(output)), false),
                Err(report) => (Envelope::err_envelope(report), true),
            }
        }

        fn reconstruct(recorded: serde_json::Value) -> Option<Self::Value> {
            reconstruct_bytes(recorded)
        }
    }

    /// The recorded result of an AES decryption: the plaintext's stand-in, by its named kind.
    #[derive(Debug)]
    pub struct PlaintextCodec;

    impl ReplayCodec for PlaintextCodec {
        type Value = CustomResult<Vec<u8>, CryptoError>;

        fn capture(value: &Self::Value) -> (serde_json::Value, bool) {
            match value {
                Ok(output) => (Envelope::ok_envelope(&recorded_plaintext(output)), false),
                Err(report) => (Envelope::err_envelope(report), true),
            }
        }

        fn reconstruct(recorded: serde_json::Value) -> Option<Self::Value> {
            reconstruct_bytes(recorded)
        }
    }
}

#[derive(Clone, Debug)]
struct NonceSequence(u128);

impl NonceSequence {
    /// Byte index at which sequence number starts in a 16-byte (128-bit) sequence.
    /// This byte index considers the big endian order used while encoding and decoding the nonce
    /// to/from a 128-bit unsigned integer.
    const SEQUENCE_NUMBER_START_INDEX: usize = 4;

    /// Generate a random nonce sequence.
    //
    // deja: not a seam of its own. `GcmAes256::encode_message` is a recorded boundary, so on
    // replay no nonce is drawn at all; a seam here would sit inside it and go missing.
    fn new() -> Result<Self, ring::error::Unspecified> {
        use ring::rand::{SecureRandom, SystemRandom};

        let rng = SystemRandom::new();

        // 96-bit sequence number, stored in a 128-bit unsigned integer in big-endian order
        let mut sequence_number = [0_u8; 128 / 8];
        rng.fill(&mut sequence_number[Self::SEQUENCE_NUMBER_START_INDEX..])?;
        let sequence_number = u128::from_be_bytes(sequence_number);

        Ok(Self(sequence_number))
    }

    /// Returns the current nonce value as bytes.
    fn current(&self) -> [u8; aead::NONCE_LEN] {
        let mut nonce = [0_u8; aead::NONCE_LEN];
        nonce.copy_from_slice(&self.0.to_be_bytes()[Self::SEQUENCE_NUMBER_START_INDEX..]);
        nonce
    }

    /// Constructs a nonce sequence from bytes
    fn from_bytes(bytes: [u8; aead::NONCE_LEN]) -> Self {
        let mut sequence_number = [0_u8; 128 / 8];
        sequence_number[Self::SEQUENCE_NUMBER_START_INDEX..].copy_from_slice(&bytes);
        let sequence_number = u128::from_be_bytes(sequence_number);
        Self(sequence_number)
    }
}

impl aead::NonceSequence for NonceSequence {
    fn advance(&mut self) -> Result<aead::Nonce, ring::error::Unspecified> {
        let mut nonce = [0_u8; aead::NONCE_LEN];
        nonce.copy_from_slice(&self.0.to_be_bytes()[Self::SEQUENCE_NUMBER_START_INDEX..]);

        // Increment sequence number
        self.0 = self.0.wrapping_add(1);

        // Return previous sequence number as bytes
        Ok(aead::Nonce::assume_unique_for_key(nonce))
    }
}

/// Trait for cryptographically signing messages
pub trait SignMessage {
    /// Takes in a secret and a message and returns the calculated signature as bytes
    fn sign_message(
        &self,
        _secret: &[u8],
        _msg: &[u8],
    ) -> CustomResult<Vec<u8>, errors::CryptoError>;
}

/// Trait for cryptographically verifying a message against a signature
pub trait VerifySignature {
    /// Takes in a secret, the signature and the message and verifies the message
    /// against the signature
    fn verify_signature(
        &self,
        _secret: &[u8],
        _signature: &[u8],
        _msg: &[u8],
    ) -> CustomResult<bool, errors::CryptoError>;
}

/// Trait for cryptographically encoding a message
pub trait EncodeMessage {
    /// Takes in a secret and the message and encodes it, returning bytes
    fn encode_message(
        &self,
        _secret: &[u8],
        _msg: &[u8],
    ) -> CustomResult<Vec<u8>, errors::CryptoError>;
}

/// Trait for cryptographically decoding a message
pub trait DecodeMessage {
    /// Whether decoding requires a configured secret.
    fn requires_secret(&self) -> bool {
        true
    }

    /// Takes in a secret, an encoded messages and attempts to decode it, returning bytes
    fn decode_message(
        &self,
        _secret: &[u8],
        _msg: Secret<Vec<u8>, EncryptionStrategy>,
    ) -> CustomResult<Vec<u8>, errors::CryptoError>;
}

/// Represents no cryptographic algorithm.
/// Passes messages through during encoding and decoding, but never verifies signatures.
#[derive(Debug)]
pub struct NoAlgorithm;

impl SignMessage for NoAlgorithm {
    fn sign_message(
        &self,
        _secret: &[u8],
        _msg: &[u8],
    ) -> CustomResult<Vec<u8>, errors::CryptoError> {
        Ok(Vec::new())
    }
}

impl VerifySignature for NoAlgorithm {
    fn verify_signature(
        &self,
        _secret: &[u8],
        _signature: &[u8],
        _msg: &[u8],
    ) -> CustomResult<bool, errors::CryptoError> {
        Ok(false)
    }
}

impl EncodeMessage for NoAlgorithm {
    fn encode_message(
        &self,
        _secret: &[u8],
        msg: &[u8],
    ) -> CustomResult<Vec<u8>, errors::CryptoError> {
        Ok(msg.to_vec())
    }
}

impl DecodeMessage for NoAlgorithm {
    fn requires_secret(&self) -> bool {
        false
    }

    fn decode_message(
        &self,
        _secret: &[u8],
        msg: Secret<Vec<u8>, EncryptionStrategy>,
    ) -> CustomResult<Vec<u8>, errors::CryptoError> {
        Ok(msg.expose())
    }
}

/// Represents the HMAC-SHA-1 algorithm
#[derive(Debug)]
pub struct HmacSha1;

impl SignMessage for HmacSha1 {
    #[cfg_attr(feature = "deja", track_caller)]
    #[cfg_attr(
        feature = "deja",
        deja::boundary(
            component = "common_utils::crypto",
            operation = "HmacSha1::sign_message",
            replay = Substitute,
            effect = Function,
            codec = deja_capture::BytesCodec,
            args = deja_capture::args("HmacSha1", msg),
            on_miss = deja_capture::missed(errors::CryptoError::MessageSigningFailed),
        )
    )]
    fn sign_message(
        &self,
        secret: &[u8],
        msg: &[u8],
    ) -> CustomResult<Vec<u8>, errors::CryptoError> {
        let key = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, secret);
        Ok(hmac::sign(&key, msg).as_ref().to_vec())
    }
}

impl VerifySignature for HmacSha1 {
    #[cfg_attr(feature = "deja", track_caller)]
    #[cfg_attr(
        feature = "deja",
        deja::boundary(
            component = "common_utils::crypto",
            operation = "HmacSha1::verify_signature",
            replay = Substitute,
            effect = Function,
            codec = deja::codec::ResultCodec::<bool, errors::CryptoError>,
            args = deja_capture::verify_args("HmacSha1", signature, msg),
            on_miss = deja_capture::missed(errors::CryptoError::SignatureVerificationFailed),
        )
    )]
    fn verify_signature(
        &self,
        secret: &[u8],
        signature: &[u8],
        msg: &[u8],
    ) -> CustomResult<bool, errors::CryptoError> {
        let key = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, secret);

        Ok(hmac::verify(&key, msg, signature).is_ok())
    }
}

/// Represents the HMAC-SHA-256 algorithm
#[derive(Debug)]
pub struct HmacSha256;

impl SignMessage for HmacSha256 {
    #[cfg_attr(feature = "deja", track_caller)]
    #[cfg_attr(
        feature = "deja",
        deja::boundary(
            component = "common_utils::crypto",
            operation = "HmacSha256::sign_message",
            replay = Substitute,
            effect = Function,
            codec = deja_capture::BytesCodec,
            args = deja_capture::args("HmacSha256", msg),
            on_miss = deja_capture::missed(errors::CryptoError::MessageSigningFailed),
        )
    )]
    fn sign_message(
        &self,
        secret: &[u8],
        msg: &[u8],
    ) -> CustomResult<Vec<u8>, errors::CryptoError> {
        let key = hmac::Key::new(hmac::HMAC_SHA256, secret);
        Ok(hmac::sign(&key, msg).as_ref().to_vec())
    }
}

impl VerifySignature for HmacSha256 {
    #[cfg_attr(feature = "deja", track_caller)]
    #[cfg_attr(
        feature = "deja",
        deja::boundary(
            component = "common_utils::crypto",
            operation = "HmacSha256::verify_signature",
            replay = Substitute,
            effect = Function,
            codec = deja::codec::ResultCodec::<bool, errors::CryptoError>,
            args = deja_capture::verify_args("HmacSha256", signature, msg),
            on_miss = deja_capture::missed(errors::CryptoError::SignatureVerificationFailed),
        )
    )]
    fn verify_signature(
        &self,
        secret: &[u8],
        signature: &[u8],
        msg: &[u8],
    ) -> CustomResult<bool, errors::CryptoError> {
        let key = hmac::Key::new(hmac::HMAC_SHA256, secret);

        Ok(hmac::verify(&key, msg, signature).is_ok())
    }
}

/// Represents the HMAC-SHA-512 algorithm
#[derive(Debug)]
pub struct HmacSha512;

impl SignMessage for HmacSha512 {
    #[cfg_attr(feature = "deja", track_caller)]
    #[cfg_attr(
        feature = "deja",
        deja::boundary(
            component = "common_utils::crypto",
            operation = "HmacSha512::sign_message",
            replay = Substitute,
            effect = Function,
            codec = deja_capture::BytesCodec,
            args = deja_capture::args("HmacSha512", msg),
            on_miss = deja_capture::missed(errors::CryptoError::MessageSigningFailed),
        )
    )]
    fn sign_message(
        &self,
        secret: &[u8],
        msg: &[u8],
    ) -> CustomResult<Vec<u8>, errors::CryptoError> {
        let key = hmac::Key::new(hmac::HMAC_SHA512, secret);
        Ok(hmac::sign(&key, msg).as_ref().to_vec())
    }
}

impl VerifySignature for HmacSha512 {
    #[cfg_attr(feature = "deja", track_caller)]
    #[cfg_attr(
        feature = "deja",
        deja::boundary(
            component = "common_utils::crypto",
            operation = "HmacSha512::verify_signature",
            replay = Substitute,
            effect = Function,
            codec = deja::codec::ResultCodec::<bool, errors::CryptoError>,
            args = deja_capture::verify_args("HmacSha512", signature, msg),
            on_miss = deja_capture::missed(errors::CryptoError::SignatureVerificationFailed),
        )
    )]
    fn verify_signature(
        &self,
        secret: &[u8],
        signature: &[u8],
        msg: &[u8],
    ) -> CustomResult<bool, errors::CryptoError> {
        let key = hmac::Key::new(hmac::HMAC_SHA512, secret);

        Ok(hmac::verify(&key, msg, signature).is_ok())
    }
}

/// Blake3
#[derive(Debug)]
pub struct Blake3(String);

impl Blake3 {
    /// Create a new instance of Blake3 with a key
    pub fn new(key: impl Into<String>) -> Self {
        Self(key.into())
    }
}

impl SignMessage for Blake3 {
    #[cfg_attr(feature = "deja", track_caller)]
    #[cfg_attr(
        feature = "deja",
        deja::boundary(
            component = "common_utils::crypto",
            operation = "Blake3::sign_message",
            replay = Substitute,
            effect = Function,
            codec = deja_capture::BytesCodec,
            args = deja_capture::args("Blake3", msg),
            on_miss = deja_capture::missed(errors::CryptoError::MessageSigningFailed),
        )
    )]
    fn sign_message(
        &self,
        secret: &[u8],
        msg: &[u8],
    ) -> CustomResult<Vec<u8>, errors::CryptoError> {
        let key = blake3::derive_key(&self.0, secret);
        let output = blake3::keyed_hash(&key, msg).as_bytes().to_vec();
        Ok(output)
    }
}

impl VerifySignature for Blake3 {
    #[cfg_attr(feature = "deja", track_caller)]
    #[cfg_attr(
        feature = "deja",
        deja::boundary(
            component = "common_utils::crypto",
            operation = "Blake3::verify_signature",
            replay = Substitute,
            effect = Function,
            codec = deja::codec::ResultCodec::<bool, errors::CryptoError>,
            args = deja_capture::verify_args("Blake3", signature, msg),
            on_miss = deja_capture::missed(errors::CryptoError::SignatureVerificationFailed),
        )
    )]
    fn verify_signature(
        &self,
        secret: &[u8],
        signature: &[u8],
        msg: &[u8],
    ) -> CustomResult<bool, errors::CryptoError> {
        let key = blake3::derive_key(&self.0, secret);
        let output = blake3::keyed_hash(&key, msg);
        Ok(output.as_bytes() == signature)
    }
}

/// Represents the GCM-AES-256 algorithm
#[derive(Debug)]
pub struct GcmAes256;

impl EncodeMessage for GcmAes256 {
    #[cfg_attr(feature = "deja", track_caller)]
    #[cfg_attr(
        feature = "deja",
        deja::boundary(
            component = "common_utils::crypto",
            operation = "GcmAes256::encode_message",
            replay = Substitute,
            effect = Function,
            codec = deja_capture::CiphertextCodec,
            args = deja_capture::plain_args("GcmAes256", msg),
            on_miss = deja_capture::missed(errors::CryptoError::EncodingFailed),
        )
    )]
    fn encode_message(
        &self,
        secret: &[u8],
        msg: &[u8],
    ) -> CustomResult<Vec<u8>, errors::CryptoError> {
        let nonce_sequence =
            NonceSequence::new().change_context(errors::CryptoError::EncodingFailed)?;
        let current_nonce = nonce_sequence.current();
        let key = UnboundKey::new(&aead::AES_256_GCM, secret)
            .change_context(errors::CryptoError::EncodingFailed)?;
        let mut key = SealingKey::new(key, nonce_sequence);
        let mut in_out = msg.to_vec();

        key.seal_in_place_append_tag(aead::Aad::empty(), &mut in_out)
            .change_context(errors::CryptoError::EncodingFailed)?;
        in_out.splice(0..0, current_nonce);

        Ok(in_out)
    }
}

impl DecodeMessage for GcmAes256 {
    #[cfg_attr(feature = "deja", track_caller)]
    #[cfg_attr(
        feature = "deja",
        deja::boundary(
            component = "common_utils::crypto",
            operation = "GcmAes256::decode_message",
            replay = Substitute,
            effect = Function,
            codec = deja_capture::PlaintextCodec,
            args = deja_capture::sealed_args("GcmAes256", msg.peek()),
            on_miss = deja_capture::missed(errors::CryptoError::DecodingFailed),
        )
    )]
    fn decode_message(
        &self,
        secret: &[u8],
        msg: Secret<Vec<u8>, EncryptionStrategy>,
    ) -> CustomResult<Vec<u8>, errors::CryptoError> {
        let msg = msg.expose();
        let key = UnboundKey::new(&aead::AES_256_GCM, secret)
            .change_context(errors::CryptoError::DecodingFailed)?;

        let nonce_sequence = NonceSequence::from_bytes(
            <[u8; aead::NONCE_LEN]>::try_from(
                msg.get(..aead::NONCE_LEN)
                    .ok_or(errors::CryptoError::DecodingFailed)
                    .attach_printable("Failed to read the nonce form the encrypted ciphertext")?,
            )
            .change_context(errors::CryptoError::DecodingFailed)?,
        );

        let mut key = OpeningKey::new(key, nonce_sequence);
        let mut binding = msg;
        let output = binding.as_mut_slice();

        let result = key
            .open_within(aead::Aad::empty(), output, aead::NONCE_LEN..)
            .change_context(errors::CryptoError::DecodingFailed)?;

        Ok(result.to_vec())
    }
}
/// Represents the ED25519 signature verification algorithm
#[derive(Debug)]
pub struct Ed25519;

impl Ed25519 {
    /// ED25519 algorithm constants
    const ED25519_PUBLIC_KEY_LEN: usize = 32;
    const ED25519_SIGNATURE_LEN: usize = 64;
    /// Validates ED25519 inputs (public key and signature lengths)
    fn validate_inputs(
        public_key: &[u8],
        signature: &[u8],
    ) -> CustomResult<(), errors::CryptoError> {
        // Validate public key length
        if public_key.len() != Self::ED25519_PUBLIC_KEY_LEN {
            return Err(errors::CryptoError::InvalidKeyLength).attach_printable(format!(
                "Invalid ED25519 public key length: expected {} bytes, got {}",
                Self::ED25519_PUBLIC_KEY_LEN,
                public_key.len()
            ));
        }

        // Validate signature length
        if signature.len() != Self::ED25519_SIGNATURE_LEN {
            return Err(errors::CryptoError::InvalidKeyLength).attach_printable(format!(
                "Invalid ED25519 signature length: expected {} bytes, got {}",
                Self::ED25519_SIGNATURE_LEN,
                signature.len()
            ));
        }

        Ok(())
    }
}

impl VerifySignature for Ed25519 {
    #[cfg_attr(feature = "deja", track_caller)]
    #[cfg_attr(
        feature = "deja",
        deja::boundary(
            component = "common_utils::crypto",
            operation = "Ed25519::verify_signature",
            replay = Substitute,
            effect = Function,
            codec = deja::codec::ResultCodec::<bool, errors::CryptoError>,
            args = deja_capture::verify_args("Ed25519", signature, msg),
            on_miss = deja_capture::missed(errors::CryptoError::SignatureVerificationFailed),
        )
    )]
    fn verify_signature(
        &self,
        public_key: &[u8],
        signature: &[u8], // ED25519 signature bytes (must be 64 bytes)
        msg: &[u8],       // Message that was signed
    ) -> CustomResult<bool, errors::CryptoError> {
        // Validate inputs first
        Self::validate_inputs(public_key, signature)?;

        // Create unparsed public key
        let ring_public_key =
            ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, public_key);

        // Perform verification
        match ring_public_key.verify(msg, signature) {
            Ok(()) => Ok(true),
            Err(_err) => {
                #[cfg(feature = "logs")]
                logger::error!("ED25519 signature verification failed: {:?}", _err);
                Err(errors::CryptoError::SignatureVerificationFailed)
                    .attach_printable("ED25519 signature verification failed")
            }
        }
    }
}

impl SignMessage for Ed25519 {
    #[cfg_attr(feature = "deja", track_caller)]
    #[cfg_attr(
        feature = "deja",
        deja::boundary(
            component = "common_utils::crypto",
            operation = "Ed25519::sign_message",
            replay = Substitute,
            effect = Function,
            codec = deja_capture::BytesCodec,
            args = deja_capture::args("Ed25519", msg),
            on_miss = deja_capture::missed(errors::CryptoError::MessageSigningFailed),
        )
    )]
    fn sign_message(
        &self,
        secret: &[u8],
        msg: &[u8],
    ) -> CustomResult<Vec<u8>, errors::CryptoError> {
        if secret.len() != 32 {
            return Err(errors::CryptoError::InvalidKeyLength).attach_printable(format!(
                "Invalid ED25519 private key length: expected 32 bytes, got {}",
                secret.len()
            ));
        }
        let key_pair = ring::signature::Ed25519KeyPair::from_seed_unchecked(secret)
            .change_context(errors::CryptoError::MessageSigningFailed)
            .attach_printable("Failed to create ED25519 key pair from seed")?;

        let signature = key_pair.sign(msg);
        Ok(signature.as_ref().to_vec())
    }
}
/// Secure Hash Algorithm 512
#[derive(Debug)]
pub struct Sha512;

/// Secure Hash Algorithm 256
#[derive(Debug)]
pub struct Sha256;

/// Trait for generating a digest for SHA
pub trait GenerateDigest {
    /// takes a message and creates a digest for it
    fn generate_digest(&self, message: &[u8]) -> CustomResult<Vec<u8>, errors::CryptoError>;
}

impl GenerateDigest for Sha512 {
    #[cfg_attr(feature = "deja", track_caller)]
    #[cfg_attr(
        feature = "deja",
        deja::boundary(
            component = "common_utils::crypto",
            operation = "Sha512::generate_digest",
            replay = Substitute,
            effect = Function,
            codec = deja_capture::BytesCodec,
            args = deja_capture::args("Sha512", message),
            on_miss = deja_capture::missed(errors::CryptoError::EncodingFailed),
        )
    )]
    fn generate_digest(&self, message: &[u8]) -> CustomResult<Vec<u8>, errors::CryptoError> {
        let digest = ring::digest::digest(&ring::digest::SHA512, message);
        Ok(digest.as_ref().to_vec())
    }
}
impl VerifySignature for Sha512 {
    #[cfg_attr(feature = "deja", track_caller)]
    #[cfg_attr(
        feature = "deja",
        deja::boundary(
            component = "common_utils::crypto",
            operation = "Sha512::verify_signature",
            replay = Substitute,
            effect = Function,
            codec = deja::codec::ResultCodec::<bool, errors::CryptoError>,
            args = deja_capture::verify_args("Sha512", signature, msg),
            on_miss = deja_capture::missed(errors::CryptoError::SignatureVerificationFailed),
        )
    )]
    fn verify_signature(
        &self,
        _secret: &[u8],
        signature: &[u8],
        msg: &[u8],
    ) -> CustomResult<bool, errors::CryptoError> {
        let msg_str = std::str::from_utf8(msg)
            .change_context(errors::CryptoError::EncodingFailed)?
            .to_owned();
        // The digest is taken directly: `generate_digest` is a recorded boundary of its own.
        let hashed_digest = hex::encode(ring::digest::digest(
            &ring::digest::SHA512,
            msg_str.as_bytes(),
        ));
        let hashed_digest_into_bytes = hashed_digest.into_bytes();
        Ok(hashed_digest_into_bytes == signature)
    }
}
/// MD5 hash function
#[derive(Debug)]
pub struct Md5;

impl GenerateDigest for Md5 {
    #[cfg_attr(feature = "deja", track_caller)]
    #[cfg_attr(
        feature = "deja",
        deja::boundary(
            component = "common_utils::crypto",
            operation = "Md5::generate_digest",
            replay = Substitute,
            effect = Function,
            codec = deja_capture::BytesCodec,
            args = deja_capture::args("Md5", message),
            on_miss = deja_capture::missed(errors::CryptoError::EncodingFailed),
        )
    )]
    fn generate_digest(&self, message: &[u8]) -> CustomResult<Vec<u8>, errors::CryptoError> {
        let digest = md5::compute(message);
        Ok(digest.as_ref().to_vec())
    }
}

impl VerifySignature for Md5 {
    #[cfg_attr(feature = "deja", track_caller)]
    #[cfg_attr(
        feature = "deja",
        deja::boundary(
            component = "common_utils::crypto",
            operation = "Md5::verify_signature",
            replay = Substitute,
            effect = Function,
            codec = deja::codec::ResultCodec::<bool, errors::CryptoError>,
            args = deja_capture::verify_args("Md5", signature, msg),
            on_miss = deja_capture::missed(errors::CryptoError::SignatureVerificationFailed),
        )
    )]
    fn verify_signature(
        &self,
        _secret: &[u8],
        signature: &[u8],
        msg: &[u8],
    ) -> CustomResult<bool, errors::CryptoError> {
        // The digest is taken directly: `generate_digest` is a recorded boundary of its own.
        let hashed_digest = md5::compute(msg);
        Ok(hashed_digest.as_ref() == signature)
    }
}

impl GenerateDigest for Sha256 {
    #[cfg_attr(feature = "deja", track_caller)]
    #[cfg_attr(
        feature = "deja",
        deja::boundary(
            component = "common_utils::crypto",
            operation = "Sha256::generate_digest",
            replay = Substitute,
            effect = Function,
            codec = deja_capture::BytesCodec,
            args = deja_capture::args("Sha256", message),
            on_miss = deja_capture::missed(errors::CryptoError::EncodingFailed),
        )
    )]
    fn generate_digest(&self, message: &[u8]) -> CustomResult<Vec<u8>, errors::CryptoError> {
        let digest = ring::digest::digest(&ring::digest::SHA256, message);
        Ok(digest.as_ref().to_vec())
    }
}

impl VerifySignature for Sha256 {
    #[cfg_attr(feature = "deja", track_caller)]
    #[cfg_attr(
        feature = "deja",
        deja::boundary(
            component = "common_utils::crypto",
            operation = "Sha256::verify_signature",
            replay = Substitute,
            effect = Function,
            codec = deja::codec::ResultCodec::<bool, errors::CryptoError>,
            args = deja_capture::verify_args("Sha256", signature, msg),
            on_miss = deja_capture::missed(errors::CryptoError::SignatureVerificationFailed),
        )
    )]
    fn verify_signature(
        &self,
        _secret: &[u8],
        signature: &[u8],
        msg: &[u8],
    ) -> CustomResult<bool, errors::CryptoError> {
        // The digest is taken directly: `generate_digest` is a recorded boundary of its own.
        let hashed_digest = ring::digest::digest(&ring::digest::SHA256, msg);
        Ok(hashed_digest.as_ref() == signature)
    }
}

/// Secure Hash Algorithm 256 with RSA public-key cryptosystem
#[derive(Debug)]
pub struct RsaSha256;

impl VerifySignature for RsaSha256 {
    #[cfg_attr(feature = "deja", track_caller)]
    #[cfg_attr(
        feature = "deja",
        deja::boundary(
            component = "common_utils::crypto",
            operation = "RsaSha256::verify_signature",
            replay = Substitute,
            effect = Function,
            codec = deja::codec::ResultCodec::<bool, errors::CryptoError>,
            args = deja_capture::verify_args("RsaSha256", signature, msg),
            on_miss = deja_capture::missed(errors::CryptoError::SignatureVerificationFailed),
        )
    )]
    fn verify_signature(
        &self,
        secret: &[u8],
        signature: &[u8],
        msg: &[u8],
    ) -> CustomResult<bool, errors::CryptoError> {
        // create verifying key
        let decoded_public_key = BASE64_ENGINE
            .decode(secret)
            .change_context(errors::CryptoError::SignatureVerificationFailed)
            .attach_printable("base64 decoding failed")?;

        let string_public_key = String::from_utf8(decoded_public_key)
            .change_context(errors::CryptoError::SignatureVerificationFailed)
            .attach_printable("utf8 to string parsing failed")?;

        let rsa_public_key = rsa::RsaPublicKey::from_public_key_pem(&string_public_key)
            .change_context(errors::CryptoError::SignatureVerificationFailed)
            .attach_printable("rsa public key transformation failed")?;

        let verifying_key = rsa::pkcs1v15::VerifyingKey::<rsa::sha2::Sha256>::new(rsa_public_key);

        // transform the signature
        let decoded_signature = BASE64_ENGINE
            .decode(signature)
            .change_context(errors::CryptoError::SignatureVerificationFailed)
            .attach_printable("base64 decoding failed")?;

        let rsa_signature = rsa::pkcs1v15::Signature::try_from(&decoded_signature[..])
            .change_context(errors::CryptoError::SignatureVerificationFailed)
            .attach_printable("rsa signature transformation failed")?;

        // signature verification
        verifying_key
            .verify(msg, &rsa_signature)
            .map(|_| true)
            .change_context(errors::CryptoError::SignatureVerificationFailed)
            .attach_printable("signature verification step failed")
    }
}

/// TripleDesEde3 hash function
#[derive(Debug)]
#[cfg(feature = "crypto_openssl")]
pub struct TripleDesEde3CBC {
    padding: common_enums::CryptoPadding,
    iv: Vec<u8>,
}

#[cfg(feature = "crypto_openssl")]
impl TripleDesEde3CBC {
    const TRIPLE_DES_KEY_LENGTH: usize = 24;
    /// Initialization Vector (IV) length for TripleDesEde3
    pub const TRIPLE_DES_IV_LENGTH: usize = 8;

    /// Constructor function to be used by the encryptor and decryptor to generate the data type
    pub fn new(
        padding: Option<common_enums::CryptoPadding>,
        iv: Vec<u8>,
    ) -> Result<Self, errors::CryptoError> {
        if iv.len() != Self::TRIPLE_DES_IV_LENGTH {
            Err(errors::CryptoError::InvalidIvLength)?
        };
        let padding = padding.unwrap_or(common_enums::CryptoPadding::PKCS7);
        Ok(Self { iv, padding })
    }
}

#[cfg(feature = "crypto_openssl")]
impl EncodeMessage for TripleDesEde3CBC {
    #[cfg_attr(feature = "deja", track_caller)]
    #[cfg_attr(
        feature = "deja",
        deja::boundary(
            component = "common_utils::crypto",
            operation = "TripleDesEde3CBC::encode_message",
            replay = Substitute,
            effect = Function,
            codec = deja_capture::BytesCodec,
            args = deja_capture::args("TripleDesEde3CBC", msg),
            on_miss = deja_capture::missed(errors::CryptoError::EncodingFailed),
        )
    )]
    fn encode_message(
        &self,
        secret: &[u8],
        msg: &[u8],
    ) -> CustomResult<Vec<u8>, errors::CryptoError> {
        if secret.len() != Self::TRIPLE_DES_KEY_LENGTH {
            Err(errors::CryptoError::InvalidKeyLength)?
        }
        let mut buffer = msg.to_vec();

        if let common_enums::CryptoPadding::ZeroPadding = self.padding {
            let pad_len = Self::TRIPLE_DES_IV_LENGTH - (buffer.len() % Self::TRIPLE_DES_IV_LENGTH);
            if pad_len != Self::TRIPLE_DES_IV_LENGTH {
                buffer.extend(vec![0u8; pad_len]);
            }
        };
        let cipher = openssl::symm::Cipher::des_ede3_cbc();
        openssl::symm::encrypt(cipher, secret, Some(&self.iv), &buffer)
            .change_context(errors::CryptoError::EncodingFailed)
    }
}

/// Generate a random string using a cryptographically secure pseudo-random number generator
/// (CSPRNG). Typically used for generating (readable) keys and passwords.
#[inline]
#[cfg_attr(
    feature = "deja",
    deja::id(
        component = "common_utils::crypto",
        operation = "generate_cryptographically_secure_random_string",
        // Same `[A-Za-z0-9]` alphabet as `rand::distributions::Alphanumeric`.
        on_miss = { use crate::synth_shape::Synthesize as _; __deja_miss.alphanumeric(length) },
        codec = SerdeCodec,
    )
)]
pub fn generate_cryptographically_secure_random_string(length: usize) -> String {
    use rand::distributions::DistString;

    rand::distributions::Alphanumeric.sample_string(&mut rand::rngs::OsRng, length)
}

/// Generate an array of random bytes using a cryptographically secure pseudo-random number
/// generator (CSPRNG). Typically used for generating keys.
#[inline]
pub fn generate_cryptographically_secure_random_bytes<const N: usize>() -> [u8; N] {
    use rand::RngCore;

    let mut bytes = [0; N];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    bytes
}

/// A wrapper type to store the encrypted data for sensitive pii domain data types
#[derive(Debug, Clone)]
pub struct Encryptable<T: Clone> {
    inner: T,
    encrypted: Secret<Vec<u8>, EncryptionStrategy>,
}

impl<T: Clone, S: hyperswitch_masking::Strategy<T>> Encryptable<Secret<T, S>> {
    /// constructor function to be used by the encryptor and decryptor to generate the data type
    pub fn new(
        masked_data: Secret<T, S>,
        encrypted_data: Secret<Vec<u8>, EncryptionStrategy>,
    ) -> Self {
        Self {
            inner: masked_data,
            encrypted: encrypted_data,
        }
    }
}

impl<T: Clone> Encryptable<T> {
    /// Get the inner data while consuming self
    #[inline]
    pub fn into_inner(self) -> T {
        self.inner
    }

    /// Get the reference to inner value
    #[inline]
    pub fn get_inner(&self) -> &T {
        &self.inner
    }

    /// Get the inner encrypted data while consuming self
    #[inline]
    pub fn into_encrypted(self) -> Secret<Vec<u8>, EncryptionStrategy> {
        self.encrypted
    }

    /// Deserialize inner value and return new Encryptable object
    pub fn deserialize_inner_value<U, F>(
        self,
        f: F,
    ) -> CustomResult<Encryptable<U>, errors::ParsingError>
    where
        F: FnOnce(T) -> CustomResult<U, errors::ParsingError>,
        U: Clone,
    {
        let inner = self.inner;
        let encrypted = self.encrypted;
        let inner = f(inner)?;
        Ok(Encryptable { inner, encrypted })
    }

    /// consume self and modify the inner value
    pub fn map<U: Clone>(self, f: impl FnOnce(T) -> U) -> Encryptable<U> {
        let encrypted_data = self.encrypted;
        let masked_data = f(self.inner);
        Encryptable {
            inner: masked_data,
            encrypted: encrypted_data,
        }
    }
}

impl<T: Clone> Deref for Encryptable<Secret<T>> {
    type Target = Secret<T>;
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl<T: Clone> hyperswitch_masking::Serialize for Encryptable<T>
where
    T: hyperswitch_masking::Serialize,
{
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        self.inner.serialize(serializer)
    }
}

impl<'de, T: Clone> serde::Deserialize<'de> for Encryptable<T>
where
    T: serde::Deserialize<'de>,
{
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let inner = T::deserialize(deserializer)?;
        Ok(Self {
            inner,
            encrypted: Secret::new(Vec::new()),
        })
    }
}

/// Lossless two-halves serde for [`Encryptable`], used by deja capture/replay.
/// The type's own impls intentionally drop the ciphertext (API responses must
/// never expose it); this module carries both halves so a substituted value
/// keeps its encrypted half. Applied per field with
/// `#[serde(with = "…encryptable_exact")]` (or `::optional` for an `Option`).
pub mod encryptable_exact {
    use hyperswitch_masking::PeekInterface;
    use serde::{Deserialize, Serialize};

    use super::{Encryptable, Secret};

    #[derive(Serialize, Deserialize)]
    struct Halves<T> {
        inner: T,
        encrypted: Vec<u8>,
    }

    impl<T: Clone> Halves<T> {
        fn of(value: &Encryptable<T>) -> Self {
            Self {
                inner: value.inner.clone(),
                encrypted: value.encrypted.peek().clone(),
            }
        }

        fn into_encryptable(self) -> Encryptable<T> {
            Encryptable {
                inner: self.inner,
                encrypted: Secret::new(self.encrypted),
            }
        }
    }

    /// Serialize both halves — the decrypted value AND the ciphertext.
    pub fn serialize<T, S>(value: &Encryptable<T>, serializer: S) -> Result<S::Ok, S::Error>
    where
        T: Clone + Serialize,
        S: serde::Serializer,
    {
        Halves::of(value).serialize(serializer)
    }

    /// Rebuild from both halves, so the ciphertext survives the round trip.
    pub fn deserialize<'de, T, D>(deserializer: D) -> Result<Encryptable<T>, D::Error>
    where
        T: Clone + serde::de::DeserializeOwned,
        D: serde::Deserializer<'de>,
    {
        Halves::<T>::deserialize(deserializer).map(Halves::into_encryptable)
    }

    /// The same exactness for an `Option<Encryptable<T>>` field.
    pub mod optional {
        use serde::{Deserialize, Serialize};

        use super::{Encryptable, Halves};

        /// Serialize both halves of an optional value.
        pub fn serialize<T, S>(
            value: &Option<Encryptable<T>>,
            serializer: S,
        ) -> Result<S::Ok, S::Error>
        where
            T: Clone + Serialize,
            S: serde::Serializer,
        {
            value.as_ref().map(Halves::of).serialize(serializer)
        }

        /// Rebuild an optional value from both halves.
        pub fn deserialize<'de, T, D>(deserializer: D) -> Result<Option<Encryptable<T>>, D::Error>
        where
            T: Clone + serde::de::DeserializeOwned,
            D: serde::Deserializer<'de>,
        {
            Ok(Option::<Halves<T>>::deserialize(deserializer)?.map(Halves::into_encryptable))
        }
    }
}

impl<T: Clone> PartialEq for Encryptable<T>
where
    T: PartialEq,
{
    fn eq(&self, other: &Self) -> bool {
        self.inner.eq(&other.inner)
    }
}

/// Type alias for `Option<Encryptable<Secret<String>>>`
pub type OptionalEncryptableSecretString = Option<Encryptable<Secret<String>>>;
/// Type alias for `Option<Encryptable<Secret<String>>>` used for `name` field
pub type OptionalEncryptableName = Option<Encryptable<Secret<String>>>;
/// Type alias for `Option<Encryptable<Secret<String>>>` used for `email` field
pub type OptionalEncryptableEmail = Option<Encryptable<Secret<String, pii::EmailStrategy>>>;
/// Type alias for `Option<Encryptable<Secret<String>>>` used for `phone` field
pub type OptionalEncryptablePhone = Option<Encryptable<Secret<String>>>;
/// Type alias for `Option<Encryptable<Secret<serde_json::Value>>>`
pub type OptionalEncryptableValue = Option<Encryptable<Secret<serde_json::Value>>>;
/// Type alias for `Option<Secret<serde_json::Value>>`
pub type OptionalSecretValue = Option<Secret<serde_json::Value>>;
/// Type alias for `Encryptable<Secret<String>>` used for `name` field
pub type EncryptableName = Encryptable<Secret<String>>;
/// Type alias for `Encryptable<Secret<String>>` used for `email` field
pub type EncryptableEmail = Encryptable<Secret<String, pii::EmailStrategy>>;

/// Extract RSA public key components (n, e) from a private key PEM for JWKS
/// Returns base64url-encoded modulus and exponent
pub fn extract_rsa_public_key_components(
    private_key_pem: &Secret<String>,
) -> CustomResult<(String, String), errors::CryptoError> {
    let pem_str = private_key_pem.peek();
    let parsed_pem = pem::parse(pem_str).change_context(errors::CryptoError::EncodingFailed)?;

    let private_key = match parsed_pem.tag() {
        "PRIVATE KEY" => rsa::RsaPrivateKey::from_pkcs8_der(parsed_pem.contents())
            .change_context(errors::CryptoError::InvalidKeyLength),
        "RSA PRIVATE KEY" => rsa::RsaPrivateKey::from_pkcs1_der(parsed_pem.contents())
            .change_context(errors::CryptoError::InvalidKeyLength),
        tag => Err(errors::CryptoError::InvalidKeyLength).attach_printable(format!(
            "Unexpected PEM tag: {tag}. Expected 'PRIVATE KEY' or 'RSA PRIVATE KEY'"
        )),
    }
    .attach_printable("Failed to extract RSA public key components from private key")?;

    let public_key = private_key.to_public_key();
    let n_bytes = public_key.n().to_bytes_be();
    let e_bytes = public_key.e().to_bytes_be();

    let n_b64 = BASE64_ENGINE_URL_SAFE_NO_PAD.encode(n_bytes);
    let e_b64 = BASE64_ENGINE_URL_SAFE_NO_PAD.encode(e_bytes);

    Ok((n_b64, e_b64))
}

/// Random bytes for a cryptographic operation whose output has to be reproducible
/// on replay.
///
/// deja: seams the entropy a crypto primitive consumes internally. Substituting the
/// input leaves the candidate running the real algorithm over its own plaintext, so
/// a changed algorithm or message still diverges. Same shape as `GcmAes256::nonce`.
#[cfg_attr(feature = "deja", track_caller)]
#[cfg_attr(
    feature = "deja",
    deja::id(
        component = "common_utils::crypto",
        operation = "secure_random_bytes",
        // Exactly `length` bytes: `SeamedOsRng` turns a short vector into zeros.
        on_miss = { use crate::synth_shape::Synthesize as _; __deja_miss.byte_vec(length) },
        codec = SerdeCodec,
    )
)]
fn secure_random_bytes(length: usize) -> Vec<u8> {
    use rand::RngCore;

    let mut bytes = vec![0_u8; length];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    bytes
}

/// An `OsRng` that draws through [`secure_random_bytes`].
///
/// `rand_core`'s traits are not sealed, so an RNG can be handed to the `rsa`
/// crate. (`ring`'s `SecureRandom` *is* sealed, which is why `RsaPssSha256`
/// below cannot get the same treatment.)
#[derive(Debug, Clone, Copy)]
struct SeamedOsRng;

impl rand::RngCore for SeamedOsRng {
    fn next_u32(&mut self) -> u32 {
        let bytes: [u8; 4] = secure_random_bytes(4).try_into().unwrap_or([0; 4]);
        u32::from_le_bytes(bytes)
    }

    fn next_u64(&mut self) -> u64 {
        let bytes: [u8; 8] = secure_random_bytes(8).try_into().unwrap_or([0; 8]);
        u64::from_le_bytes(bytes)
    }

    fn fill_bytes(&mut self, dest: &mut [u8]) {
        let bytes = secure_random_bytes(dest.len());
        if bytes.len() == dest.len() {
            dest.copy_from_slice(&bytes);
        }
    }

    fn try_fill_bytes(&mut self, dest: &mut [u8]) -> Result<(), rand::Error> {
        self.fill_bytes(dest);
        Ok(())
    }
}

// Safety: every byte comes from `OsRng`; the seam only changes when they are
// drawn, never how.
impl rand::CryptoRng for SeamedOsRng {}

/// Encrypt plaintext using RSA-OAEP with SHA-256.
/// `public_key_der` must be a DER-encoded SubjectPublicKeyInfo (PKCS#8) public key.
/// Returns the raw ciphertext bytes.
//
// deja: OAEP padding is randomised, so the ciphertext differs on every run and
// fiservcommercehub's outbound request (`connector_relay/fiservcommercehub.rs:343`)
// never matched its recording. The RNG is an argument here, so the fix is to
// substitute the padding bytes rather than the ciphertext -- no key material and
// no plaintext enters the tape, and a candidate that changed the encryption still
// diverges.
pub fn encrypt_rsa_oaep_sha256(
    public_key_der: &[u8],
    plaintext: &[u8],
) -> CustomResult<Vec<u8>, errors::CryptoError> {
    let public_key = rsa::RsaPublicKey::from_public_key_der(public_key_der)
        .change_context(errors::CryptoError::EncodingFailed)
        .attach_printable("Failed to parse DER public key for RSA-OAEP")?;

    let padding = Oaep::new::<rsa::sha2::Sha256>();
    let mut rng = SeamedOsRng;

    public_key
        .encrypt(&mut rng, padding, plaintext)
        .change_context(errors::CryptoError::EncodingFailed)
        .attach_printable("RSA OAEP encryption failed")
}

/// Represents the RSA-PSS-SHA256 signing algorithm
//
// deja: NOT seamed — the one nondeterminism source left open here. PSS randomises
// its salt, so amazonpay's signature (`connectors/amazonpay.rs:175`) differs every
// run. Seaming the salt RNG is impossible: `ring::rand::SecureRandom` is sealed
// (`rand.rs:31`, `pub(crate) sealed`, in both 0.16.20 and 0.17), so nothing can be
// injected into `RsaKeyPair::sign`. Seaming `sign_message` instead is refused — its
// first argument is the PEM private key and tapes are widely read. The fix is to
// move this impl onto `rsa`, whose `pss::SigningKey::sign_with_rng` takes the RNG;
// that replaces a live signing implementation, so it needs its own change.
#[derive(Debug)]
pub struct RsaPssSha256;

impl SignMessage for RsaPssSha256 {
    #[cfg_attr(feature = "deja", track_caller)]
    #[cfg_attr(
        feature = "deja",
        deja::boundary(
            component = "common_utils::crypto",
            operation = "RsaPssSha256::sign_message",
            replay = Substitute,
            effect = Function,
            codec = deja_capture::BytesCodec,
            args = deja_capture::args("RsaPssSha256", msg_to_sign),
            on_miss = deja_capture::missed(errors::CryptoError::MessageSigningFailed),
        )
    )]
    fn sign_message(
        &self,
        private_key_pem_bytes: &[u8],
        msg_to_sign: &[u8],
    ) -> CustomResult<Vec<u8>, errors::CryptoError> {
        let parsed_pem = pem::parse(private_key_pem_bytes)
            .change_context(errors::CryptoError::EncodingFailed)
            .attach_printable("Failed to parse PEM string")?;
        let key_pair = match parsed_pem.tag() {
            "PRIVATE KEY" => RsaKeyPair::from_pkcs8(parsed_pem.contents())
                .change_context(errors::CryptoError::InvalidKeyLength)
                .attach_printable("Failed to parse PKCS#8 DER with ring"),
            "RSA PRIVATE KEY" => RsaKeyPair::from_der(parsed_pem.contents())
                .change_context(errors::CryptoError::InvalidKeyLength)
                .attach_printable("Failed to parse PKCS#1 DER (using from_der) with ring"),
            tag => Err(errors::CryptoError::InvalidKeyLength).attach_printable(format!(
                "Unexpected PEM tag: {tag}. Expected 'PRIVATE KEY' or 'RSA PRIVATE KEY'",
            )),
        }?;
        let rng = ring_rand::SystemRandom::new();
        let signature_len = key_pair.public().modulus_len();
        let mut signature_bytes = vec![0; signature_len];
        key_pair
            .sign(&RSA_PSS_SHA256, &rng, msg_to_sign, &mut signature_bytes)
            .change_context(errors::CryptoError::EncodingFailed)
            .attach_printable("Failed to sign data with ring")?;

        Ok(signature_bytes)
    }
}

#[cfg(test)]
mod encryptable_exact_tests {
    use hyperswitch_masking::{PeekInterface, Secret};
    use serde::{Deserialize, Serialize};

    use super::Encryptable;

    #[derive(Serialize, Deserialize)]
    struct Holder {
        #[serde(with = "super::encryptable_exact")]
        required: Encryptable<Secret<String>>,
        #[serde(with = "super::encryptable_exact::optional")]
        optional: Option<Encryptable<Secret<String>>>,
    }

    fn holder(inner: &str, ciphertext: Vec<u8>) -> Holder {
        Holder {
            required: Encryptable::new(Secret::new(inner.to_owned()), Secret::new(ciphertext)),
            optional: None,
        }
    }

    /// The exactness that matters: the CIPHERTEXT survives the round trip.
    ///
    /// `Encryptable`'s own impls drop it on purpose — an API response must
    /// never expose it — so capturing a cached decrypted value through them
    /// yields something the source never held. `into_encrypted()` has callers
    /// on write-back paths (`common_utils::encryption`, the `type_encryption`
    /// conversions), which would persist the empty bytes and call it
    /// reproduction.
    #[test]
    fn both_halves_survive_the_round_trip() {
        let ciphertext = vec![7_u8, 8, 9, 250];
        let subject = Holder {
            required: Encryptable::new(
                Secret::new("plaintext".to_owned()),
                Secret::new(ciphertext.clone()),
            ),
            optional: Some(Encryptable::new(
                Secret::new("other".to_owned()),
                Secret::new(vec![1_u8, 2]),
            )),
        };

        let wire = serde_json::to_value(&subject).expect("serializes");
        let back: Holder = serde_json::from_value(wire).expect("deserializes");

        assert_eq!(back.required.get_inner().peek(), "plaintext");
        assert_eq!(
            back.required.clone().into_encrypted().peek(),
            &ciphertext,
            "the encrypted half must round-trip, not come back empty"
        );
        let optional = back.optional.expect("optional present");
        assert_eq!(optional.get_inner().peek(), "other");
        assert_eq!(optional.into_encrypted().peek(), &vec![1_u8, 2]);
    }

    /// A `None` optional stays `None` rather than becoming an empty value.
    #[test]
    fn an_absent_optional_stays_absent() {
        let subject = holder("x", vec![]);
        let wire = serde_json::to_value(&subject).expect("serializes");
        let back: Holder = serde_json::from_value(wire).expect("deserializes");
        assert!(back.optional.is_none());
    }

    /// The type's own impls stay lossy — this is the contract the helper
    /// exists to work around, and a change to it would silently re-break
    /// capture rather than failing anything.
    #[test]
    fn the_types_own_serde_still_drops_the_ciphertext() {
        let value: Encryptable<Secret<String>> =
            Encryptable::new(Secret::new("v".to_owned()), Secret::new(vec![1_u8, 2, 3]));
        let wire = serde_json::to_value(&value).expect("serializes");
        let back: Encryptable<Secret<String>> = serde_json::from_value(wire).expect("deserializes");
        assert!(
            back.into_encrypted().peek().is_empty(),
            "documented lossiness: the public impls carry only the value"
        );
    }

    /// An EMPTY ciphertext must round-trip as empty, distinguishably.
    ///
    /// Without this, a regression to the lossy path is only caught by cases
    /// that happen to carry bytes: `into_encrypted().peek().is_empty()` would
    /// hold for "the source was empty" and for "the helper dropped it", and
    /// the two are different facts. Pairing this with the non-empty case
    /// pins both directions.
    #[test]
    fn an_empty_ciphertext_round_trips_as_empty() {
        let subject = holder("v", Vec::new());
        let wire = serde_json::to_value(&subject).expect("serializes");
        let back: Holder = serde_json::from_value(wire).expect("deserializes");
        assert!(back.required.into_encrypted().peek().is_empty());
    }

    /// Ciphertext is arbitrary bytes, not text. A NUL, a 0xFF and a long run
    /// must survive unaltered — a transport that ever routed these through a
    /// string would mangle exactly these and nothing else.
    #[test]
    fn arbitrary_ciphertext_bytes_survive_unaltered() {
        let mut ciphertext = vec![0_u8, 255, 1, 254, 128, 127];
        ciphertext.extend(std::iter::repeat_n(0_u8, 64));
        ciphertext.extend([0xDE, 0xAD, 0xBE, 0xEF]);

        let subject = holder("v", ciphertext.clone());
        let wire = serde_json::to_value(&subject).expect("serializes");
        let back: Holder = serde_json::from_value(wire).expect("deserializes");
        assert_eq!(back.required.into_encrypted().peek(), &ciphertext);
    }

    /// The same through a STRING, not only a `Value`.
    ///
    /// `serde_json::Value` is a lenient intermediate; the tape is bytes. A
    /// round trip that only ever goes through `Value` can hide an escaping or
    /// numeric-representation problem that a real serializer would hit.
    #[test]
    fn the_round_trip_holds_through_a_string_too() {
        let ciphertext = vec![0_u8, 34, 92, 10, 255];
        let subject = holder("quote\" and \\ backslash", ciphertext.clone());
        let text = serde_json::to_string(&subject).expect("serializes");
        let back: Holder = serde_json::from_str(&text).expect("deserializes");
        assert_eq!(back.required.get_inner().peek(), "quote\" and \\ backslash");
        assert_eq!(back.required.into_encrypted().peek(), &ciphertext);
    }

    /// The wire shape is part of the contract: both halves, under names the
    /// tape already carries. Pinning it means a rename or a re-shaping is a
    /// failing test rather than a silently unreadable recording.
    #[test]
    fn the_wire_carries_both_halves_under_stable_names() {
        let subject = holder("v", vec![1_u8, 2]);
        let wire = serde_json::to_value(&subject).expect("serializes");
        let required = wire.get("required").expect("required field present");

        assert!(
            required.get("inner").is_some(),
            "the decrypted half must be present as `inner`, got {required}"
        );
        assert_eq!(
            required
                .get("encrypted")
                .and_then(|e| e.as_array())
                .map(Vec::len),
            Some(2),
            "the encrypted half must be present as `encrypted`, got {required}"
        );
    }
}

#[cfg(test)]
mod crypto_tests {
    use super::{DecodeMessage, EncodeMessage, SignMessage, VerifySignature};
    use crate::crypto::GenerateDigest;

    #[test]
    fn test_hmac_sha256_sign_message() {
        let message = r#"{"type":"payment_intent"}"#.as_bytes();
        let secret = "hmac_secret_1234".as_bytes();
        let right_signature =
            hex::decode("d5550730377011948f12cc28889bee590d2a5434d6f54b87562f2dbc2657823e")
                .expect("Right signature decoding");

        let signature = super::HmacSha256
            .sign_message(secret, message)
            .expect("Signature");

        assert_eq!(signature, right_signature);
    }

    #[test]
    fn test_hmac_sha256_verify_signature() {
        let right_signature =
            hex::decode("d5550730377011948f12cc28889bee590d2a5434d6f54b87562f2dbc2657823e")
                .expect("Right signature decoding");
        let wrong_signature =
            hex::decode("d5550730377011948f12cc28889bee590d2a5434d6f54b87562f2dbc2657823f")
                .expect("Wrong signature decoding");
        let secret = "hmac_secret_1234".as_bytes();
        let data = r#"{"type":"payment_intent"}"#.as_bytes();

        let right_verified = super::HmacSha256
            .verify_signature(secret, &right_signature, data)
            .expect("Right signature verification result");

        assert!(right_verified);

        let wrong_verified = super::HmacSha256
            .verify_signature(secret, &wrong_signature, data)
            .expect("Wrong signature verification result");

        assert!(!wrong_verified);
    }

    #[test]
    fn test_sha256_verify_signature() {
        let right_signature =
            hex::decode("123250a72f4e961f31661dbcee0fec0f4714715dc5ae1b573f908a0a5381ddba")
                .expect("Right signature decoding");
        let wrong_signature =
            hex::decode("123250a72f4e961f31661dbcee0fec0f4714715dc5ae1b573f908a0a5381ddbb")
                .expect("Wrong signature decoding");
        let secret = "".as_bytes();
        let data = r#"AJHFH9349JASFJHADJ9834115USD2020-11-13.13:22:34711000000021406655APPROVED12345product_id"#.as_bytes();

        let right_verified = super::Sha256
            .verify_signature(secret, &right_signature, data)
            .expect("Right signature verification result");

        assert!(right_verified);

        let wrong_verified = super::Sha256
            .verify_signature(secret, &wrong_signature, data)
            .expect("Wrong signature verification result");

        assert!(!wrong_verified);
    }

    #[test]
    fn test_hmac_sha512_sign_message() {
        let message = r#"{"type":"payment_intent"}"#.as_bytes();
        let secret = "hmac_secret_1234".as_bytes();
        let right_signature = hex::decode("38b0bc1ea66b14793e39cd58e93d37b799a507442d0dd8d37443fa95dec58e57da6db4742636fea31201c48e57a66e73a308a2e5a5c6bb831e4e39fe2227c00f")
            .expect("signature decoding");

        let signature = super::HmacSha512
            .sign_message(secret, message)
            .expect("Signature");

        assert_eq!(signature, right_signature);
    }

    #[test]
    fn test_hmac_sha512_verify_signature() {
        let right_signature = hex::decode("38b0bc1ea66b14793e39cd58e93d37b799a507442d0dd8d37443fa95dec58e57da6db4742636fea31201c48e57a66e73a308a2e5a5c6bb831e4e39fe2227c00f")
            .expect("signature decoding");
        let wrong_signature =
            hex::decode("d5550730377011948f12cc28889bee590d2a5434d6f54b87562f2dbc2657823f")
                .expect("Wrong signature decoding");
        let secret = "hmac_secret_1234".as_bytes();
        let data = r#"{"type":"payment_intent"}"#.as_bytes();

        let right_verified = super::HmacSha512
            .verify_signature(secret, &right_signature, data)
            .expect("Right signature verification result");

        assert!(right_verified);

        let wrong_verified = super::HmacSha256
            .verify_signature(secret, &wrong_signature, data)
            .expect("Wrong signature verification result");

        assert!(!wrong_verified);
    }

    #[test]
    fn test_gcm_aes_256_encode_message() {
        let message = r#"{"type":"PAYMENT"}"#.as_bytes();
        let secret =
            hex::decode("000102030405060708090a0b0c0d0e0f000102030405060708090a0b0c0d0e0f")
                .expect("Secret decoding");
        let algorithm = super::GcmAes256;

        let encoded_message = algorithm
            .encode_message(&secret, message)
            .expect("Encoded message and tag");

        assert_eq!(
            algorithm
                .decode_message(&secret, encoded_message.into())
                .expect("Decode Failed"),
            message
        );
    }

    #[test]
    fn test_gcm_aes_256_decode_message() {
        // Inputs taken from AES GCM test vectors provided by NIST
        // https://github.com/briansmith/ring/blob/95948b3977013aed16db92ae32e6b8384496a740/tests/aead_aes_256_gcm_tests.txt#L447-L452

        let right_secret =
            hex::decode("feffe9928665731c6d6a8f9467308308feffe9928665731c6d6a8f9467308308")
                .expect("Secret decoding");
        let wrong_secret =
            hex::decode("feffe9928665731c6d6a8f9467308308feffe9928665731c6d6a8f9467308309")
                .expect("Secret decoding");
        let message =
            // The three parts of the message are the nonce, ciphertext and tag from the test vector
            hex::decode(
                "cafebabefacedbaddecaf888\
                 522dc1f099567d07f47f37a32a84427d643a8cdcbfe5c0c97598a2bd2555d1aa8cb08e48590dbb3da7b08b1056828838c5f61e6393ba7a0abcc9f662898015ad\
                 b094dac5d93471bdec1a502270e3cc6c"
            ).expect("Message decoding");

        let algorithm = super::GcmAes256;

        let decoded = algorithm
            .decode_message(&right_secret, message.clone().into())
            .expect("Decoded message");

        assert_eq!(
            decoded,
            hex::decode("d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a721c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b391aafd255")
                .expect("Decoded plaintext message")
        );

        let err_decoded = algorithm.decode_message(&wrong_secret, message.into());

        assert!(err_decoded.is_err());
    }

    #[test]
    fn test_md5_digest() {
        let message = "abcdefghijklmnopqrstuvwxyz".as_bytes();
        assert_eq!(
            hex::encode(super::Md5.generate_digest(message).expect("Digest")),
            "c3fcd3d76192e4007dfb496cca67e13b"
        );
    }

    #[test]
    fn test_md5_verify_signature() {
        let right_signature =
            hex::decode("c3fcd3d76192e4007dfb496cca67e13b").expect("signature decoding");
        let wrong_signature =
            hex::decode("d5550730377011948f12cc28889bee590d2a5434d6f54b87562f2dbc2657823f")
                .expect("Wrong signature decoding");
        let secret = "".as_bytes();
        let data = "abcdefghijklmnopqrstuvwxyz".as_bytes();

        let right_verified = super::Md5
            .verify_signature(secret, &right_signature, data)
            .expect("Right signature verification result");

        assert!(right_verified);

        let wrong_verified = super::Md5
            .verify_signature(secret, &wrong_signature, data)
            .expect("Wrong signature verification result");

        assert!(!wrong_verified);
    }

    use ring::signature::{UnparsedPublicKey, RSA_PSS_2048_8192_SHA256};

    #[test]
    fn test_rsa_pss_sha256_verify_signature() {
        let signer = crate::crypto::RsaPssSha256;
        let message = b"abcdefghijklmnopqrstuvwxyz";

        let private_key_pem_bytes =
            std::fs::read("../../private_key.pem").expect("Failed to read private key");
        let parsed_pem = pem::parse(&private_key_pem_bytes).expect("Failed to parse PEM");
        let private_key_der = parsed_pem.contents();

        let signature = signer
            .sign_message(&private_key_pem_bytes, message)
            .expect("Signing failed");

        let key_pair = crate::crypto::RsaKeyPair::from_pkcs8(private_key_der)
            .expect("Failed to parse DER key");
        let public_key_der = key_pair.public().as_ref().to_vec();

        let public_key = UnparsedPublicKey::new(&RSA_PSS_2048_8192_SHA256, &public_key_der);
        assert!(
            public_key.verify(message, &signature).is_ok(),
            "Right signature should verify"
        );

        let mut wrong_signature = signature.clone();
        if let Some(byte) = wrong_signature.first_mut() {
            *byte ^= 0xFF;
        }

        assert!(
            public_key.verify(message, &wrong_signature).is_err(),
            "Wrong signature should not verify"
        );
    }

    #[test]
    fn test_rsasha256_verify_signature() {
        use base64::Engine;
        use rand::rngs::OsRng;
        use rsa::{
            pkcs8::EncodePublicKey,
            signature::{RandomizedSigner, SignatureEncoding},
        };

        use crate::consts::BASE64_ENGINE;

        let mut rng = OsRng;

        let bits = 2048;
        let private_key = rsa::RsaPrivateKey::new(&mut rng, bits).expect("keygen failed");
        let signing_key = rsa::pkcs1v15::SigningKey::<rsa::sha2::Sha256>::new(private_key.clone());

        let message = "{ This is a test message :) }".as_bytes();

        let signature = signing_key.sign_with_rng(&mut rng, message);
        let encoded_signature = BASE64_ENGINE.encode(signature.to_bytes());

        let rsa_public_key = private_key.to_public_key();
        let pem_format_public_key = rsa_public_key
            .to_public_key_pem(rsa::pkcs8::LineEnding::LF)
            .expect("transformation failed");
        let encoded_pub_key = BASE64_ENGINE.encode(&pem_format_public_key[..]);

        let right_verified = super::RsaSha256
            .verify_signature(
                encoded_pub_key.as_bytes(),
                encoded_signature.as_bytes(),
                message,
            )
            .expect("Right signature verification result");

        assert!(right_verified);
    }
}

#[cfg(all(test, feature = "deja"))]
mod deja_tests {
    use deja::codec::ReplayCodec;

    #[test]
    fn the_outer_caller_names_the_plaintext_and_the_name_ends_with_it() {
        use super::deja_capture::{kinds, named, plaintext};

        assert!(named().is_none());
        {
            let bytes = [1, 2, 3, 4];
            let _outer = plaintext(kinds::key);
            {
                // What `EncryptedJsonType<T>` does: it names the JSON, then the implementation
                // it encrypts through names its own kind. The outer name stays.
                let _inner = plaintext(kinds::text);
                let named = named().and_then(|kind| kind(&bytes).ok());
                assert_eq!(named, kinds::key(&bytes).ok());
                assert_ne!(kinds::key(&bytes).ok(), kinds::text(&bytes).ok());
            }
            assert!(named().is_some());
        }
        assert!(named().is_none());
    }

    use super::deja_capture::{self, BytesCodec};

    #[test]
    fn a_result_round_trips_as_text_or_base64() {
        for output in [b"Jane Carter".to_vec(), vec![0xff, 0x00, 0x10]] {
            let (recorded, is_error) = BytesCodec::capture(&Ok(output.clone()));
            assert!(!is_error);
            let rebuilt = BytesCodec::reconstruct(recorded).and_then(Result::ok);
            assert_eq!(rebuilt, Some(output));
        }
    }

    #[test]
    fn text_is_recorded_as_text() {
        assert_eq!(
            deja_capture::bytes(b"Jane"),
            serde_json::json!({ "text": "Jane" })
        );
        assert_eq!(
            deja_capture::bytes(&[0xff]),
            serde_json::json!({ "base64": "/w==" })
        );
    }

    /// Every primitive boundary records its algorithm and message, and none records its key.
    #[test]
    fn no_primitive_records_its_key() {
        let source = include_str!("crypto.rs");
        let args: Vec<&str> = source
            .lines()
            .filter(|line| line.trim_start().starts_with("args = deja_capture::"))
            .collect();
        assert_eq!(args.len(), 21, "one args line per primitive boundary");
        for line in args {
            assert!(
                !line.contains("secret") && !line.contains("key"),
                "a primitive's args must not hold its key: {line}"
            );
        }
    }
}
