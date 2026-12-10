//! deja: what a recording holds in place of a secret.
//!
//! A secret is found by type, with no list of fields: a value is serialized as it is and again
//! with `hyperswitch_masking::masked_serialize`, and wherever the two differ is a secret. The
//! comparison is only sound when `masked_serialize` is called on the concrete type. Through a
//! type-erased or wrapping serializer a secret is written as it is and nothing would be found,
//! so [`stand_in_place`] is generic and is never handed a `dyn` value.
//!
//! The stand-in is FF1 (NIST SP 800-38G, AES-256) under a key that exists only for the request
//! being recorded and is dropped when the request ends, so nobody can turn a stand-in back
//! afterwards. It is one-to-one within the request and keeps the value's shape: a digit stays a
//! digit, a letter a letter, case and punctuation stay. FF1 is not defined below a million
//! values; a value shorter than that gets a random stand-in, remembered for the request.
//!
//! Stand-ins are made only while recording. Replay carries recorded values and makes none.

use std::{
    collections::{HashMap, HashSet},
    marker::PhantomData,
    sync::{Arc, LazyLock, Mutex, RwLock},
};

use aes::Aes256;
use fpe::ff1::{BinaryNumeralString, FlexibleNumeralString, FF1};
use rand::{Rng, RngCore};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::Value;

/// The most digits or letters replaced in one FF1 call. FF1 over them takes time that grows
/// with the square of their count, so longer runs go block by block.
const BLOCK_LEN: usize = 256;

/// The fewest values FF1 is defined for.
const FF1_MIN_VALUES: u64 = 1_000_000;

/// Written in place of a value that could not be given stand-ins. Never the value itself.
pub const CAPTURE_FAILED: &str = "deja_capture_failed";

/// Why a value could not be given stand-ins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureError {
    /// No request is being recorded here, or its key has already been dropped.
    NoRequestKey,
    /// The value did not serialize in its masked form.
    Masked,
    /// A statement's bound values did not line up with its debug form.
    Binds,
}

/// What one recorded request replaces its secrets with.
pub struct RequestKey {
    digits: FF1<Aes256>,
    letters: FF1<Aes256>,
    bits: FF1<Aes256>,
    short: Mutex<Short>,
}

/// Random stand-ins given to values too short for FF1: each value's stand-in, and the stand-ins
/// already given, by radix.
#[derive(Default)]
struct Short {
    given: HashMap<(u32, Vec<u32>), Vec<u32>>,
    taken: HashSet<(u32, Vec<u32>)>,
}

impl std::fmt::Debug for RequestKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RequestKey(..)")
    }
}

impl RequestKey {
    /// A key drawn from the system's random source.
    pub fn random() -> Option<Self> {
        let mut key = [0_u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut key);
        let made = Self::from_key(&key);
        key.fill(0);
        made
    }

    fn from_key(key: &[u8; 32]) -> Option<Self> {
        Some(Self {
            digits: FF1::new(key, 10).ok()?,
            letters: FF1::new(key, 26).ok()?,
            bits: FF1::new(key, 2).ok()?,
            short: Mutex::new(Short::default()),
        })
    }

    /// A one-to-one replacement of `numerals` in base `radix` (10, 26 or 256), keeping their
    /// count.
    fn permute(&self, numerals: &[u32], radix: u32) -> Vec<u32> {
        if numerals.is_empty() {
            Vec::new()
        } else if numerals.len() < min_len(radix) {
            self.short(numerals, radix)
        } else if radix == 256 || numerals.len() <= BLOCK_LEN {
            self.ff1(numerals, radix, 0)
        } else {
            blocks(numerals, min_len(radix))
                .into_iter()
                .zip(1_u64..)
                .flat_map(|(block, index)| self.ff1(block, radix, index))
                .collect()
        }
    }

    /// FF1 over `numerals`; `block` goes in the tweak. FF1 refuses only a count or a numeral
    /// out of range, which [`Self::permute`] never passes; if it did, the result is zeros,
    /// never the real value.
    fn ff1(&self, numerals: &[u32], radix: u32, block: u64) -> Vec<u32> {
        let tweak = block.to_be_bytes();
        let encrypted = if radix == 256 {
            let bytes: Vec<u8> = numerals
                .iter()
                .filter_map(|&numeral| u8::try_from(numeral).ok())
                .collect();
            self.bits
                .encrypt(&tweak, &BinaryNumeralString::from_bytes_le(&bytes))
                .ok()
                .map(|out| out.to_bytes_le().into_iter().map(u32::from).collect())
        } else {
            let narrow: Vec<u16> = numerals
                .iter()
                .filter_map(|&numeral| u16::try_from(numeral).ok())
                .collect();
            let ff1 = if radix == 10 {
                &self.digits
            } else {
                &self.letters
            };
            ff1.encrypt(&tweak, &FlexibleNumeralString::from(narrow))
                .ok()
                .map(|out| Vec::<u16>::from(out).into_iter().map(u32::from).collect())
        };
        encrypted
            .filter(|out: &Vec<u32>| out.len() == numerals.len())
            .unwrap_or_else(|| vec![0; numerals.len()])
    }

    /// A random stand-in for a value too short for FF1, the same each time the value is seen
    /// in this request, and never shared by two values.
    fn short(&self, numerals: &[u32], radix: u32) -> Vec<u32> {
        let Ok(mut short) = self.short.lock() else {
            return vec![0; numerals.len()];
        };
        let key = (radix, numerals.to_vec());
        if let Some(given) = short.given.get(&key) {
            return given.clone();
        }
        let values = u32::try_from(numerals.len())
            .ok()
            .and_then(|len| u64::from(radix).checked_pow(len))
            .unwrap_or(u64::MAX);
        let used = short
            .taken
            .iter()
            .filter(|(r, taken)| *r == radix && taken.len() == numerals.len())
            .count();
        let mut rng = rand::rngs::OsRng;
        let mut draw =
            || -> Vec<u32> { numerals.iter().map(|_| rng.gen_range(0..radix)).collect() };
        let mut stand_in = draw();
        // Every value of this length is taken only if the request held all of them.
        while u64::try_from(used).unwrap_or(u64::MAX) < values
            && short.taken.contains(&(radix, stand_in.clone()))
        {
            stand_in = draw();
        }
        short.taken.insert((radix, stand_in.clone()));
        short.given.insert(key, stand_in.clone());
        stand_in
    }

