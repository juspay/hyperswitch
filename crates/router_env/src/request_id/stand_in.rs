//! Stand-ins across a recording.
//!
//! A recorded request's own body is swapped by the ingress middleware. Its secrets also reach
//! the request's other events: the connector call, the database rows, the response. This module
//! holds the real-to-stand-in pairs each recorded request learned, and the rewrite that writes
//! those pairs over the request's events before they leave the process.
//!
//! Some values are rewritten in every event, whichever request it belongs to, because they can
//! be recognised on their own: ciphertext (database columns, the results of the recorded crypto
//! boundaries), data keys, and JWEs. Decrypting is where a request meets secrets it was not sent,
//! so a recorded decryption also teaches its request new pairs.
//!
//! Every stand-in comes from [`crate::stand_in_values`], a keyed permutation, so a value gets the
//! same stand-in in every request and every process.

use std::{
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicU64, Ordering},
        LazyLock, Mutex,
    },
    time::{Duration, Instant},
};

use base64::{engine::general_purpose, Engine as _};
use hyperswitch_masking::{PeekInterface, Secret};

use crate::stand_in_values;

/// A real value as it appears in text, and the stand-in written in its place.
pub type StandInPair = (Secret<String>, String);

/// How long a request's pairs are kept for its events to be written.
const PAIRS_KEPT_FOR: Duration = Duration::from_secs(600);

/// Values shorter than this are never searched for in other events: too likely to occur by chance.
const MIN_REPLACED_LEN: usize = 3;

/// Shortest AES-GCM ciphertext: a 12-byte nonce and a 16-byte tag.
const MIN_CIPHERTEXT_LEN: usize = 28;

/// Shortest text tried as base64.
const MIN_BASE64_LEN: usize = 8;

/// Fields of decrypted JSON whose text values are secrets. Other fields keep their values: many
/// are tags (`auth_type`, `card_network`) that the code reading them back branches on.
const SECRET_FIELDS: &[&str] = &[
    "account_number",
    "api_key",
    "api_secret",
    "bank_account_number",
    "card_holder_name",
    "card_number",
    "certificate",
    "city",
    "cvc",
    "email",
    "first_name",
    "iban",
    "key1",
    "key2",
    "last_name",
    "line1",
    "line2",
    "line3",
    "name",
    "nick_name",
    "number",
    "password",
    "phone",
    "private_key",
    "routing_number",
    "secret",
    "state",
    "token",
    "zip",
];

type Registered = (Instant, Vec<StandInPair>);

static PAIRS: LazyLock<Mutex<HashMap<String, Registered>>> = LazyLock::new(Default::default);

/// Per recorded request, the text values it carries in fields that are not secret.
type Plain = (Instant, HashSet<String>);

static PLAIN: LazyLock<Mutex<HashMap<String, Plain>>> = LazyLock::new(Default::default);

/// Events withheld from the recording because a real card number in them had no stand-in.
static WITHHELD: AtomicU64 = AtomicU64::new(0);

/// The component of the card boundaries, whose args hold the card number.
const CARD_BOUNDARIES: &str = "cards::validate";

/// What the recording gets for an event.
#[derive(Debug)]
pub enum Written {
    /// The event as it is: nothing in it is a secret this module knows.
    Unchanged,
    /// The event with its secrets written over.
    Rewritten(Box<deja::BoundaryEvent>),
    /// Nothing: the event holds a card number that has no stand-in.
    Withheld,
}

/// How many events have been withheld so far.
pub fn withheld_count() -> u64 {
    WITHHELD.load(Ordering::Relaxed)
}

/// The stand-in recorded for a secret text value. The masking crate says that it is secret;
/// which kind of secret it is, and so what replaces it, is decided here. A card number is told
/// by its mask (`mask`: its first six digits, the rest starred) or, for the shorter numbers the
/// crate masks whole and for numbers inside a secret JSON value, by being 12 to 19 digits that
/// pass the Luhn check.
pub(super) fn stand_in_for(real: &str, mask: Option<&str>) -> String {
    let is_card = mask.is_some_and(|mask| is_card_mask(real, mask))
        || ((12..=19).contains(&real.len()) && stand_in_values::passes_luhn(real));
    is_card
        .then(|| stand_in_values::card_number(real))
        .flatten()
        .unwrap_or_else(|| stand_in_values::text(real))
}

fn is_card_mask(real: &str, mask: &str) -> bool {
    real.bytes().all(|byte| byte.is_ascii_digit())
        && mask.len() == real.len()
        && real
            .get(..6)
            .and_then(|first| mask.strip_prefix(first))
            .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|byte| byte == b'*'))
}

/// The pairs to register for a secret: the value itself; for a card number, the spellings a
/// request body may hold it in (groups of four, spaced or dashed), each with its stand-in grouped
/// the same way; for an email, its two halves, which hyperswitch derives on its own (a user's
/// name from the part before the `@`, the domain from the part after it).
pub(super) fn pairs_for(real: &str, stand_in: &str) -> Vec<StandInPair> {
    let mut pairs = vec![(Secret::new(real.to_owned()), stand_in.to_owned())];
    if let (Some((real_local, real_domain)), Some((stand_in_local, stand_in_domain))) =
        (real.split_once('@'), stand_in.split_once('@'))
    {
        pairs.extend(
            [(real_local, stand_in_local), (real_domain, stand_in_domain)]
                .into_iter()
                .filter(|(real, stand_in)| !real.is_empty() && real != stand_in)
                .map(|(real, stand_in)| (Secret::new(real.to_owned()), stand_in.to_owned())),
        );
    }
    if stand_in_values::card_number(real).as_deref() == Some(stand_in) {
        pairs.extend(
            stand_in_values::card_spellings(real)
                .into_iter()
                .zip(stand_in_values::card_spellings(stand_in))
                .map(|(real, stand_in)| (Secret::new(real), stand_in)),
        );
    }
    pairs
}

/// Adds to the pairs a recorded request has learned, kept until its events are written.
pub fn register_pairs(correlation_id: &str, pairs: Vec<StandInPair>) {
    if pairs.is_empty() {
        return;
    }
    if let Ok(mut registered) = PAIRS.lock() {
        let now = Instant::now();
        registered.retain(|_, (at, _)| now.duration_since(*at) < PAIRS_KEPT_FOR);
        let (at, known) = registered
            .entry(correlation_id.to_owned())
            .or_insert_with(|| (now, Vec::new()));
        *at = now;
        for pair in pairs {
            if !known.iter().any(|(real, _)| real.peek() == pair.0.peek()) {
                known.push(pair);
            }
        }
    }
}

/// Records the text values a request carries in fields that are not secret: its path, its query
/// and the body fields the stand-in left alone. A decryption never learns one of them as a pair,
/// because rewriting it would also rewrite where the request uses it in the clear.
pub fn register_plain(correlation_id: &str, values: HashSet<String>) {
    if values.is_empty() {
        return;
    }
    if let Ok(mut registered) = PLAIN.lock() {
        let now = Instant::now();
        registered.retain(|_, (at, _)| now.duration_since(*at) < PAIRS_KEPT_FOR);
        let (at, known) = registered
            .entry(correlation_id.to_owned())
            .or_insert_with(|| (now, HashSet::new()));
        *at = now;
        known.extend(values);
    }
}

fn is_plain(correlation_id: &str, value: &str) -> bool {
    PLAIN.lock().is_ok_and(|registered| {
        registered
            .get(correlation_id)
            .is_some_and(|(_, values)| values.contains(value))
    })
}

fn pairs_of(correlation_id: &str) -> Vec<StandInPair> {
    PAIRS
        .lock()
        .ok()
        .and_then(|registered| {
            registered
                .get(correlation_id)
                .map(|(_, pairs)| pairs.clone())
        })
        .unwrap_or_default()
}

/// What the recording gets for `event`: as it is, with its secrets written over, or nothing.
pub fn rewritten(event: &deja::BoundaryEvent) -> Written {
    let card_number = (event.trait_name == CARD_BOUNDARIES)
        .then(|| event.args.get("number").cloned())
        .flatten();
    let mut event = event.clone();
    let mut count = 0;
    // The binds of a database query, by the type of the column each is bound to.
    let mut typed_binds = HashSet::new();
    if event.boundary == "db" {
        for payload in [&mut event.args, &mut event.request] {
            edit(payload, &mut count, |args| {
                typed_binds = super::db_binds::stand_in(args);
                !typed_binds.is_empty()
            });
        }
    }
    let mut learned = rewrite_recognised_secrets(&mut event, &mut count, &typed_binds);
    if let Some(correlation_id) = event.correlation_id.clone() {
        learned.retain(|(real, _)| !is_plain(&correlation_id, real.peek()));
        register_pairs(&correlation_id, learned);
        let pairs = pairs_of(&correlation_id);
        if !pairs.is_empty() {
            let replacements = Replacements::new(&pairs);
            // The ingress event's request already holds the stand-in body; its response does not.
            if event.boundary != "http_incoming" {
                replacements.rewrite_payload(&mut event.args, &mut count);
                replacements.rewrite_payload(&mut event.request, &mut count);
            }
            replacements.rewrite_payload(&mut event.result, &mut count);
            replacements.rewrite_payload(&mut event.response, &mut count);
            for image in [event.result_image.as_mut(), event.pre_image.as_mut()]
                .into_iter()
                .flatten()
            {
                replacements.rewrite_payload(image, &mut count);
            }
        }
    }
    // Fail closed: a card number the rewrite did not swap is real, and is never written.
    if card_number.is_some_and(|number| event.args.get("number") == Some(&number)) {
        let withheld = WITHHELD.fetch_add(1, Ordering::Relaxed) + 1;
        tracing::warn!(
            method = %event.method_name,
            withheld_total = withheld,
            "deja: card event withheld from the recording, its card number has no stand-in"
        );
        return Written::Withheld;
    }
    if count == 0 {
        return Written::Unchanged;
    }
    // The digest was taken over the real values.
    event.value_digest = None;
    recompute_query_state_keys(&mut event);
    Written::Rewritten(Box::new(event))
}

/// Rewrites what is a secret wherever it is found. The AES primitives are not here: they record
/// stand-ins themselves, by the type their caller names ([`plaintext`]).
fn rewrite_recognised_secrets(
    event: &mut deja::BoundaryEvent,
    count: &mut usize,
    typed_binds: &HashSet<String>,
) -> Vec<StandInPair> {
    let learned = Vec::new();
    if event.method_name == "generate_aes256_key" {
        edit(&mut event.result, count, |result| {
            result.get_mut("value").is_some_and(key_bytes)
        });
    }
    // Stored rows: database binds, and the copies of rows in redis and the in-memory cache.
    // The rows a database query returns, and their images, are stood in by type at capture
    // (`diesel_models::query::deja_rows`), so their ciphertext is already a stand-in here.
    let holds_rows = matches!(event.boundary.as_str(), "db" | "imc" | "redis");
    let typed_rows = event.boundary == "db";
    let mut sealed = HashSet::new();
    for (payload, is_typed, is_args) in [
        (&mut event.args, false, true),
        (&mut event.request, false, true),
        (&mut event.result, typed_rows, false),
        (&mut event.response, typed_rows, false),
    ]
    .into_iter()
    .chain(
        event
            .result_image
            .as_mut()
            .map(|image| (image, typed_rows, false)),
    )
    .chain(event.pre_image.as_mut().map(|image| (image, false, false)))
    {
        edit(payload, count, |value| {
            let mut changed = jwe_tokens(value);
            // A database query's binds whose column type is known are already replaced; the
            // rest are still recognised by their shape.
            let binds = (typed_rows && is_args)
                .then(|| value.pointer_mut("/inputs/binds"))
                .flatten()
                .and_then(serde_json::Value::as_object_mut);
            match binds {
                Some(binds) => {
                    for (_, bind) in binds
                        .iter_mut()
                        .filter(|(name, _)| !typed_binds.contains(*name))
                    {
                        changed |= ciphertext_columns(bind, &mut sealed);
                    }
                }
                None if holds_rows && !is_typed => {
                    changed |= ciphertext_columns(value, &mut sealed);
                }
                None => {}
            }
            changed
        });
    }
    // Row images spell a column as bare hex, which alone cannot be told from a hash: only the
    // ciphertexts this event already showed in a recognised spelling are rewritten there.
    if !sealed.is_empty() {
        let images = [
            event.result_image.as_mut().filter(|_| !typed_rows),
            event.pre_image.as_mut(),
        ];
        for image in images.into_iter().flatten() {
            edit(image, count, |value| bare_hex_ciphertext(value, &sealed));
        }
    }
    learned
}