    /// The stand-in for text, word by word. A word is a run of ASCII letters and digits;
    /// everything between words is kept. In each word the digits are replaced among the digits
    /// and the letters among the letters, and each letter keeps its case.
    pub fn text(&self, value: &str) -> String {
        if let Some(card) = self.card_number(value) {
            return card;
        }
        if (12..=19).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_digit()) {
            // Digits the length of a card number that fail the Luhn check, such as a card
            // stand-in met again. Their stand-in must fail it too, so it is replaced again
            // until it does: still one-to-one among the values that fail.
            let mut stand_in: String = self
                .word(&value.chars().collect::<Vec<_>>())
                .into_iter()
                .collect();
            while passes_luhn(&stand_in) {
                stand_in = self
                    .word(&stand_in.chars().collect::<Vec<_>>())
                    .into_iter()
                    .collect();
            }
            return stand_in;
        }
        if let Some(json) = self.json_text(value) {
            return json;
        }
        if let Some(encoded) = self.base64_text(value) {
            return encoded;
        }
        let mut out = String::with_capacity(value.len());
        let mut word = Vec::new();
        for ch in value.chars() {
            if ch.is_ascii_alphanumeric() {
                word.push(ch);
            } else {
                out.extend(self.word(&word));
                word.clear();
                out.push(ch);
            }
        }
        out.extend(self.word(&word));
        out
    }

    fn word(&self, real: &[char]) -> Vec<char> {
        let mut chars: Vec<char> = real.iter().map(char::to_ascii_lowercase).collect();
        for (radix, first) in [(10_u32, '0'), (26, 'a')] {
            let in_class = |ch: &char| {
                if radix == 10 {
                    ch.is_ascii_digit()
                } else {
                    ch.is_ascii_lowercase()
                }
            };
            let numerals: Vec<u32> = chars
                .iter()
                .filter(|ch| in_class(ch))
                .map(|&ch| u32::from(ch) - u32::from(first))
                .collect();
            let mut replaced = self.permute(&numerals, radix).into_iter();
            for slot in chars.iter_mut().filter(|ch| in_class(ch)) {
                if let Some(ch) = replaced
                    .next()
                    .and_then(|numeral| char::from_u32(u32::from(first) + numeral))
                {
                    *slot = ch;
                }
            }
        }
        chars
            .into_iter()
            .zip(real)
            .map(|(ch, real)| {
                if real.is_ascii_uppercase() {
                    ch.to_ascii_uppercase()
                } else {
                    ch
                }
            })
            .collect()
    }

    /// The stand-in for a card number: 12 to 19 digits that pass the Luhn check. All but the
    /// last digit are replaced, and the last is set so the stand-in fails the check. Every
    /// card hyperswitch accepts passes it, so a stand-in can never be a live card. Replay
    /// accepts it because the check is itself recorded.
    fn card_number(&self, value: &str) -> Option<String> {
        let is_card = (12..=19).contains(&value.len())
            && value.bytes().all(|b| b.is_ascii_digit())
            && passes_luhn(value);
        let body = value
            .get(..value.len().checked_sub(1)?)
            .filter(|_| is_card)?;
        let numerals: Vec<u32> = body.bytes().map(|b| u32::from(b - b'0')).collect();
        let mut stand_in: String = self
            .permute(&numerals, 10)
            .into_iter()
            .filter_map(|numeral| char::from_digit(numeral, 10))
            .collect();
        let right = luhn_check_digit(&stand_in).to_digit(10).unwrap_or_default();
        stand_in.push(char::from_digit((right + 1) % 10, 10).unwrap_or('1'));
        Some(stand_in)
    }

    /// The stand-in for text that is a JSON object or array: the same document with its values
    /// replaced and its keys kept, so whatever parses the real text parses the stand-in.
    fn json_text(&self, value: &str) -> Option<String> {
        let trimmed = value.trim_start();
        if !(trimmed.starts_with('{') || trimmed.starts_with('[')) {
            return None;
        }
        let mut document: Value = serde_json::from_str(value).ok()?;
        self.secret(&mut document);
        serde_json::to_string(&document).ok()
    }

    /// The stand-in for text that is the base64 of readable text: the base64 of that text's
    /// stand-in. Decrypted values travel this way.
    fn base64_text(&self, value: &str) -> Option<String> {
        use base64::Engine;
        let engine = base64::engine::general_purpose::STANDARD;
        if value.len() < 8 || value.len() % 4 != 0 {
            return None;
        }
        let decoded = String::from_utf8(engine.decode(value).ok()?).ok()?;
        let readable = decoded.len() >= 3
            && decoded
                .chars()
                .all(|ch| !ch.is_control() || matches!(ch, '\n' | '\r' | '\t'));
        readable.then(|| engine.encode(self.text(&decoded)))
    }

    /// The stand-in for bytes: the same length, with no structure kept. Bytes that are
    /// readable text are replaced as text, so they stay readable.
    pub fn bytes(&self, value: &[u8]) -> Vec<u8> {
        if let Some(text) = std::str::from_utf8(value).ok().filter(|text| {
            text.len() >= 3
                && text
                    .chars()
                    .all(|ch| !ch.is_control() || matches!(ch, '\n' | '\r' | '\t'))
        }) {
            return self.text(text).into_bytes();
        }
        let numerals: Vec<u32> = value.iter().map(|&byte| u32::from(byte)).collect();
        self.permute(&numerals, 256)
            .into_iter()
            .filter_map(|numeral| u8::try_from(numeral).ok())
            .collect()
    }

    /// The stand-in for a whole number: its digits replaced. A sign is kept. A number that is
    /// not whole is recorded as zero.
    fn number(&self, value: &serde_json::Number) -> serde_json::Number {
        let text = self.text(&value.to_string());
        text.parse::<u64>()
            .map(serde_json::Number::from)
            .or_else(|_| text.parse::<i64>().map(serde_json::Number::from))
            .unwrap_or_else(|_| serde_json::Number::from(0_u8))
    }

    /// Replaces everything inside `value`, which is a secret: text, numbers and bytes. Keys,
    /// booleans and nulls are kept, so secret JSON keeps its structure.
    fn secret(&self, value: &mut Value) {
        match value {
            Value::String(text) => *text = self.text(text),
            Value::Number(number) => *number = self.number(number),
            Value::Array(items) => match as_bytes(items) {
                Some(bytes) => {
                    *items = self.bytes(&bytes).into_iter().map(Value::from).collect();
                }
                None => items.iter_mut().for_each(|item| self.secret(item)),
            },
            Value::Object(fields) => fields.values_mut().for_each(|field| self.secret(field)),
            Value::Bool(_) | Value::Null => {}
        }
    }

    /// Walks `recorded` beside `masked`: where they agree the value is not a secret and stays;
    /// where they differ it is replaced.
    fn replace(&self, recorded: &mut Value, masked: &Value) {
        if recorded == masked {
            return;
        }
        match (recorded, masked) {
            (Value::Object(fields), Value::Object(masked)) => {
                for (name, field) in fields.iter_mut() {
                    match masked.get(name) {
                        Some(masked) => self.replace(field, masked),
                        // The recorder writes `Some(None)` as `{"deja:some": null}`.
                        None if name == "deja:some" => {
                            self.replace(field, &Value::Object(masked.clone()));
                        }
                        None => self.secret(field),
                    }
                }
            }
            (Value::Array(items), Value::Array(masked)) if items.len() == masked.len() => {
                // The recorder writes a set in sorted order and the masked form does not, so
                // an item is first paired with one equal to it; an equal item holds no secret.
                let mut rest: Vec<&Value> = masked.iter().collect();
                let mut unpaired = Vec::new();
                for (index, item) in items.iter().enumerate() {
                    match rest.iter().position(|masked| *masked == item) {
                        Some(found) => {
                            rest.swap_remove(found);
                        }
                        None => unpaired.push(index),
                    }
                }
                if unpaired.len() == items.len() {
                    rest = masked.iter().collect();
                }
                for (index, masked) in unpaired.into_iter().zip(rest) {
                    if let Some(item) = items.get_mut(index) {
                        self.replace(item, masked);
                    }
                }
            }
            (recorded @ Value::Object(_), masked) if is_some_marker(recorded) => {
                if let Some(inner) = recorded.get_mut("deja:some") {
                    self.replace(inner, masked);
                }
            }
            (recorded, _) => self.secret(recorded),
        }
    }
}