/// Applies `rewrite` to the payload's value and stores it back when it reports a change.
fn edit(
    payload: &mut deja::Payload,
    count: &mut usize,
    rewrite: impl FnOnce(&mut serde_json::Value) -> bool,
) {
    let mut value = payload.to_value();
    if rewrite(&mut value) {
        *payload = deja::Payload::from(value);
        *count += 1;
    }
}

/// Finds the type of secret JSON that has no type for its fields, and returns its stand-in by
/// that type. Set once at boot by the crate that knows the types
/// (`hyperswitch_domain_models::secret_json`), which this crate cannot name.
static SECRET_JSON_TYPES: std::sync::OnceLock<fn(&serde_json::Value) -> Option<serde_json::Value>> =
    std::sync::OnceLock::new();

/// Registers the parser for secret JSON. Later calls are ignored.
pub fn set_secret_json_types(typed: fn(&serde_json::Value) -> Option<serde_json::Value>) {
    let _ = SECRET_JSON_TYPES.set(typed);
}

/// The stand-in for secret JSON by the type it is, when a parser is registered and knows it.
pub(super) fn typed_secret_json(document: &serde_json::Value) -> Option<serde_json::Value> {
    SECRET_JSON_TYPES.get().and_then(|typed| typed(document))
}

/// Whether this process is recording: capturing, and not replaying. A replayed process already
/// runs on stand-ins, so nothing it captures is replaced again.
pub fn is_recording() -> bool {
    deja::installed_runtime_hook()
        .is_some_and(|hook| !hook.is_replay() && hook.capture_verdict().should_capture())
}

/// The stand-in for the plaintext at an AES primitive, by what its typed caller says it is.
/// Each returns the bytes a recording holds in place of `real`.
pub mod plaintext {
    use serde::{de::DeserializeOwned, Serialize};

    use super::{decrypted_text, learn_now, stand_in_values};

    /// A secret that is text (`Secret<String, _>`), or JSON with no type for its fields
    /// (`Secret<serde_json::Value, _>`), whose secret fields are told by name.
    pub fn text(real: &[u8]) -> Vec<u8> {
        let Ok(real) = std::str::from_utf8(real) else {
            return key(real);
        };
        let mut learned = Vec::new();
        let stand_in = decrypted_text(real, &mut learned);
        learn_now(learned);
        stand_in.into_bytes()
    }

    /// A secret that is bytes (`Secret<Vec<u8>, _>`): key material.
    pub fn key(real: &[u8]) -> Vec<u8> {
        stand_in_values::bytes(real, "bytes")
    }

    /// A secret that is the JSON of `T` (`EncryptedJsonType<T>`): the fields `T` marks secret
    /// are replaced, the others kept.
    pub fn typed<T: Serialize + DeserializeOwned>(real: &[u8]) -> Vec<u8> {
        let stand_in = serde_json::from_slice::<T>(real).ok().and_then(|value| {
            let mut json = serde_json::to_value(&value).ok()?;
            typed_into(&value, &mut json).then_some(())?;
            serde_json::to_vec(&json).ok()
        });
        stand_in.unwrap_or_else(|| text(real))
    }

    /// Writes into `json`, a JSON document of `value`, the stand-in of every field `value`'s type
    /// marks secret. `false` when a stand-in has no place in `json`, which is then not to be used.
    pub fn typed_into<T: Serialize>(value: &T, json: &mut serde_json::Value) -> bool {
        match typed_pairs(value, json) {
            Some(pairs) => {
                learn_now(pairs);
                true
            }
            None => false,
        }
    }

    /// [`typed_into`] for a caller whose values are captured by type everywhere they go, so
    /// that nothing needs to be learned from them.
    pub fn typed_into_quietly<T: Serialize>(value: &T, json: &mut serde_json::Value) -> bool {
        typed_pairs(value, json).is_some()
    }

    fn typed_pairs<T: Serialize>(
        value: &T,
        json: &mut serde_json::Value,
    ) -> Option<Vec<super::StandInPair>> {
        let real = serde_json::to_value(value).ok()?;
        let masked = hyperswitch_masking::masked_serialize(value).ok()?;
        let (stand_in, pairs, _) = super::super::RecordedRequestStandIn::from_diff(
            &real,
            &masked,
            stand_in_values::is_kept_real,
        );
        stand_in.write_into(json).then_some(pairs)
    }
}

/// Registers pairs a typed capture learned, for the events of this request that are not yet
/// captured by type and still go through [`rewritten`].
fn learn_now(pairs: Vec<StandInPair>) {
    if let Some(correlation_id) = deja::current_correlation_id() {
        let pairs = pairs
            .into_iter()
            .filter(|(real, _)| !is_plain(&correlation_id, real.peek()))
            .collect();
        register_pairs(&correlation_id, pairs);
    }
}

/// The stand-in for decrypted text: plain text by its stand-in, JSON by the stand-ins of its
/// secret fields. Every text pair is learned.
fn decrypted_text(text: &str, learned: &mut Vec<StandInPair>) -> String {
    match text.trim_start().chars().next() {
        None => text.to_owned(),
        Some('{' | '[' | '"') => match serde_json::from_str::<serde_json::Value>(text) {
            Ok(serde_json::Value::String(inner)) => {
                let stand_in = learn(&inner, stand_in_values::text(&inner), learned);
                serde_json::Value::String(stand_in).to_string()
            }
            Ok(mut json) => {
                if secret_fields(&mut json, learned) {
                    json.to_string()
                } else {
                    text.to_owned()
                }
            }
            Err(_) => learn(text, stand_in_values::text(text), learned),
        },
        Some(_) => learn(text, stand_in_values::text(text), learned),
    }
}