fn is_some_marker(value: &Value) -> bool {
    value
        .as_object()
        .is_some_and(|fields| fields.len() == 1 && fields.contains_key("deja:some"))
}

/// `items` as bytes, when every item is a whole number from 0 to 255.
fn as_bytes(items: &[Value]) -> Option<Vec<u8>> {
    if items.is_empty() {
        return None;
    }
    items
        .iter()
        .map(|item| item.as_u64().and_then(|n| u8::try_from(n).ok()))
        .collect()
}

/// The fewest numerals of `radix` FF1 accepts: 6 digits, 5 letters, 3 bytes.
fn min_len(radix: u32) -> usize {
    let (mut len, mut values) = (1, u64::from(radix));
    while values < FF1_MIN_VALUES {
        values = values.saturating_mul(u64::from(radix));
        len += 1;
    }
    len.max(2)
}

/// `numerals` in blocks of [`BLOCK_LEN`]. A last block shorter than `min_len` is joined to the
/// one before it, so FF1 accepts every block.
fn blocks(numerals: &[u32], min_len: usize) -> Vec<&[u32]> {
    let mut blocks = Vec::new();
    let mut rest = numerals;
    while rest.len() > BLOCK_LEN && rest.len() - BLOCK_LEN >= min_len {
        let (block, after) = rest.split_at(BLOCK_LEN);
        blocks.push(block);
        rest = after;
    }
    blocks.push(rest);
    blocks
}

/// Whether `digits` passes the Luhn check.
fn passes_luhn(digits: &str) -> bool {
    digits
        .len()
        .checked_sub(1)
        .and_then(|at| digits.split_at_checked(at))
        .is_some_and(|(body, check)| check.starts_with(luhn_check_digit(body)))
}

/// The digit that makes `body` followed by it pass the Luhn check.
fn luhn_check_digit(body: &str) -> char {
    let sum: u32 = body
        .bytes()
        .rev()
        .enumerate()
        .map(|(position, byte)| {
            let digit = u32::from(byte.saturating_sub(b'0'));
            if position % 2 == 0 {
                let doubled = digit * 2;
                if doubled > 9 {
                    doubled - 9
                } else {
                    doubled
                }
            } else {
                digit
            }
        })
        .sum();
    char::from_digit((10 - sum % 10) % 10, 10).unwrap_or('0')
}

/// The key of each request being recorded, by correlation id, with the number of guards that hold it.
type Keys = HashMap<String, (Arc<RequestKey>, usize)>;
static KEYS: LazyLock<RwLock<Keys>> = LazyLock::new(Default::default);

/// Holds a recorded request's key. The key is dropped with the last guard for the request.
#[derive(Debug)]
pub struct KeyGuard(String);

/// Starts, or joins, a recorded request: its key is drawn on the first call and kept until
/// every guard for the request is dropped. Two requests that share a correlation id share a
/// key.
pub fn begin(correlation_id: &str) -> Option<KeyGuard> {
    let mut keys = KEYS.write().ok()?;
    match keys.get_mut(correlation_id) {
        Some((_, guards)) => *guards += 1,
        None => {
            keys.insert(
                correlation_id.to_owned(),
                (Arc::new(RequestKey::random()?), 1),
            );
        }
    }
    Some(KeyGuard(correlation_id.to_owned()))
}

/// How long a request's key is kept after its handling ends. A request can leave work running
/// that still records under it, such as a refund it hands to a background task.
const KEY_GRACE: std::time::Duration = std::time::Duration::from_secs(60);

impl Drop for KeyGuard {
    /// Anything recorded for the request after its key is dropped is written as a failure,
    /// never as the value.
    fn drop(&mut self) {
        let released = KEYS.write().ok().is_some_and(|mut keys| {
            keys.get_mut(&self.0).is_some_and(|(_, guards)| {
                *guards = guards.saturating_sub(1);
                *guards == 0
            })
        });
        if !released {
            return;
        }
        let correlation_id = std::mem::take(&mut self.0);
        let forget = move || {
            if let Ok(mut keys) = KEYS.write() {
                if keys
                    .get(&correlation_id)
                    .is_some_and(|(_, guards)| *guards == 0)
                {
                    keys.remove(&correlation_id);
                }
            }
        };
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => {
                runtime.spawn(async move {
                    tokio::time::sleep(KEY_GRACE).await;
                    forget();
                });
            }
            Err(_) => forget(),
        }
    }
}

fn request_key() -> Option<Arc<RequestKey>> {
    let correlation_id = deja::current_correlation_id()?;
    KEYS.read()
        .ok()?
        .get(&correlation_id)
        .map(|(key, _)| Arc::clone(key))
}