fn learn(real: &str, stand_in: String, learned: &mut Vec<StandInPair>) -> String {
    if real != stand_in {
        learned.extend(pairs_for(real, &stand_in));
    }
    stand_in
}

/// Replaces the text values of [`SECRET_FIELDS`] in decrypted JSON.
fn secret_fields(value: &mut serde_json::Value, learned: &mut Vec<StandInPair>) -> bool {
    match value {
        serde_json::Value::Object(fields) => {
            let mut changed = false;
            for (key, field) in fields.iter_mut() {
                let is_secret = SECRET_FIELDS.contains(&key.to_ascii_lowercase().as_str());
                match field {
                    serde_json::Value::String(text) if is_secret && !text.is_empty() => {
                        let stand_in = match key.as_str() {
                            "card_number" => stand_in_values::card_number(text)
                                .unwrap_or_else(|| stand_in_values::text(text)),
                            _ => stand_in_values::text(text),
                        };
                        *text = learn(text, stand_in, learned);
                        changed = true;
                    }
                    other => changed |= secret_fields(other, learned),
                }
            }
            changed
        }
        serde_json::Value::Array(items) => items.iter_mut().fold(false, |changed, item| {
            secret_fields(item, learned) | changed
        }),
        _ => false,
    }
}

/// A recorded data key (a JSON byte array) by its stand-in bytes.
fn key_bytes(value: &mut serde_json::Value) -> bool {
    let Some(bytes) = byte_array(value) else {
        return false;
    };
    *value = serde_json::Value::from(stand_in_values::bytes(&bytes, "bytes"));
    true
}

/// Rewrites encrypted database columns: `\x…` hex binds and `{"inner": [bytes]}` values.
/// Every real ciphertext it rewrites is added to `sealed`.
fn ciphertext_columns(value: &mut serde_json::Value, sealed: &mut HashSet<Vec<u8>>) -> bool {
    match value {
        serde_json::Value::String(text) => {
            let Some(bytes) = text.strip_prefix("\\x").and_then(decode_hex) else {
                return false;
            };
            if bytes.len() < MIN_CIPHERTEXT_LEN {
                return false;
            }
            *text = format!("\\x{}", encode_hex(&stand_in_values::ciphertext(&bytes)));
            sealed.insert(bytes);
            true
        }
        serde_json::Value::Object(fields) if fields.len() == 1 && fields.contains_key("inner") => {
            let bytes = fields.get("inner").and_then(byte_array);
            match (bytes, fields.get_mut("inner")) {
                (Some(bytes), Some(inner)) if bytes.len() >= MIN_CIPHERTEXT_LEN => {
                    *inner = serde_json::Value::from(stand_in_values::ciphertext(&bytes));
                    sealed.insert(bytes);
                    true
                }
                _ => false,
            }
        }
        serde_json::Value::Object(fields) => fields.values_mut().fold(false, |changed, field| {
            ciphertext_columns(field, sealed) | changed
        }),
        serde_json::Value::Array(items) => items.iter_mut().fold(false, |changed, item| {
            ciphertext_columns(item, sealed) | changed
        }),
        _ => false,
    }
}

/// Rewrites bare-hex strings that spell one of the `sealed` ciphertexts.
fn bare_hex_ciphertext(value: &mut serde_json::Value, sealed: &HashSet<Vec<u8>>) -> bool {
    match value {
        serde_json::Value::String(text) => match decode_hex(text) {
            Some(bytes) if sealed.contains(&bytes) => {
                *text = encode_hex(&stand_in_values::ciphertext(&bytes));
                true
            }
            _ => false,
        },
        serde_json::Value::Object(fields) => fields.values_mut().fold(false, |changed, field| {
            bare_hex_ciphertext(field, sealed) | changed
        }),
        serde_json::Value::Array(items) => items.iter_mut().fold(false, |changed, item| {
            bare_hex_ciphertext(item, sealed) | changed
        }),
        _ => false,
    }
}

/// Rewrites every compact JWE: its wrapped key, ciphertext and tag by stand-in bytes; its header
/// and IV kept.
fn jwe_tokens(value: &mut serde_json::Value) -> bool {
    match value {
        serde_json::Value::String(text) => match jwe_stand_in(text) {
            Some(stand_in) => {
                *text = stand_in;
                true
            }
            None => false,
        },
        serde_json::Value::Object(fields) => fields
            .values_mut()
            .fold(false, |changed, field| jwe_tokens(field) | changed),
        serde_json::Value::Array(items) => items
            .iter_mut()
            .fold(false, |changed, item| jwe_tokens(item) | changed),
        _ => false,
    }
}

fn jwe_stand_in(token: &str) -> Option<String> {
    let segments: Vec<&str> = token.split('.').collect();
    let [header, _, _, _, _] = segments.as_slice() else {
        return None;
    };
    jose_header(header).filter(|header| header.contains_key("enc"))?;
    let engine = general_purpose::URL_SAFE_NO_PAD;
    let rewritten: Option<Vec<String>> = segments
        .iter()
        .enumerate()
        .map(|(index, segment)| match index {
            1 | 3 | 4 => engine
                .decode(segment)
                .ok()
                .map(|bytes| engine.encode(stand_in_values::bytes(&bytes, "jwe"))),
            _ => Some((*segment).to_owned()),
        })
        .collect();
    rewritten.map(|segments| segments.join("."))
}

fn jose_header(segment: &str) -> Option<serde_json::Map<String, serde_json::Value>> {
    let decoded = general_purpose::URL_SAFE_NO_PAD.decode(segment).ok()?;
    match serde_json::from_slice(&decoded).ok()? {
        serde_json::Value::Object(header) if header.contains_key("alg") => Some(header),
        _ => None,
    }
}