/// Whether this process is recording, as opposed to replaying or doing neither.
pub fn is_recording() -> bool {
    deja::installed_runtime_hook().is_some_and(|hook| !hook.is_replay())
}

/// Replaces every secret in `recorded`, which is `value` as the recorder serialized it.
///
/// Call it with the concrete type; see the module documentation.
pub fn stand_in_place<T: Serialize>(value: &T, recorded: &mut Value) -> Result<(), CaptureError> {
    let _capturing = deja::auto::Capturing::enter();
    let key = request_key().ok_or(CaptureError::NoRequestKey)?;
    stand_in_with(&key, value, recorded)
}

fn stand_in_with<T: Serialize>(
    key: &RequestKey,
    value: &T,
    recorded: &mut Value,
) -> Result<(), CaptureError> {
    let masked = hyperswitch_masking::masked_serialize(value).map_err(|_| CaptureError::Masked)?;
    key.replace(recorded, &masked);
    Ok(())
}

/// `value` as the recording holds it: serialized, with every secret replaced. While not
/// recording it is serialized as it is. A value that cannot be given stand-ins is written as
/// [`CAPTURE_FAILED`].
pub fn capture<T: Serialize>(value: &T) -> Value {
    let _capturing = deja::auto::Capturing::enter();
    if !is_recording() {
        return deja::canonical::to_value_or_null(value);
    }
    request_key()
        .ok_or(CaptureError::NoRequestKey)
        .and_then(|key| capture_with(&key, value))
        .unwrap_or_else(failed)
}

/// [`capture`] for a value held behind `dyn ErasedMaskSerialize`, which has no concrete type
/// to hand over: `plain` is the value serialized as it is, and `masked` is what its own
/// `masked_serialize()` returns, which is exact for a type-erased value.
pub fn capture_erased(
    plain: Result<Value, serde_json::Error>,
    masked: Result<Value, serde_json::Error>,
) -> Value {
    let Ok(mut recorded) = plain else {
        return failed(CaptureError::Masked);
    };
    if !is_recording() {
        return recorded;
    }
    let done = request_key()
        .ok_or(CaptureError::NoRequestKey)
        .and_then(|key| {
            let masked = masked.map_err(|_| CaptureError::Masked)?;
            key.replace(&mut recorded, &masked);
            Ok(())
        });
    match done {
        Ok(()) => recorded,
        Err(error) => failed(error),
    }
}

fn capture_with<T: Serialize>(key: &RequestKey, value: &T) -> Result<Value, CaptureError> {
    let mut recorded = deja::canonical::to_value_or_null(value);
    stand_in_with(key, value, &mut recorded)?;
    Ok(recorded)
}

fn failed(error: CaptureError) -> Value {
    serde_json::json!({ CAPTURE_FAILED: format!("{error:?}") })
}

impl RequestKey {
    /// Replaces the secrets in `raw`, a value as it travelled, by what its typed form says:
    /// `plain` and `masked` are that typed form serialized as it is and masked. A place where
    /// the two differ is a secret. A part of `raw` the type has no place for is kept.
    fn replace_raw(&self, raw: &mut Value, plain: &Value, masked: &Value) {
        if plain == masked {
            return;
        }
        match (raw, plain, masked) {
            (Value::Object(raw), Value::Object(plain), Value::Object(masked)) => {
                for (name, field) in raw.iter_mut() {
                    if let (Some(plain), Some(masked)) = (plain.get(name), masked.get(name)) {
                        self.replace_raw(field, plain, masked);
                    }
                }
            }
            (Value::Array(raw), Value::Array(plain), Value::Array(masked))
                if raw.len() == plain.len() && raw.len() == masked.len() =>
            {
                for ((item, plain), masked) in raw.iter_mut().zip(plain).zip(masked) {
                    self.replace_raw(item, plain, masked);
                }
            }
            (raw, _, _) => self.secret(raw),
        }
    }
}

/// A request's payload as its handler read it, by type: which parts of the body are secret.
/// The handler leaves it in the request's extensions for the middleware that records the
/// request, which holds the body only as bytes.
#[derive(Clone)]
pub struct TypedRequest {
    plain: Value,
    masked: Value,
}

impl std::fmt::Debug for TypedRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TypedRequest(..)")
    }
}

/// `payload` for the middleware that records the request. `None` while not recording.
pub fn typed_request<T: Serialize>(payload: &T) -> Option<TypedRequest> {
    let _capturing = deja::auto::Capturing::enter();
    if !is_recording() {
        return None;
    }
    Some(TypedRequest {
        plain: serde_json::to_value(payload).ok()?,
        masked: hyperswitch_masking::masked_serialize(payload).ok()?,
    })
}

impl TypedRequest {
    /// `body`, a request's JSON body as it arrived, with its secrets replaced. `None` when the
    /// body is not JSON or the request has no key; the caller then records no body.
    pub fn stand_in_body(&self, body: &[u8]) -> Option<Vec<u8>> {
        let key = request_key()?;
        let mut raw: Value = serde_json::from_slice(body).ok()?;
        key.replace_raw(&mut raw, &self.plain, &self.masked);
        serde_json::to_vec(&raw).ok()
    }
}

/// The body a recording holds for a response: the typed response with its secrets replaced.
#[derive(Clone)]
pub struct RecordedResponseBody(pub Vec<u8>);

impl std::fmt::Debug for RecordedResponseBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RecordedResponseBody(..)")
    }
}

/// The body a recording holds for the JSON response `body`. `None` while not recording.
pub fn response_body<T: Serialize>(body: &T) -> Option<RecordedResponseBody> {
    let _capturing = deja::auto::Capturing::enter();
    if !is_recording() {
        return None;
    }
    let stood_in = request_key()
        .ok_or(CaptureError::NoRequestKey)
        .and_then(|key| {
            let plain = serde_json::to_value(body).map_err(|_| CaptureError::Masked)?;
            let masked =
                hyperswitch_masking::masked_serialize(body).map_err(|_| CaptureError::Masked)?;
            let mut raw = plain.clone();
            key.replace_raw(&mut raw, &plain, &masked);
            Ok(raw)
        })
        .unwrap_or_else(failed);
    serde_json::to_vec(&stood_in).ok().map(RecordedResponseBody)
}

/// What the debug form of one bound value says about it.
#[derive(Debug, PartialEq, Eq)]
enum Bound {
    /// No secret in it.
    Plain,
    /// The whole value is a secret.
    Secret,
    /// A structure with these fields secret.
    Fields(Vec<String>),
}