fn byte_array(value: &serde_json::Value) -> Option<Vec<u8>> {
    value
        .as_array()?
        .iter()
        .map(|item| item.as_u64().and_then(|byte| u8::try_from(byte).ok()))
        .collect()
}

fn decode_hex(hex: &str) -> Option<Vec<u8>> {
    if !hex.len().is_multiple_of(2) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..hex.len())
        .step_by(2)
        .map(|at| {
            hex.get(at..at + 2)
                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
        })
        .collect()
}

fn encode_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A database event's query state key is a fingerprint of its inputs, so it is taken again from
/// the rewritten args.
fn recompute_query_state_keys(event: &mut deja::BoundaryEvent) {
    const QUERY_KEY: &str = "deja:state:v1:db_query:";
    if event.boundary != "db" {
        return;
    }
    let args = &*event.args;
    let (Some(operation), Some(table), Some(sql)) = (
        args.get("operation").and_then(serde_json::Value::as_str),
        args.get("table").and_then(serde_json::Value::as_str),
        args.get("sql").and_then(serde_json::Value::as_str),
    ) else {
        return;
    };
    let inputs = args.get("inputs").unwrap_or(&serde_json::Value::Null);
    let key = deja::db::query_state_key(operation, table, sql, inputs);
    for set in [&mut event.read_set, &mut event.write_set] {
        set.iter_mut()
            .filter(|entry| entry.starts_with(QUERY_KEY))
            .for_each(|entry| entry.clone_from(&key));
    }
}

/// Each real value in the spellings it is recorded in, longest first, and the halves of emails,
/// which are replaced only where a value is exactly one of them.
struct Replacements(Vec<(String, String)>, HashMap<String, String>);