/// The bound values of a statement as its debug form lists them (`.. -- binds: [a, b]`), in
/// order. A secret prints as its mask there, which is how a bound value is known to be one:
/// the statement itself carries only bytes. `None` when the list cannot be read.
fn bound_values(debug_statement: &str) -> Option<Vec<Bound>> {
    let (_, list) = debug_statement.rsplit_once(" -- binds: ")?;
    let list = list.trim().strip_prefix('[')?.strip_suffix(']')?;
    let mut bound = Vec::new();
    let mut entry = String::new();
    let (mut depth, mut quoted, mut escaped) = (0_usize, false, false);
    // An entry's text outside its quoted strings: what a mask can appear in.
    let mut unquoted = String::new();
    for ch in list.chars() {
        if quoted {
            match ch {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => quoted = false,
                _ => {}
            }
        } else {
            match ch {
                '"' => quoted = true,
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth = depth.checked_sub(1)?,
                ',' if depth == 0 => {
                    bound.push(classify(&unquoted));
                    entry.clear();
                    unquoted.clear();
                    continue;
                }
                _ => {}
            }
            unquoted.push(ch);
        }
        entry.push(ch);
    }
    if quoted || depth != 0 {
        return None;
    }
    if !entry.trim().is_empty() {
        bound.push(classify(&unquoted));
    }
    Some(bound)
}

/// Reads one entry of the list, with its quoted strings already removed.
fn classify(unquoted: &str) -> Bound {
    if !unquoted.contains('*') {
        return Bound::Plain;
    }
    let mut inner = unquoted.trim();
    while let Some(wrapped) = inner
        .strip_prefix("Some(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        inner = wrapped.trim();
    }
    if !inner.contains(['{', '(', '[']) {
        return Bound::Secret;
    }
    // `field: <mask>` for each secret field of a structure.
    let fields: Vec<String> = inner
        .split([',', '{'])
        .filter_map(|part| part.split_once(": "))
        .filter(|(_, value)| {
            let value = value.trim().trim_start_matches("Some(");
            value.contains('*') && !value.contains(['{', '(', '['])
        })
        .map(|(name, _)| name.trim().to_owned())
        .filter(|name| !name.is_empty() && name.chars().all(|ch| ch.is_alphanumeric() || ch == '_'))
        .collect();
    if fields.is_empty() {
        Bound::Secret
    } else {
        Bound::Fields(fields)
    }
}

impl RequestKey {
    /// The stand-in for a bound value that is a secret. Bytes are written `\x` and hex there.
    fn bound(&self, value: &mut Value) {
        let hex = value
            .as_str()
            .and_then(|text| text.strip_prefix("\\x"))
            .and_then(|hex| {
                (0..hex.len())
                    .step_by(2)
                    .map(|at| {
                        hex.get(at..at + 2)
                            .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                    })
                    .collect::<Option<Vec<u8>>>()
            });
        match hex {
            Some(bytes) => {
                let replaced: String = self
                    .bytes(&bytes)
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect();
                *value = Value::String(format!("\\x{replaced}"));
            }
            None => self.secret(value),
        }
    }

    /// Replaces the values under `fields`, at any depth.
    fn fields(&self, value: &mut Value, fields: &[String]) {
        match value {
            Value::Object(object) => {
                for (name, field) in object.iter_mut() {
                    if fields.contains(name) {
                        self.secret(field);
                    } else {
                        self.fields(field, fields);
                    }
                }
            }
            Value::Array(items) => items.iter_mut().for_each(|item| self.fields(item, fields)),
            _ => {}
        }
    }

    fn binds(&self, debug_statement: &str, binds: &mut Value) -> Result<(), CaptureError> {
        let Some(values) = binds.as_object_mut() else {
            return Ok(());
        };
        let bound = bound_values(debug_statement).filter(|bound| bound.len() == values.len());
        let Some(bound) = bound else {
            return Err(CaptureError::Binds);
        };
        for (position, bound) in (1_usize..).zip(bound) {
            let Some(value) = values.get_mut(&format!("${position}")) else {
                return Err(CaptureError::Binds);
            };
            match bound {
                Bound::Plain => {}
                Bound::Secret => self.bound(value),
                Bound::Fields(fields) => self.fields(value, &fields),
            }
        }
        Ok(())
    }
}

/// The bound values of a database statement as the recording holds them: `binds` (`$1`, `$2`,
/// .. to each value) with every secret replaced. `debug_statement` is the statement's debug
/// form, which says which are secret. While not recording, `binds` as they are. When the two do
/// not line up, no bound value is written at all.
pub fn stand_in_binds(debug_statement: &str, mut binds: Value) -> Value {
    if !is_recording() {
        return binds;
    }
    let done = request_key()
        .ok_or(CaptureError::NoRequestKey)
        .and_then(|key| key.binds(debug_statement, &mut binds));
    match done {
        Ok(()) => binds,
        Err(error) => failed(error),
    }
}

impl RequestKey {
    /// Every secret leaf of a typed value, as it is: the places where `plain` and `masked`
    /// differ.
    fn secret_leaves(plain: &Value, masked: &Value, leaves: &mut Vec<Value>) {
        if plain == masked {
            return;
        }
        match (plain, masked) {
            (Value::Object(plain), Value::Object(masked)) => {
                for (name, field) in plain {
                    match masked.get(name) {
                        Some(masked) => Self::secret_leaves(field, masked, leaves),
                        None => leaves.push(field.clone()),
                    }
                }
            }
            (Value::Array(plain), Value::Array(masked)) if plain.len() == masked.len() => {
                for (item, masked) in plain.iter().zip(masked) {
                    Self::secret_leaves(item, masked, leaves);
                }
            }
            (plain, _) => leaves.push(plain.clone()),
        }
    }

    /// Replaces in `args` each value that is, whole, one of `leaves`.
    fn conceal(&self, args: &mut Value, leaves: &[Value]) {
        if leaves.contains(args) {
            self.secret(args);
            return;
        }
        match args {
            Value::Object(fields) => fields
                .values_mut()
                .for_each(|field| self.conceal(field, leaves)),
            Value::Array(items) => items.iter_mut().for_each(|item| self.conceal(item, leaves)),
            _ => {}
        }
    }
}

/// The shortest secret a plain result is checked against.
const MIN_GIVEN_LEN: usize = 6;

/// How deja's automatic replace boundaries capture and rebuild values in hyperswitch: through
/// this module, so a recording holds stand-ins.
#[derive(Debug)]
pub struct Host;