impl Replacements {
    fn new(pairs: &[StandInPair]) -> Self {
        // A local part or a domain is a pair only because hyperswitch stores it on its own (a
        // user's name, an email domain); inside a longer value (a URL) it is not that secret.
        let emails: Vec<&str> = pairs
            .iter()
            .map(|(real, _)| real.peek().as_str())
            .filter(|real| real.contains('@'))
            .collect();
        let is_half = |real: &str| {
            emails.iter().any(|email| {
                email
                    .strip_suffix(real)
                    .is_some_and(|rest| rest.ends_with('@'))
                    || email
                        .strip_prefix(real)
                        .is_some_and(|rest| rest.starts_with('@'))
            })
        };
        let (halves, whole): (Vec<_>, Vec<_>) =
            pairs.iter().partition(|(real, _)| is_half(real.peek()));
        let halves = halves
            .into_iter()
            .map(|(real, stand_in)| (real.peek().clone(), stand_in.clone()))
            .collect();
        let mut spellings: Vec<(String, String)> = whole
            .into_iter()
            .filter(|(real, _)| real.peek().len() >= MIN_REPLACED_LEN)
            .flat_map(|(real, stand_in)| {
                let real = real.peek();
                [
                    (real.clone(), stand_in.clone()),
                    (form_encoded(real), form_encoded(stand_in)),
                ]
            })
            .collect();
        spellings.sort_by(|(a, _), (b, _)| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        spellings.dedup_by(|(a, _), (b, _)| a == b);
        Self(spellings, halves)
    }

    fn rewrite_payload(&self, payload: &mut deja::Payload, count: &mut usize) {
        let mut value = payload.to_value();
        let before = *count;
        self.rewrite_value(&mut value, count);
        if *count != before {
            *payload = deja::Payload::from(value);
        }
    }

    fn rewrite_value(&self, value: &mut serde_json::Value, count: &mut usize) {
        match value {
            serde_json::Value::String(text) => {
                if let Some(rewritten) = self.rewrite_string(text, count) {
                    *text = rewritten;
                }
            }
            serde_json::Value::Object(fields) if is_row_column(fields) => {
                // A column of a database row image holds its value twice: as text, and as the
                // bytes that went over the wire, in hex. Replay seeds its database from the
                // bytes, so both are rewritten alike.
                if let Some(rewritten) = fields
                    .get("wire")
                    .and_then(serde_json::Value::as_str)
                    .and_then(|wire| self.rewrite_wire(wire, count))
                {
                    fields.insert("wire".to_owned(), serde_json::Value::String(rewritten));
                }
                if let Some(value) = fields.get_mut("value") {
                    self.rewrite_value(value, count);
                }
            }
            serde_json::Value::Object(fields) if is_captured_body(fields) => {
                // A captured body: rewrite its text and rebuild the rest from it, so its text,
                // JSON and raw bytes agree, as the ingress swap does.
                let rewritten = fields
                    .get("text")
                    .and_then(serde_json::Value::as_str)
                    .and_then(|text| self.replace_in(text, count));
                if let Some(serde_json::Value::Object(rebuilt)) =
                    rewritten.map(|text| deja::http::body(text.as_bytes()))
                {
                    fields.extend(rebuilt);
                }
            }
            serde_json::Value::Object(fields) => fields
                .values_mut()
                .for_each(|field| self.rewrite_value(field, count)),
            serde_json::Value::Array(_) => {
                // Text recorded as a JSON byte array.
                let rewritten = byte_array(value)
                    .filter(|bytes| bytes.len() >= MIN_REPLACED_LEN)
                    .and_then(|bytes| String::from_utf8(bytes).ok())
                    .and_then(|text| self.replace_in(&text, count));
                match (rewritten, value) {
                    (Some(text), value) => *value = serde_json::Value::from(text.into_bytes()),
                    (None, serde_json::Value::Array(items)) => items
                        .iter_mut()
                        .for_each(|item| self.rewrite_value(item, count)),
                    (None, _) => {}
                }
            }
            serde_json::Value::Null | serde_json::Value::Bool(_) | serde_json::Value::Number(_) => {
            }
        }
    }

    /// A whole text value rewritten: the stand-in of an email half it is exactly, or
    /// [`Self::rewrite_text`]. `None` when it holds none of the real values.
    fn rewrite_string(&self, text: &str, count: &mut usize) -> Option<String> {
        match self.1.get(text) {
            Some(stand_in) => {
                *count += 1;
                Some(stand_in.clone())
            }
            None => self.rewrite_text(text, count),
        }
    }

    /// A column's wire bytes (hex) rewritten, when they are text: plain text, or JSON, which
    /// PostgreSQL's binary `jsonb` prefixes with a version byte. Each JSON leaf is rewritten as
    /// the column's parsed value is, so the two stay the same.
    fn rewrite_wire(&self, wire: &str, count: &mut usize) -> Option<String> {
        const JSONB_VERSION: u8 = 1;
        let bytes = decode_hex(wire)?;
        let (prefix, body) = match bytes.split_first() {
            Some((&JSONB_VERSION, rest)) => (Some(JSONB_VERSION), rest),
            _ => (None, bytes.as_slice()),
        };
        let text = std::str::from_utf8(body).ok()?;
        let before = *count;
        let rewritten = match serde_json::from_str::<serde_json::Value>(text) {
            Ok(mut json @ (serde_json::Value::Object(_) | serde_json::Value::Array(_))) => {
                self.rewrite_value(&mut json, count);
                (*count != before).then(|| json.to_string())
            }
            _ => self.rewrite_string(text, count),
        }?;
        let mut rewritten_bytes: Vec<u8> = prefix.into_iter().collect();
        rewritten_bytes.extend(rewritten.into_bytes());
        Some(encode_hex(&rewritten_bytes))
    }

    /// `text` rewritten: as plain or form-encoded text, as a JWS whose payload holds the values,
    /// or as base64 of text holding them. `None` when it holds none of the real values.
    fn rewrite_text(&self, text: &str, count: &mut usize) -> Option<String> {
        self.replace_in(text, count)
            .or_else(|| self.rewrite_jws(text, count))
            .or_else(|| self.rewrite_base64(text, count))
    }

    fn rewrite_jws(&self, token: &str, count: &mut usize) -> Option<String> {
        let segments: Vec<&str> = token.split('.').collect();
        let [header, payload, signature] = segments.as_slice() else {
            return None;
        };
        jose_header(header)?;
        let engine = general_purpose::URL_SAFE_NO_PAD;
        let decoded = String::from_utf8(engine.decode(payload).ok()?).ok()?;
        let rewritten = self
            .replace_in(&decoded, count)
            .or_else(|| self.rewrite_jws(&decoded, count))?;
        Some(format!("{header}.{}.{signature}", engine.encode(rewritten)))
    }

    fn rewrite_base64(&self, text: &str, count: &mut usize) -> Option<String> {
        if text.len() < MIN_BASE64_LEN {
            return None;
        }
        let is_url_safe = text.contains(['-', '_']);
        let is_padded = text.ends_with('=');
        let engine = match (is_url_safe, is_padded) {
            (false, true) => general_purpose::STANDARD,
            (false, false) => general_purpose::STANDARD_NO_PAD,
            (true, true) => general_purpose::URL_SAFE,
            (true, false) => general_purpose::URL_SAFE_NO_PAD,
        };
        let decoded = String::from_utf8(engine.decode(text).ok()?).ok()?;
        let rewritten = self.replace_in(&decoded, count)?;
        Some(engine.encode(rewritten))
    }

    /// `text` with every whole occurrence of a real value replaced, in one pass, or `None` when
    /// it holds none. A value counts only where it is not part of a longer word or number.
    fn replace_in(&self, text: &str, count: &mut usize) -> Option<String> {
        let mut rewritten = String::with_capacity(text.len());
        let mut found = false;
        let mut rest = text;
        let mut previous: Option<char> = None;
        while let Some(current) = rest.chars().next() {
            let at_start = !previous.is_some_and(char::is_alphanumeric);
            let matched = at_start
                .then(|| {
                    self.0.iter().find(|(real, _)| {
                        rest.strip_prefix(real.as_str()).is_some_and(|after| {
                            !after.chars().next().is_some_and(char::is_alphanumeric)
                        })
                    })
                })
                .flatten();
            match matched {
                Some((real, stand_in)) => {
                    rewritten.push_str(stand_in);
                    previous = real.chars().last();
                    rest = rest.get(real.len()..).unwrap_or_default();
                    *count += 1;
                    found = true;
                }
                None => {
                    rewritten.push(current);
                    previous = Some(current);
                    rest = rest.get(current.len_utf8()..).unwrap_or_default();
                }
            }
        }
        found.then_some(rewritten)
    }
}

/// A column of a database row image (`deja::db` row images): its name, type, value and wire bytes.
fn is_row_column(fields: &serde_json::Map<String, serde_json::Value>) -> bool {
    fields.contains_key("wire") && fields.contains_key("type_oid") && fields.contains_key("name")
}

fn is_captured_body(fields: &serde_json::Map<String, serde_json::Value>) -> bool {
    fields.get("captured") == Some(&serde_json::Value::Bool(true))
        && fields.contains_key("text")
        && fields.contains_key("raw_bytes")
}

/// `value` as an `application/x-www-form-urlencoded` body spells it.
fn form_encoded(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => {
                char::from(byte).to_string()
            }
            b' ' => "+".to_owned(),
            other => format!("%{other:02X}"),
        })
        .collect()
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn replacements(pairs: &[(&str, &str)]) -> Replacements {
        let pairs: Vec<StandInPair> = pairs
            .iter()
            .map(|(real, stand_in)| (Secret::new((*real).to_owned()), (*stand_in).to_owned()))
            .collect();
        Replacements::new(&pairs)
    }

    #[test]
    fn a_value_is_found_in_every_spelling() {
        let replacements = replacements(&[("Jane Carter", "Xqmd Bnwvtl")]);
        let mut count = 0;
        let mut value = serde_json::json!({
            "plain": "name: Jane Carter",
            "form": "name=Jane+Carter",
            "base64": general_purpose::STANDARD.encode("name: Jane Carter"),
            "bytes": serde_json::Value::from(b"Jane Carter".to_vec()),
        });
        replacements.rewrite_value(&mut value, &mut count);
        assert_eq!(value["plain"], "name: Xqmd Bnwvtl");
        assert_eq!(value["form"], "name=Xqmd+Bnwvtl");
        assert_eq!(
            value["base64"],
            general_purpose::STANDARD.encode("name: Xqmd Bnwvtl")
        );
        assert_eq!(
            value["bytes"],
            serde_json::Value::from(b"Xqmd Bnwvtl".to_vec())
        );
        assert_eq!(count, 4);
    }

    #[test]
    fn a_jws_payload_is_rewritten_inside_the_token() {
        let engine = general_purpose::URL_SAFE_NO_PAD;
        let token = format!(
            "{}.{}.c2lnbmF0dXJl",
            engine.encode(r#"{"alg":"RS256"}"#),
            engine.encode(r#"{"card_number":"4000056655665556"}"#)
        );
        let replacements = replacements(&[("4000056655665556", "4242425512345673")]);
        let rewritten = replacements
            .rewrite_text(&token, &mut 0)
            .expect("the payload holds the card");
        let payload = rewritten.split('.').nth(1).unwrap_or_default();
        assert_eq!(
            engine.decode(payload).ok(),
            Some(br#"{"card_number":"4242425512345673"}"#.to_vec())
        );
    }

    #[test]
    fn a_ciphertext_column_is_the_same_stand_in_in_every_spelling() {
        let sealed: Vec<u8> = (0..40).collect();
        let mut bind = serde_json::Value::String(format!("\\x{}", encode_hex(&sealed)));
        let mut row = serde_json::json!({ "inner": sealed.clone() });
        assert!(ciphertext_columns(&mut bind, &mut HashSet::new()));
        assert!(ciphertext_columns(&mut row, &mut HashSet::new()));
        let stand_in = stand_in_values::ciphertext(&sealed);
        assert_eq!(bind, format!("\\x{}", encode_hex(&stand_in)));
        assert_eq!(row, serde_json::json!({ "inner": stand_in }));
    }

    #[test]
    fn a_row_image_rewrites_only_the_ciphertexts_its_event_showed() {
        let sealed: Vec<u8> = (0..40).collect();
        let hash = "ab".repeat(32);
        let mut seen = HashSet::new();
        assert!(ciphertext_columns(
            &mut serde_json::json!({ "key": { "inner": sealed.clone() } }),
            &mut seen
        ));
        let mut image = serde_json::json!({ "columns": [encode_hex(&sealed), hash.clone()] });
        assert!(bare_hex_ciphertext(&mut image, &seen));
        let stand_in = encode_hex(&stand_in_values::ciphertext(&sealed));
        assert_eq!(image, serde_json::json!({ "columns": [stand_in, hash] }));
    }

    #[test]
    fn a_decryption_does_not_learn_a_value_the_request_carries_in_the_clear() {
        let correlation_id = "plain-value-test";
        register_plain(correlation_id, HashSet::from(["London".to_owned()]));
        let mut learned = Vec::new();
        assert_ne!(decrypted_text("London", &mut learned), "London");
        learned.retain(|(real, _)| !is_plain(correlation_id, real.peek()));
        assert!(learned.is_empty());
        assert!(!is_plain("another-request", "London"));
    }

    #[test]
    fn an_email_also_pairs_the_halves_hyperswitch_derives_from_it() {
        let real = "jane.carter@example.com";
        let stand_in = stand_in_values::text(real);
        let (stand_in_local, stand_in_domain) =
            stand_in.split_once('@').expect("the stand-in keeps the @");
        let pairs: Vec<(String, String)> = pairs_for(real, &stand_in)
            .into_iter()
            .map(|(real, stand_in)| (real.peek().clone(), stand_in))
            .collect();
        assert!(pairs.contains(&("jane.carter".to_owned(), stand_in_local.to_owned())));
        assert!(pairs.contains(&("example.com".to_owned(), stand_in_domain.to_owned())));
    }

    #[test]
    fn an_email_half_is_replaced_only_where_a_value_is_exactly_it() {
        let real = "jane.carter@example.com";
        let stand_in = stand_in_values::text(real);
        let (_, stand_in_domain) = stand_in.split_once('@').expect("the stand-in keeps the @");
        let replacements = Replacements::new(&pairs_for(real, &stand_in));
        let mut value = serde_json::json!({
            "domain": "example.com",
            "return_url": "https://example.com/",
            "email": real,
        });
        replacements.rewrite_value(&mut value, &mut 0);
        assert_eq!(value["domain"], stand_in_domain);
        assert_eq!(value["return_url"], "https://example.com/");
        assert_eq!(value["email"], stand_in.as_str());
    }

    #[test]
    fn a_row_image_column_is_rewritten_in_its_value_and_in_its_wire_bytes() {
        let real = "jane.carter@example.com";
        let stand_in = stand_in_values::text(real);
        let replacements = Replacements::new(&pairs_for(real, &stand_in));
        let json = format!(r#"{{"email":"{real}","city":"London"}}"#);
        let mut jsonb = vec![1_u8];
        jsonb.extend(json.as_bytes());
        let mut image = serde_json::json!({ "columns": [
            { "name": "email", "type_oid": 1043, "value": real, "wire": encode_hex(real.as_bytes()) },
            { "name": "details", "type_oid": 3802, "value": { "email": real, "city": "London" },
              "wire": encode_hex(&jsonb) },
            { "name": "status", "type_oid": 1043, "value": "active", "wire": encode_hex(b"active") },
        ]});
        replacements.rewrite_value(&mut image, &mut 0);

        let wire = |index: usize| {
            let hex = image["columns"][index]["wire"].as_str().unwrap_or_default();
            String::from_utf8_lossy(&decode_hex(hex).unwrap_or_default()).into_owned()
        };
        assert_eq!(image["columns"][0]["value"], stand_in.as_str());
        assert_eq!(wire(0), stand_in);
        assert_eq!(image["columns"][1]["value"]["email"], stand_in.as_str());
        assert!(wire(1).starts_with('\u{1}') && wire(1).contains(&stand_in));
        assert!(!wire(1).contains(real) && wire(1).contains("London"));
        assert_eq!(wire(2), "active");
    }

    #[test]
    fn a_decryption_teaches_its_pairs() {
        let mut learned = Vec::new();
        assert_eq!(
            decrypted_text("Jane", &mut learned),
            stand_in_values::text("Jane")
        );
        assert_eq!(learned.len(), 1);

        let mut learned = Vec::new();
        let stand_in = decrypted_text(
            r#"{"auth_type":"HeaderKey","api_key":"sk_test_123"}"#,
            &mut learned,
        );
        let json: serde_json::Value = serde_json::from_str(&stand_in).unwrap_or_default();
        assert_eq!(json["auth_type"], "HeaderKey");
        assert_eq!(json["api_key"], stand_in_values::text("sk_test_123"));
        assert_eq!(learned.len(), 1);

        assert_ne!(decrypted_text("94105", &mut Vec::new()), "94105");
    }

    #[test]
    fn typed_json_replaces_only_the_fields_its_type_marks_secret() {
        #[derive(serde::Serialize, serde::Deserialize)]
        struct Details {
            name: Secret<String>,
            city: String,
            card_network: String,
        }
        let real = br#"{"name":"Jane Carter","city":"London","card_network":"Visa"}"#;
        let stand_in: serde_json::Value =
            serde_json::from_slice(&plaintext::typed::<Details>(real)).unwrap_or_default();
        assert_eq!(stand_in["name"], stand_in_values::text("Jane Carter"));
        assert_eq!(stand_in["city"], "London");
        assert_eq!(stand_in["card_network"], "Visa");
        // Bytes that are not `Details` fall back to the untyped rule.
        assert_eq!(
            plaintext::typed::<Details>(b"Jane"),
            plaintext::text(b"Jane")
        );
        assert_eq!(plaintext::key(&[1, 2, 3, 4]).len(), 4);
    }

    /// A recorded card event of one request, holding `number`.
    fn card_event(correlation_id: &str, number: &str) -> deja::BoundaryEvent {
        serde_json::from_value(serde_json::json!({
            "global_sequence": 1,
            "request_sequence": 1,
            "correlation_id": correlation_id,
            "timestamp_ns": 1,
            "boundary": "function",
            "trait_name": "cards::validate",
            "method_name": "card_last4",
            "call_file": "crates/router/src/core/payments/helpers.rs",
            "call_line": 1,
            "call_column": 1,
            "request": {},
            "args": { "number": number },
            "response": "5556",
            "result": "5556",
            "is_error": false,
            "duration_us": 1,
            "event_schema_version": 10,
            "provenance": "recorded",
            "recon": "lossless",
            "replay_strategy": "substitute",
            "kind": "function",
            "bucket_id": "root",
            "task_id": "root",
            "task_bucket": "root",
            "fork_seq": 0,
        }))
        .expect("a card event")
    }

    fn number_written(written: Written) -> Option<String> {
        match written {
            Written::Rewritten(event) => event
                .args
                .get("number")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned),
            Written::Unchanged | Written::Withheld => None,
        }
    }

    #[test]
    fn two_cards_in_one_request_keep_distinct_args() {
        let first = "4000056655665556";
        let second = "5105105105105100";
        let stand_in = |card: &str| stand_in_values::card_number(card).unwrap_or_default();
        register_pairs(
            "two-cards",
            vec![
                (Secret::new(first.to_owned()), stand_in(first)),
                (Secret::new(second.to_owned()), stand_in(second)),
            ],
        );
        let written_first = number_written(rewritten(&card_event("two-cards", first)));
        let written_second = number_written(rewritten(&card_event("two-cards", second)));
        assert_eq!(written_first, Some(stand_in(first)));
        assert_eq!(written_second, Some(stand_in(second)));
        assert_ne!(written_first, written_second);
    }

    #[test]
    fn a_spaced_card_in_a_body_leaves_no_real_digits() {
        let card = "4000056655665556";
        let stand_in = stand_in_values::card_number(card).unwrap_or_default();
        register_pairs("spaced-card", pairs_for(card, &stand_in));
        let mut event = card_event("spaced-card", card);
        event.method_name = "send_request".to_owned();
        event.trait_name = "router::services::api".to_owned();
        event.boundary = "http_outgoing".to_owned();
        event.args = deja::Payload::from(serde_json::json!({
            "body": deja::http::body(br#"{"card":{"number":"4000 0566 5566 5556"}}"#),
        }));
        let Written::Rewritten(rewritten) = rewritten(&event) else {
            panic!("the body holds the card");
        };
        let written = serde_json::to_string(&*rewritten).unwrap_or_default();
        for real in ["4000 0566 5566 5556", "0566 5566 5556", card] {
            assert!(!written.contains(real), "{real} in {written}");
        }
    }

    #[test]
    fn a_card_with_no_stand_in_is_withheld() {
        let before = withheld_count();
        let written = rewritten(&card_event("no-pairs", "4000056655665556"));
        assert!(matches!(written, Written::Withheld));
        assert!(withheld_count() > before);
    }

    #[test]
    fn a_stand_in_is_the_same_in_every_request() {
        let mask = "*** alloc::string::String ***";
        assert_eq!(stand_in_for("Jane", Some(mask)), stand_in_for("Jane", None));
        assert_eq!(stand_in_for("Jane", None), stand_in_values::text("Jane"));

        // A card number is told by its mask, or by its digits when the mask says nothing.
        let card = "4000056655665556";
        let card_stand_in = stand_in_values::card_number(card).unwrap_or_default();
        assert_eq!(stand_in_for(card, Some("400005**********")), card_stand_in);
        assert_eq!(stand_in_for(card, Some(mask)), card_stand_in);
        let diners = "30569309025904";
        assert_eq!(
            Some(stand_in_for(diners, Some(mask))),
            stand_in_values::card_number(diners)
        );
        // Sixteen digits that are not a card: masked as text, failing the Luhn check.
        let reference = "1234567890123456";
        assert_eq!(
            stand_in_for(reference, Some(mask)),
            stand_in_values::text(reference)
        );
    }
}