impl deja::auto::Host for Host {
    fn capture<T: Serialize>(value: &T) -> Value {
        capture(value)
    }

    fn rebuild<T: DeserializeOwned>(recorded: Value) -> Option<T> {
        rebuild(recorded)
    }

    /// Notes the secrets an argument holds, as they are, for [`Self::capture_result`].
    fn capture_arg<T: Serialize>(value: &T, given: &mut Vec<Value>) -> Value {
        let _capturing = deja::auto::Capturing::enter();
        if is_recording() {
            if let (Ok(plain), Ok(masked)) = (
                serde_json::to_value(value),
                hyperswitch_masking::masked_serialize(value),
            ) {
                RequestKey::secret_leaves(&plain, &masked, given);
            }
        }
        capture(value)
    }

    /// A function can hand back, as plain data, a secret it was given: a card number as a
    /// `String`. A plain value in the result that is, whole, one of the secrets the call was
    /// given is recorded as that secret's stand-in. Short values are left: they match by
    /// chance.
    fn capture_result<T: Serialize>(value: &T, given: &[Value]) -> Value {
        let mut recorded = capture(value);
        let given: Vec<Value> = given
            .iter()
            .filter(|secret| match secret {
                Value::String(text) => text.len() >= MIN_GIVEN_LEN,
                Value::Array(items) => items.len() >= MIN_GIVEN_LEN,
                _ => false,
            })
            .cloned()
            .collect();
        if !given.is_empty() && is_recording() {
            match request_key() {
                Some(key) => key.conceal(&mut recorded, &given),
                None => return failed(CaptureError::NoRequestKey),
            }
        }
        recorded
    }

    /// A function that makes a secret out of plain input was handed the secret in the clear.
    /// An argument that is, whole, a value the result holds as a secret is recorded as that
    /// secret's stand-in. When the function made nothing that can be captured, every argument
    /// is replaced.
    fn conceal_input<T: Serialize>(args: &mut Value, result: Option<&T>) {
        let _capturing = deja::auto::Capturing::enter();
        if !is_recording() {
            return;
        }
        let Some(key) = request_key() else {
            *args = failed(CaptureError::NoRequestKey);
            return;
        };
        let leaves = result.and_then(|result| {
            let plain = serde_json::to_value(result).ok()?;
            let masked = hyperswitch_masking::masked_serialize(result).ok()?;
            let mut leaves = Vec::new();
            RequestKey::secret_leaves(&plain, &masked, &mut leaves);
            Some(leaves)
        });
        match leaves {
            Some(leaves) => key.conceal(args, &leaves),
            None => key.secret(args),
        }
    }
}

/// Reads a recorded value back. A value that does not read back is logged by its type and
/// the reader's reason; on replay the value holds stand-ins only.
fn rebuild<T: DeserializeOwned>(recorded: Value) -> Option<T> {
    deja::canonical::from_value(recorded)
        .map_err(|error| {
            tracing::warn!(
                value_type = std::any::type_name::<T>(),
                %error,
                "deja: a recorded value did not read back"
            );
        })
        .ok()
}

/// A replay codec for a value that serializes: recorded with every secret replaced, read back
/// as serialized.
#[derive(Debug)]
pub struct Codec<T>(PhantomData<fn() -> T>);

impl<T: Serialize + DeserializeOwned> deja::codec::ReplayCodec for Codec<T> {
    type Value = T;

    fn capture(value: &T) -> (Value, bool) {
        (capture(value), false)
    }

    fn reconstruct(recorded: Value) -> Option<T> {
        rebuild(recorded)
    }
}

/// [`Codec`] for a `Result`: the same envelope as `deja::codec::ResultCodec`, with the secrets
/// of the `Ok` value replaced.
#[derive(Debug)]
pub struct ResultCodec<T, E>(PhantomData<fn() -> (T, E)>);

impl<T, E> deja::codec::ReplayCodec for ResultCodec<T, E>
where
    T: Serialize + DeserializeOwned,
    E: Serialize + DeserializeOwned + error_stack::Context,
{
    type Value = Result<T, error_stack::Report<E>>;

    fn capture(value: &Self::Value) -> (Value, bool) {
        let (mut envelope, is_error) = deja::codec::ResultCodec::<T, E>::capture(value);
        if let (Ok(inner), true, Some(recorded)) =
            (value, is_recording(), envelope.get_mut("value"))
        {
            if let Err(error) = stand_in_place(inner, recorded) {
                *recorded = failed(error);
            }
        }
        (envelope, is_error)
    }

    fn reconstruct(recorded: Value) -> Option<Self::Value> {
        deja::codec::ResultCodec::<T, E>::reconstruct(recorded)
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use hyperswitch_masking::{Secret, StrongSecret};

    use super::*;

    fn key() -> RequestKey {
        RequestKey::random().expect("key")
    }

    #[derive(Serialize)]
    struct Inner {
        token: Secret<String>,
        note: String,
    }

    #[derive(Serialize)]
    #[serde(tag = "type", rename_all = "snake_case")]
    enum Method {
        Card {
            number: StrongSecret<String>,
            network: String,
        },
    }

    #[derive(Serialize)]
    struct Payment {
        id: String,
        amount: i64,
        email: Secret<String>,
        cvc: Secret<u16>,
        key: Secret<Vec<u8>>,
        metadata: Secret<Value>,
        absent: Option<Secret<String>>,
        #[serde(flatten)]
        inner: Inner,
        method: Method,
        tags: Vec<Secret<String>>,
    }

    fn payment() -> Payment {
        Payment {
            id: "pay_123".into(),
            amount: 6540,
            email: Secret::new("Jane.Carter@Example.com".into()),
            cvc: Secret::new(737),
            key: Secret::new(vec![7; 32]),
            metadata: Secret::new(
                serde_json::json!({ "name": "Jane Carter", "vip": true, "age": 41 }),
            ),
            absent: None,
            inner: Inner {
                token: Secret::new("tok_9Kf2LmQx7T".into()),
                note: "plain note".into(),
            },
            method: Method::Card {
                number: StrongSecret::new("4000056655665556".into()),
                network: "Visa".into(),
            },
            tags: vec![
                Secret::new("alpha-0001".into()),
                Secret::new("alpha-0002".into()),
            ],
        }
    }

    fn stood_in(key: &RequestKey, value: &Payment) -> Value {
        let mut recorded = serde_json::to_value(value).expect("serializes");
        stand_in_with(key, value, &mut recorded).expect("stand-ins");
        recorded
    }

    #[test]
    fn only_what_the_type_marks_secret_is_replaced() {
        let (key, real) = (key(), payment());
        let plain = serde_json::to_value(&real).unwrap();
        let recorded = stood_in(&key, &real);

        // Not secret: as it was.
        for path in [
            "/id",
            "/amount",
            "/note",
            "/absent",
            "/method/type",
            "/method/network",
        ] {
            assert_eq!(recorded.pointer(path), plain.pointer(path), "{path}");
        }
        // Secret: replaced, including inside a flattened struct, a tagged enum and a list.
        for path in [
            "/email",
            "/cvc",
            "/key",
            "/token",
            "/method/number",
            "/tags/0",
            "/tags/1",
        ] {
            assert_ne!(recorded.pointer(path), plain.pointer(path), "{path}");
        }
        // Secret JSON keeps its keys and its booleans; its text and numbers are replaced.
        assert_eq!(recorded.pointer("/metadata/vip"), Some(&Value::Bool(true)));
        assert_ne!(
            recorded.pointer("/metadata/name"),
            plain.pointer("/metadata/name")
        );
        assert_ne!(
            recorded.pointer("/metadata/age"),
            plain.pointer("/metadata/age")
        );
        assert!(!recorded.to_string().contains("Carter"));
        assert!(!recorded.to_string().contains("4000056655665556"));
    }

    #[test]
    fn a_stand_in_keeps_the_shape_of_the_value() {
        let recorded = stood_in(&key(), &payment());
        let email = recorded.pointer("/email").and_then(Value::as_str).unwrap();
        let shape = |text: &str| -> String {
            text.chars()
                .map(|ch| match ch {
                    c if c.is_ascii_digit() => '9',
                    c if c.is_ascii_uppercase() => 'A',
                    c if c.is_ascii_lowercase() => 'a',
                    c => c,
                })
                .collect()
        };
        assert_eq!(shape(email), shape("Jane.Carter@Example.com"));
        assert!(recorded.pointer("/cvc").is_some_and(Value::is_u64));
        let key_bytes = recorded.pointer("/key").and_then(Value::as_array).unwrap();
        assert_eq!(key_bytes.len(), 32);
    }

    #[test]
    fn the_same_value_gets_the_same_stand_in_within_a_request_and_not_across() {
        let (first, second) = (key(), key());
        assert_eq!(
            first.text("jane.carter@example.com"),
            first.text("jane.carter@example.com")
        );
        assert_ne!(
            first.text("jane.carter@example.com"),
            second.text("jane.carter@example.com")
        );
        // Short values too.
        assert_eq!(first.text("737"), first.text("737"));
    }

    #[test]
    fn different_values_never_share_a_stand_in() {
        let key = key();
        // Long enough for FF1: every 6-digit value in a sample.
        let long: HashSet<String> = (0..2_000)
            .map(|n| key.text(&format!("{:06}", n * 499)))
            .collect();
        assert_eq!(long.len(), 2_000);
        // Too short for FF1: every 3-digit value, which uses up the whole space.
        let short: HashSet<String> = (0..1_000).map(|n| key.text(&format!("{n:03}"))).collect();
        assert_eq!(short.len(), 1_000);
        // And every 2-letter value.
        let letters: HashSet<String> = (0..26_u8)
            .flat_map(|a| {
                (0..26_u8).map(move |b| format!("{}{}", char::from(b'a' + a), char::from(b'a' + b)))
            })
            .map(|pair| key.text(&pair))
            .collect();
        assert_eq!(letters.len(), 676);
    }

    #[test]
    fn a_card_stand_in_fails_the_luhn_check() {
        let key = key();
        for card in [
            "4000056655665556",
            "4242424242424242",
            "378282246310005",
            "5555555555554444",
        ] {
            let stand_in = key.text(card);
            assert_eq!(stand_in.len(), card.len());
            assert!(stand_in.bytes().all(|b| b.is_ascii_digit()));
            assert!(!passes_luhn(&stand_in), "{card} -> {stand_in}");
            assert_ne!(stand_in, card);
        }
    }

    #[test]
    fn long_runs_are_replaced_in_blocks() {
        let key = key();
        let long: String = (0..600)
            .map(|n| char::from(b'a' + u8::try_from(n % 26).unwrap()))
            .collect();
        let stand_in = key.text(&long);
        assert_eq!(stand_in.len(), 600);
        assert!(stand_in.bytes().all(|b| b.is_ascii_lowercase()));
        assert_ne!(stand_in, long);
        let lens = |len: usize| -> Vec<usize> {
            blocks(&vec![0; len], 5).iter().map(|b| b.len()).collect()
        };
        assert_eq!(lens(600), [256, 256, 88]);
        assert_eq!(lens(259), [259]);
    }

    #[test]
    fn every_masking_strategy_this_crate_can_see_masks_its_value() {
        // A secret whose mask equalled its value would not be found. The only such value is
        // the mask text itself.
        for text in ["", "a", "jane@example.com"] {
            let secret: Secret<String> = Secret::new(text.to_owned());
            let masked = hyperswitch_masking::masked_serialize(&secret).unwrap();
            assert_ne!(masked, Value::String(text.to_owned()), "{text:?}");
        }
    }

    #[test]
    fn the_recorder_s_own_form_is_handled() {
        #[derive(Serialize)]
        struct Row {
            // The recorder writes a set sorted, and `Some(None)` with a marker.
            tags: HashSet<String>,
            cleared: Option<Option<String>>,
            secret_cleared: Option<Option<Secret<String>>>,
            names: HashSet<Secret<String>>,
            note: String,
        }
        let row = Row {
            tags: (0..40).map(|n| format!("tag-{n}")).collect(),
            cleared: Some(None),
            secret_cleared: Some(Some(Secret::new("jane carter".into()))),
            names: ["jane carter", "john smith"]
                .into_iter()
                .map(|name| Secret::new(name.to_owned()))
                .collect(),
            note: "plain".into(),
        };
        let plain = deja::canonical::to_value_or_null(&row);
        let recorded = capture_with(&key(), &row).expect("captures");
        for path in ["/tags", "/cleared", "/note"] {
            assert_eq!(recorded.pointer(path), plain.pointer(path), "{path}");
        }
        for path in ["/secret_cleared", "/names/0", "/names/1"] {
            assert_ne!(recorded.pointer(path), plain.pointer(path), "{path}");
        }
        assert!(!recorded.to_string().contains("carter"));
    }

    #[test]
    fn json_text_and_base64_text_keep_their_structure() {
        use base64::Engine;
        let key = key();
        let json = key.text(r#"{"name":"Jane Carter","age":41,"vip":true}"#);
        let parsed: Value = serde_json::from_str(&json).expect("still JSON");
        assert_eq!(parsed.get("vip"), Some(&Value::Bool(true)));
        assert_ne!(
            parsed.get("name"),
            Some(&Value::String("Jane Carter".into()))
        );
        assert!(parsed.get("age").is_some_and(Value::is_u64));

        let engine = base64::engine::general_purpose::STANDARD;
        let encoded = key.text(&engine.encode("Jane Carter"));
        let decoded =
            String::from_utf8(engine.decode(&encoded).expect("still base64")).expect("still text");
        assert_eq!(decoded, key.text("Jane Carter"));
        assert_eq!(
            key.bytes(b"Jane Carter"),
            key.text("Jane Carter").into_bytes()
        );
    }

    #[test]
    fn a_key_lasts_until_its_last_guard() {
        let held = |id: &str| KEYS.read().unwrap().contains_key(id);
        let first = begin("req_guard_test").expect("guard");
        let second = begin("req_guard_test").expect("guard");
        drop(first);
        assert!(held("req_guard_test"));
        drop(second);
        assert!(!held("req_guard_test"));
    }

    #[test]
    fn a_bound_value_is_secret_when_its_debug_form_is_a_mask() {
        let statement = r#"INSERT INTO "t" ("a", "b") VALUES ($1, $2) -- binds: ["cus_1, (x)", *** alloc::string::String ***, Some(*****@example.com), None, 42, Address { city: Some(*** alloc::string::String ***), country: Some(US) }, Succeeded, "a\"*\"b"]"#;
        assert_eq!(
            bound_values(statement),
            Some(vec![
                Bound::Plain,
                Bound::Secret,
                Bound::Secret,
                Bound::Plain,
                Bound::Plain,
                Bound::Fields(vec!["city".into()]),
                Bound::Plain,
                Bound::Plain,
            ])
        );
        assert_eq!(bound_values("SELECT 1 -- binds: []"), Some(vec![]));
        assert_eq!(bound_values("SELECT 1"), None);
    }

    #[test]
    fn secret_bound_values_are_replaced_and_the_rest_kept() {
        let key = key();
        let statement = r#"UPDATE "t" SET .. -- binds: ["cus_1", *** alloc::string::String ***, *** Encrypted data of length 11 bytes ***, Address { city: Some(*** alloc::string::String ***), country: Some(US) }]"#;
        let real = serde_json::json!({
            "$1": "cus_1",
            "$2": "Jane Carter",
            "$3": "\\x4a616e6520436172746572",
            "$4": { "city": "London", "country": "US" },
        });
        let mut binds = real.clone();
        key.binds(statement, &mut binds).expect("lines up");
        assert_eq!(binds.get("$1"), real.get("$1"));
        assert_eq!(
            binds.get("$2"),
            Some(&Value::String(key.text("Jane Carter")))
        );
        // The same bytes get the same stand-in as a bound value and in a row.
        let bytes: String = key
            .bytes(b"Jane Carter")
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(binds.get("$3"), Some(&Value::String(format!("\\x{bytes}"))));
        assert_eq!(binds.pointer("/$4/country"), real.pointer("/$4/country"));
        assert_ne!(binds.pointer("/$4/city"), real.pointer("/$4/city"));

        // A list that does not line up replaces nothing and says so.
        let mut short = real.clone();
        assert_eq!(
            key.binds(r#"x -- binds: ["cus_1"]"#, &mut short),
            Err(CaptureError::Binds)
        );
    }

    #[test]
    fn a_body_as_it_arrived_is_replaced_where_its_type_says() {
        let key = key();
        let typed = payment();
        let plain = serde_json::to_value(&typed).unwrap();
        let masked = hyperswitch_masking::masked_serialize(&typed).unwrap();
        // As it arrived: one field the type has no place for, and fewer fields than the type.
        let arrived = serde_json::json!({
            "id": "pay_123",
            "email": "Jane.Carter@Example.com",
            "unknown_to_the_type": "kept",
            "metadata": { "name": "Jane Carter", "vip": true, "age": 41 },
            "method": { "type": "card", "number": "4000056655665556", "network": "Visa" },
        });
        let mut raw = arrived.clone();
        key.replace_raw(&mut raw, &plain, &masked);
        for path in [
            "/id",
            "/unknown_to_the_type",
            "/method/type",
            "/method/network",
            "/metadata/vip",
        ] {
            assert_eq!(raw.pointer(path), arrived.pointer(path), "{path}");
        }
        for path in ["/email", "/metadata/name", "/method/number"] {
            assert_ne!(raw.pointer(path), arrived.pointer(path), "{path}");
        }
        // The same value gets the same stand-in as in the typed form.
        assert_eq!(
            raw.pointer("/email"),
            stood_in(&key, &typed).pointer("/email")
        );
    }

    #[test]
    fn an_argument_that_is_a_secret_of_the_result_is_concealed() {
        let key = key();
        let made = Inner {
            token: Secret::new("4000056655665556".into()),
            note: "plain".into(),
        };
        let plain = serde_json::to_value(&made).unwrap();
        let masked = hyperswitch_masking::masked_serialize(&made).unwrap();
        let mut leaves = Vec::new();
        RequestKey::secret_leaves(&plain, &masked, &mut leaves);
        assert_eq!(leaves, [Value::String("4000056655665556".into())]);

        let mut args = serde_json::json!({ "number": "4000056655665556", "note": "plain", "raw": "{\"n\":\"4000056655665556\"}" });
        key.conceal(&mut args, &leaves);
        // The same stand-in the typed value gets, so replay's argument matches.
        assert_eq!(
            args.get("number"),
            Some(&Value::String(key.text("4000056655665556")))
        );
        assert_eq!(args.get("note"), Some(&Value::String("plain".into())));
        // Text that only contains the secret is left: it is recorded as it arrived elsewhere.
        assert_eq!(
            args.get("raw"),
            Some(&Value::String("{\"n\":\"4000056655665556\"}".into()))
        );
    }

    #[test]
    fn with_no_request_key_nothing_real_is_written() {
        // No request is being recorded on this thread.
        let mut recorded = serde_json::to_value(payment()).unwrap();
        assert_eq!(
            stand_in_place(&payment(), &mut recorded),
            Err(CaptureError::NoRequestKey)
        );
        assert!(failed(CaptureError::NoRequestKey)
            .get(CAPTURE_FAILED)
            .is_some());
    }
}
