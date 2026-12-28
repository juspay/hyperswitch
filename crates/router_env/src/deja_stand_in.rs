//! deja: what a recording holds in place of a secret.
//!
//! A secret is found by type, with no list of fields: a value is serialized once with
//! `hyperswitch_masking::serialize_secrets_with`, which hands over each secret with the type
//! name of its masking strategy. The walk only meets a secret when it is called on the concrete
//! type. Through a type-erased or wrapping serializer a secret is written as it is and nothing
//! would be found, so [`stand_in_place`] is generic and is never handed a `dyn` value.
//!
//! The stand-in is FF1 (NIST SP 800-38G, AES-256) under a key that exists only for the request
//! being recorded and is dropped when the request ends, so nobody can turn a stand-in back
//! afterwards. It is one-to-one within the request and keeps the value's shape: a digit stays a
//! digit, a letter a letter, case and punctuation stay. FF1 is not defined below a million
//! values; a value shorter than that gets a random stand-in, remembered for the request.
//!
//! Stand-ins are made only while recording. Replay carries recorded values and makes none.

use std::{
    collections::{BTreeSet, HashMap, HashSet, VecDeque},
    marker::PhantomData,
    sync::{Arc, LazyLock, LockResult, MutexGuard, PoisonError, RwLockReadGuard, RwLockWriteGuard},
};

use aes::Aes256;
use fpe::ff1::{BinaryNumeralString, FlexibleNumeralString, FF1};
use rand::{Rng, RngCore};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::Value;

/// A lock that never reports poison; skipping it would write a value as it is.
#[derive(Default)]
struct Mutex<T>(std::sync::Mutex<T>);

impl<T> Mutex<T> {
    fn new(value: T) -> Self {
        Self(std::sync::Mutex::new(value))
    }

    fn lock(&self) -> LockResult<MutexGuard<'_, T>> {
        Ok(self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// As [`Mutex`], for a lock with many readers.
#[derive(Default)]
struct RwLock<T>(std::sync::RwLock<T>);

impl<T> RwLock<T> {
    fn read(&self) -> LockResult<RwLockReadGuard<'_, T>> {
        Ok(self.0.read().unwrap_or_else(PoisonError::into_inner))
    }

    fn write(&self) -> LockResult<RwLockWriteGuard<'_, T>> {
        Ok(self.0.write().unwrap_or_else(PoisonError::into_inner))
    }
}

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
    /// The value did not serialize for the walk that finds its secrets.
    Masked,
    /// A statement's bound values did not line up with its debug form.
    Binds,
    /// Making the stand-ins panicked.
    Panicked,
}

/// What one recorded request replaces its secrets with.
pub struct RequestKey {
    digits: FF1<Aes256>,
    letters: FF1<Aes256>,
    hex_letters: FF1<Aes256>,
    bits: FF1<Aes256>,
    short: Mutex<Short>,
    known: Mutex<Known>,
}

/// Every secret the request has met so far, as it is, with its stand-in. A secret is met when
/// a recording point finds it by type or when code opens it (`peek`, `expose`). A plain copy
/// of a secret can only be made after it was opened, so by the time a copy reaches a
/// recording point the secret is in here.
#[derive(Default)]
struct Known {
    texts: HashMap<String, String>,
    bytes: HashMap<Vec<u8>, Vec<u8>>,
    /// Secret documents (JSON with no field types), by a hash of their content, each with its
    /// stand-in. That of a document a type read is real wherever a type has a place for it,
    /// and waits for the document to be opened as a secret.
    documents: HashMap<u64, Value>,
    /// The documents a type read (see [`parsed_document`]), by a hash of their content. They
    /// are not replaced whole: the swap replaces in them the secrets the type marks, and the
    /// parts no type has a place for.
    parsed: HashMap<u64, Parsed>,
    /// Texts the request's own type shows in the clear, kept in its secret documents too.
    plain: HashSet<String>,
    /// Every stand-in given out that is long enough to be looked for inside other text.
    given: HashSet<Vec<u8>>,
    /// Plain values built from secrets (see [`derived`]), each with the hole written in its
    /// place.
    holes: HashMap<String, String>,
    /// Why none of the request's records may be sent; the first reason is kept.
    withheld: Option<Withheld>,
    /// Bytes held above, kept under [`KNOWN_CAP`].
    size: usize,
}

/// A document a type read: whether code opened it as a secret, and the types that marked
/// nothing in it secret and are reported once it is opened.
#[derive(Default)]
struct Parsed {
    opened: bool,
    no_secret: Vec<&'static str>,
}

/// The most documents inside a parsed one that are tried with their stand-in in their place
/// (see [`closed_inside`]). Each try reads the whole document once.
const INSIDE_TRIES: usize = 64;

/// The most bytes one request's [`Known`] holds; past it the request is withheld.
const KNOWN_CAP: usize = 16 * 1024 * 1024;

impl Known {
    /// Whether `len` more bytes fit under [`KNOWN_CAP`]: counted if so, the request withheld if
    /// not.
    fn room(&mut self, len: usize) -> bool {
        match self.size.checked_add(len).filter(|size| *size <= KNOWN_CAP) {
            Some(size) => {
                self.size = size;
                true
            }
            None => {
                self.withheld.get_or_insert(Withheld::KnownCap);
                false
            }
        }
    }

    /// Whether `value` is a stand-in this request gave out. The recorder rebuilds each value
    /// it records to check that it reads back, and the rebuilt value holds stand-ins; code that
    /// opens those must not make them secrets, or the swap replaces them a second time.
    fn gave(&self, value: &[u8]) -> bool {
        value.len() >= MIN_KNOWN_INSIDE_LEN && self.given.contains(value)
    }

    /// Marks `document` parsed as `type_name`, which wrote it as `shape` and holds this many
    /// `secrets`, so it is no longer replaced whole: of `unread`, its stand-in, it keeps the
    /// parts no type has a place for. What that reports, if anything.
    fn parse(
        &mut self,
        document: &Value,
        shape: &Value,
        unread: &Value,
        type_name: &'static str,
        secrets: usize,
    ) -> Option<Report> {
        let hash = document_hash(document);
        let first = !self.parsed.contains_key(&hash);
        let met = self.documents.remove(&hash);
        let counted = met.is_some();
        // The first stand-in is kept, with what the types before this one put back.
        let mut stand_in = match (met, first) {
            (Some(met), _) => met,
            (None, true) => unread.clone(),
            (None, false) => document.clone(),
        };
        keep_named(&mut stand_in, document, shape);
        if stand_in != *document && (counted || self.room(stand_in.to_string().len())) {
            self.documents.insert(hash, stand_in);
        }
        let parsed = self.parsed.entry(hash).or_default();
        parsed.opened |= first && counted;
        match (secrets, parsed.opened) {
            (0, true) => Some(Report::NoSecretInside { type_name }),
            (0, false) => {
                if !parsed.no_secret.contains(&type_name) {
                    parsed.no_secret.push(type_name);
                }
                None
            }
            _ => None,
        }
    }

    /// Marks the parsed document of this `hash` opened as a secret. `None` when no type read
    /// it; what that reports otherwise.
    fn open_parsed(&mut self, hash: u64) -> Option<Vec<Report>> {
        let parsed = self.parsed.get_mut(&hash)?;
        parsed.opened = true;
        let no_secret = std::mem::take(&mut parsed.no_secret).into_iter();
        Some(
            no_secret
                .map(|type_name| Report::NoSecretInside { type_name })
                .collect(),
        )
    }

    fn remember_text(&mut self, real: &str, stand_in: &str) {
        if !self.texts.contains_key(real) && !self.room(real.len().saturating_add(stand_in.len())) {
            return;
        }
        if stand_in.len() >= MIN_KNOWN_INSIDE_LEN {
            self.given.insert(stand_in.as_bytes().to_vec());
        }
        self.texts.insert(real.to_owned(), stand_in.to_owned());
    }
}

/// The documents inside `document` that `T` reads something closed in: each is at a place
/// `typed` has for it, holds no secret, and `T` refuses `document` with the stand-in from
/// `unread` in its place. Each comes with its shape and that stand-in. The nearest are tried
/// first, up to [`INSIDE_TRIES`]; inside one `T` reads either way none is tried.
fn closed_inside<'a, T: DeserializeOwned>(
    document: &'a Value,
    typed: &'a Typed,
    unread: &'a Value,
) -> Vec<(&'a Value, &'a Value, &'a Value)> {
    let mut closed = Vec::new();
    let mut tries = 0_usize;
    let mut queue = VecDeque::from([(String::new(), document, &typed.shape, unread)]);
    while let Some((at, part, shape, stand_in)) = queue.pop_front() {
        let parts: Vec<(String, &Value, &Value, &Value)> = match (part, shape, stand_in) {
            (Value::Object(part), Value::Object(shape), Value::Object(stand_in)) => part
                .iter()
                .filter_map(|(name, part)| {
                    let name_at = name.replace('~', "~0").replace('/', "~1");
                    let (shape, stand_in) = (shape.get(name)?, stand_in.get(name)?);
                    Some((format!("{at}/{name_at}"), part, shape, stand_in))
                })
                .collect(),
            (Value::Array(part), Value::Array(shape), Value::Array(stand_in))
                if part.len() == shape.len() && shape.len() == stand_in.len() =>
            {
                let parts = part.iter().zip(shape).zip(stand_in).enumerate();
                parts
                    .map(|(index, ((part, shape), stand_in))| {
                        (format!("{at}/{index}"), part, shape, stand_in)
                    })
                    .collect()
            }
            _ => Vec::new(),
        };
        for (at, part, shape, stand_in) in parts {
            let is_document = part.is_object() || part.is_array();
            match (is_document, typed.holds_secret(shape)) {
                (false, _) => {}
                // Not decided itself; a document inside it can be.
                (true, true) => queue.push_back((at, part, shape, stand_in)),
                (true, false) if part == stand_in || tries >= INSIDE_TRIES => {}
                (true, false) => {
                    tries += 1;
                    let mut whole = document.clone();
                    let Some(place) = whole.pointer_mut(&at) else {
                        continue;
                    };
                    *place = stand_in.clone();
                    if as_replay(|| serde_json::from_value::<T>(whole)).is_err() {
                        closed.push((part, shape, stand_in));
                        queue.push_back((at, part, shape, stand_in));
                    }
                }
            }
        }
    }
    closed
}

/// Puts back in `stand_in`, a document's, the parts of `real` that `shape`, a type's form of
/// the document, has a place for.
fn keep_named(stand_in: &mut Value, real: &Value, shape: &Value) {
    match (stand_in, real, shape) {
        (Value::Object(stand_in), Value::Object(real), Value::Object(shape)) => {
            for (name, part) in stand_in.iter_mut() {
                if let (Some(real), Some(shape)) = (real.get(name), shape.get(name)) {
                    keep_named(part, real, shape);
                }
            }
        }
        (Value::Array(stand_in), Value::Array(real), Value::Array(shape))
            if stand_in.len() == real.len() && real.len() == shape.len() =>
        {
            for ((part, real), shape) in stand_in.iter_mut().zip(real).zip(shape) {
                keep_named(part, real, shape);
            }
        }
        (stand_in, real, _) => *stand_in = real.clone(),
    }
}

fn document_hash(document: &Value) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    document.to_string().hash(&mut hasher);
    hasher.finish()
}

/// The shortest secret that is remembered, and the shortest that is looked for inside longer
/// text. Shorter values match unrelated data by chance.
const MIN_KNOWN_LEN: usize = 3;
const MIN_KNOWN_INSIDE_LEN: usize = 6;

/// The length of the version in front of ciphertext (`v1:`), colon included: a `v`, one to
/// three digits and a colon, as `split_version_prefix` in `hyperswitch_domain_models` reads it.
fn version_prefix(bytes: &[u8]) -> Option<usize> {
    let digits = bytes
        .get(1..)?
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .count();
    (bytes.first() == Some(&b'v')
        && (1..=3).contains(&digits)
        && bytes.get(1 + digits) == Some(&b':'))
    .then_some(digits + 2)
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
            hex_letters: FF1::new(key, 6).ok()?,
            bits: FF1::new(key, 2).ok()?,
            short: Mutex::new(Short::default()),
            known: Mutex::new(Known::default()),
        })
    }

    /// A one-to-one replacement of `numerals` in base `radix` (6, 10, 26 or 256), keeping their
    /// count.
    fn permute(&self, numerals: &[u32], radix: u32) -> Vec<u32> {
        match numerals.len() {
            0 => Vec::new(),
            len if len < min_len(radix) => self.short(numerals, radix),
            len if radix == 256 || len <= BLOCK_LEN => self.ff1(numerals, radix, 0),
            _ => blocks(numerals, min_len(radix))
                .into_iter()
                .zip(1_u64..)
                .flat_map(|(block, index)| self.ff1(block, radix, index))
                .collect(),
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
            let ff1 = match radix {
                6 => &self.hex_letters,
                10 => &self.digits,
                _ => &self.letters,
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
        match Format::detect(value) {
            Format::Card {
                first,
                middle,
                last,
            } => self.card_number(first, middle, last),
            Format::Ciphertext { version, rest } => self.ciphertext(version, rest),
            Format::Digits => {
                // Replaced until it fails the check too: one-to-one among the values that fail.
                let word = |digits: &str| -> String {
                    self.word(&digits.chars().collect::<Vec<_>>())
                        .into_iter()
                        .collect()
                };
                until_luhn_fails(word(value), word)
            }
            Format::Ip(address) => self.ip(address).unwrap_or_else(|| self.words(value)),
            Format::Json(document) => self
                .json_text(value, document)
                .unwrap_or_else(|| self.words(value)),
            Format::Uuid | Format::Hex => self.hex_text(value),
            Format::Url { scheme, rest } => format!("{scheme}{}", self.words(rest)),
            Format::Date(date) => self.date(date).unwrap_or_else(|| self.words(value)),
            Format::Pem {
                head,
                body,
                bytes,
                tail,
            } => format!("{head}{}{tail}", self.pem_body(body, &bytes)),
            Format::Base64(decoded) => self.base64_text(&decoded),
            Format::Words => self.words(value),
        }
    }

    /// The stand-in for ciphertext from the key manager. The code reads the version to choose
    /// how to decrypt, so it is kept and the rest replaced.
    fn ciphertext(&self, version: &str, rest: &str) -> String {
        // The rest is base64 of the encrypted bytes; its stand-in is base64 of theirs, so it
        // still decodes.
        use base64::Engine;
        let engine = base64::engine::general_purpose::STANDARD;
        let rest = match engine.decode(rest) {
            Ok(encrypted) => engine.encode(self.bytes(&encrypted)),
            Err(_) => self.text(rest),
        };
        format!("{version}{rest}")
    }

    /// The stand-in for an address, which keeps being one: its bytes are replaced, not its
    /// digits.
    fn ip(&self, address: std::net::IpAddr) -> Option<String> {
        let octets: Vec<u32> = match address {
            std::net::IpAddr::V4(v4) => v4.octets().iter().map(|&b| u32::from(b)).collect(),
            std::net::IpAddr::V6(v6) => v6.octets().iter().map(|&b| u32::from(b)).collect(),
        };
        let replaced: Vec<u8> = self
            .permute(&octets, 256)
            .into_iter()
            .filter_map(|octet| u8::try_from(octet).ok())
            .collect();
        let stand_in = match (
            <[u8; 4]>::try_from(replaced.as_slice()),
            <[u8; 16]>::try_from(replaced.as_slice()),
        ) {
            (Ok(v4), _) => Some(std::net::IpAddr::from(v4)),
            (_, Ok(v6)) => Some(std::net::IpAddr::from(v6)),
            _ => None,
        };
        stand_in.map(|stand_in| stand_in.to_string())
    }

    /// `value` with each word replaced and everything between the words kept, whatever the
    /// value looks like as a whole. A text and the parts it is cut into at a character that is
    /// not of a word get, this way, stand-ins that agree.
    fn words(&self, value: &str) -> String {
        let mut out = String::with_capacity(value.len());
        let mut word = Vec::new();
        // A non-ASCII letter or digit becomes an ASCII one of its class, by code point.
        let ascii = |ch: char| match ch {
            ch if ch.is_ascii() => ch,
            ch if ch.is_alphabetic() => {
                let letter = char::from_digit(10 + u32::from(ch) % 26, 36).unwrap_or('a');
                if ch.is_uppercase() {
                    letter.to_ascii_uppercase()
                } else {
                    letter
                }
            }
            ch => char::from_digit(u32::from(ch) % 10, 10).unwrap_or('0'),
        };
        for ch in value.chars() {
            if ch.is_alphanumeric() {
                word.push(ascii(ch));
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
        self.word_among(real, 26)
    }

    /// [`Self::word`], with the letters replaced among the first `letters` of the alphabet.
    fn word_among(&self, real: &[char], letters: u32) -> Vec<char> {
        let mut chars: Vec<char> = real.iter().map(char::to_ascii_lowercase).collect();
        for (radix, first) in [(10_u32, '0'), (letters, 'a')] {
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

    /// The stand-in for the body of a PEM block: the base64 of as many other bytes, broken into
    /// lines where `body` is.
    fn pem_body(&self, body: &str, bytes: &[u8]) -> String {
        use base64::Engine;
        let encoded = base64::engine::general_purpose::STANDARD.encode(self.raw_bytes(bytes));
        let mut encoded = encoded.chars();
        body.chars()
            .map(|ch| {
                if ch.is_ascii_whitespace() {
                    ch
                } else {
                    encoded.next().unwrap_or('A')
                }
            })
            .collect()
    }

    /// The stand-in for a date: another day of the same year, written the same way. The day of
    /// the year is replaced by [`Self::short`] among that year's days, one-to-one.
    fn date(&self, real: time::Date) -> Option<String> {
        let days = u32::from(time::util::days_in_year(real.year()));
        let day = self.short(&[u32::from(real.ordinal()).saturating_sub(1)], days);
        let ordinal = u16::try_from(day.first()?.checked_add(1)?).ok()?;
        let date = time::Date::from_ordinal_date(real.year(), ordinal).ok()?;
        Some(format!(
            "{:04}-{:02}-{:02}",
            date.year(),
            u8::from(date.month()),
            date.day()
        ))
    }

    /// `value` with its hex digits replaced and all else kept: the digits among the digits, the
    /// letters among `a` to `f`, each in its case. One-to-one, as no digit becomes a letter.
    fn hex_text(&self, value: &str) -> String {
        let digits: Vec<char> = value.chars().filter(char::is_ascii_hexdigit).collect();
        let mut replaced = self.word_among(&digits, 6).into_iter();
        value
            .chars()
            .map(|ch| {
                if ch.is_ascii_hexdigit() {
                    replaced.next().unwrap_or('0')
                } else {
                    ch
                }
            })
            .collect()
    }

    /// The stand-in for a card number: 12 to 19 digits that pass the Luhn check. The first six
    /// and the last four digits are kept, as hyperswitch itself stores and shows them (the
    /// ISIN and the last four), so everything derived from them is the same on replay. The
    /// digits between are replaced, and replaced again until the whole fails the Luhn check.
    /// Every card hyperswitch accepts passes it, so a stand-in can never be a live card.
    fn card_number(&self, first: &str, middle: &str, last: &str) -> String {
        let replace = |middle: &str| -> String {
            let numerals: Vec<u32> = middle.bytes().map(|b| u32::from(b - b'0')).collect();
            let middle: String = self
                .permute(&numerals, 10)
                .iter()
                .filter_map(|&numeral| char::from_digit(numeral, 10))
                .collect();
            format!("{first}{middle}{last}")
        };
        until_luhn_fails(replace(middle), |stand_in: &str| {
            replace(
                stand_in
                    .get(first.len()..stand_in.len().saturating_sub(last.len()))
                    .unwrap_or_default(),
            )
        })
    }

    /// Text that is a JSON object or array is a secret document carried as text, and is learned
    /// like one (see [`Self::learn_document`]). A document is left to the swap, which finds it
    /// by its content, so `text` stands as it is spelt.
    fn json_text(&self, text: &str, document: Value) -> Option<String> {
        let mut stand_in = document.clone();
        self.secret(&mut stand_in);
        if stand_in == document {
            return Some(text.to_owned());
        }
        serde_json::to_string(&stand_in).ok()
    }

    /// The stand-in for text that is the base64 of readable text, `decoded`: the base64 of that
    /// text's stand-in. Decrypted values travel this way.
    fn base64_text(&self, decoded: &str) -> String {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.encode(self.text(decoded))
    }

    /// The stand-in for bytes: the same length, with no structure kept. Bytes that are
    /// readable text are replaced as text, so they stay readable.
    pub fn bytes(&self, value: &[u8]) -> Vec<u8> {
        // Ciphertext with its version in front, as in [`Self::text`], when the rest is not text.
        if let Some((version, rest)) = version_prefix(value)
            .and_then(|at| value.split_at_checked(at))
            .filter(|(_, rest)| !rest.is_empty() && std::str::from_utf8(rest).is_err())
        {
            return [version, self.bytes(rest).as_slice()].concat();
        }
        if let Some(text) = std::str::from_utf8(value).ok().filter(|text| {
            text.len() >= 3
                && text
                    .chars()
                    .all(|ch| !ch.is_control() || matches!(ch, '\n' | '\r' | '\t'))
        }) {
            return self.text(text).into_bytes();
        }
        self.raw_bytes(value)
    }

    /// A one-to-one replacement of `value` among the runs of bytes of its length.
    fn raw_bytes(&self, value: &[u8]) -> Vec<u8> {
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

    /// Replaces `value`, which is a secret, and remembers it, so that every copy of it in
    /// what the request records is replaced the same way: one text, one number or one run of
    /// bytes. A secret document is kept here and replaced by the swap (see
    /// [`Self::learn_document`]).
    fn secret(&self, value: &mut Value) {
        match value {
            Value::String(text) => {
                let stand_in = self.learn_text(text);
                // A short run of digits (an expiry, a CVC) is left for the swap. Stand-ins
                // that short can be the same as another secret of the request (a month's
                // stand-in, `40`, and the real year, `40`); replaced here, it would then be
                // replaced a second time by the swap.
                let short_digits =
                    text.len() < MIN_KNOWN_INSIDE_LEN && text.bytes().all(|b| b.is_ascii_digit());
                if !short_digits {
                    *text = stand_in;
                }
            }
            Value::Array(items) => match as_bytes(items) {
                Some(bytes) => {
                    *items = self
                        .learn_bytes(&bytes)
                        .into_iter()
                        .map(Value::from)
                        .collect();
                }
                None => self.learn_document(&Value::Array(items.clone())),
            },
            // A number that is itself the secret, not one inside a secret document.
            Value::Number(number) => *number = self.number(number),
            document @ Value::Object(_) => self.learn_document(document),
            Value::Bool(_) | Value::Null => {}
        }
    }

    /// Remembers a secret document with its stand-in; the first stand-in is kept. A document
    /// a type read keeps the one its parse left (see [`parsed_document`]).
    fn learn_document(&self, document: &Value) {
        let hash = document_hash(document);
        let parsed = self.known.lock().ok().and_then(|mut known| {
            let parsed = known.open_parsed(hash);
            (parsed.is_some() || known.documents.contains_key(&hash)).then_some(parsed)
        });
        if let Some(reports) = parsed {
            reports.into_iter().flatten().for_each(Report::log);
            return;
        }
        // Built before the lock is taken: a leaf's stand-in can take it.
        let mut stand_in = document.clone();
        self.document_leaves(&mut stand_in);
        let len = stand_in.to_string().len();
        if let Ok(mut known) = self.known.lock() {
            if known.room(len) {
                known.documents.entry(hash).or_insert(stand_in);
            }
        }
    }

    /// Replaces every text in a secret document's stand-in, keeping numbers and the rest.
    fn document_leaves(&self, value: &mut Value) {
        match value {
            Value::String(text) => *text = self.document_text_leaf(text),
            Value::Array(items) => items.iter_mut().for_each(|item| self.document_leaves(item)),
            Value::Object(fields) => fields
                .values_mut()
                .for_each(|field| self.document_leaves(field)),
            Value::Number(_) | Value::Bool(_) | Value::Null => {}
        }
    }

    /// The stand-in of a text in a secret document, by [`Self::learn_text`]'s rule, not
    /// remembered: a word in a document is not a secret wherever else it appears. A document
    /// carried as text is met as one and written with its own texts replaced: the swap does
    /// not look inside a stand-in.
    fn document_text_leaf(&self, real: &str) -> String {
        let known = self.known.lock().ok().and_then(|known| {
            if known.gave(real.as_bytes()) {
                Some(real.to_owned())
            } else {
                let kept = || known.plain.get(real).cloned();
                known.texts.get(real).cloned().or_else(kept)
            }
        });
        if let Some(stand_in) = known {
            return stand_in;
        }
        if real.len() < MIN_KNOWN_LEN && !real.bytes().all(|b| b.is_ascii_digit()) {
            return real.to_owned();
        }
        match Format::json(real) {
            Some(Format::Json(mut inside)) => {
                self.secret(&mut inside);
                self.document_leaves(&mut inside);
                inside.to_string()
            }
            _ => self.text(real),
        }
    }
}

/// Whether `value` is digits the length of a card number.
fn is_card_length(value: &str) -> bool {
    (12..=19).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_digit())
}

/// What a text is, which decides the stand-in it gets.
enum Format<'a> {
    /// A card number: 12 to 19 digits that pass the Luhn check.
    Card {
        first: &'a str,
        middle: &'a str,
        last: &'a str,
    },
    /// Ciphertext from the key manager: text with a version in front (`v1:`).
    Ciphertext { version: &'a str, rest: &'a str },
    /// Digits the length of a card number that fail the Luhn check, as a card's stand-in does.
    Digits,
    /// An IP address.
    Ip(std::net::IpAddr),
    /// A JSON object or array.
    Json(Value),
    /// A UUID: hex digits in groups of 8, 4, 4, 4 and 12, joined by hyphens.
    Uuid,
    /// Hex digits only: an even count of 16 or more, not all of them decimal.
    Hex,
    /// A URL: `http://` or `https://`, which is kept, and the rest.
    Url { scheme: &'a str, rest: &'a str },
    /// A calendar date written `YYYY-MM-DD`.
    Date(time::Date),
    /// A PEM block: its `-----BEGIN X-----` line, its base64 body, what that decodes to, and
    /// its `-----END X-----` line.
    Pem {
        head: &'a str,
        body: &'a str,
        bytes: Vec<u8>,
        tail: &'a str,
    },
    /// The base64 of this readable text.
    Base64(String),
    /// Anything else, replaced word by word.
    Words,
}

/// What a text looks like when it may be a secret, as a report names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Sensitive {
    Card,
    Ciphertext,
    Hex,
    Pem,
    Base64,
}

impl Sensitive {
    fn as_str(self) -> &'static str {
        match self {
            Self::Card => "card",
            Self::Ciphertext => "ciphertext",
            Self::Hex => "hex",
            Self::Pem => "pem",
            Self::Base64 => "base64",
        }
    }
}

/// The shortest text read from base64 that is reported: a short plain word can pass for one.
const MIN_REPORTED_BASE64_LEN: usize = 12;

impl<'a> Format<'a> {
    /// What a text of this format may be when it is a secret. `None` for the formats plain
    /// data has: words, dates, URLs, ids, addresses.
    fn sensitive(&self) -> Option<Sensitive> {
        match self {
            Self::Card { .. } => Some(Sensitive::Card),
            Self::Ciphertext { .. } => Some(Sensitive::Ciphertext),
            Self::Hex => Some(Sensitive::Hex),
            Self::Pem { .. } => Some(Sensitive::Pem),
            Self::Base64(decoded) => {
                (decoded.len() >= MIN_REPORTED_BASE64_LEN).then_some(Sensitive::Base64)
            }
            Self::Digits
            | Self::Ip(_)
            | Self::Json(_)
            | Self::Uuid
            | Self::Url { .. }
            | Self::Date(_)
            | Self::Words => None,
        }
    }

    /// What `value` is: the first of these, in this order, that it is.
    fn detect(value: &'a str) -> Self {
        Self::card(value)
            .or_else(|| Self::ciphertext(value))
            .or_else(|| is_card_length(value).then_some(Self::Digits))
            .or_else(|| value.parse().ok().map(Self::Ip))
            .or_else(|| Self::json(value))
            .or_else(|| Self::uuid(value))
            .or_else(|| Self::hex(value))
            .or_else(|| Self::url(value))
            .or_else(|| Self::date(value))
            .or_else(|| Self::pem(value))
            .or_else(|| Self::base64(value))
            .unwrap_or(Self::Words)
    }

    fn card(value: &'a str) -> Option<Self> {
        if !(is_card_length(value) && passes_luhn(value)) {
            return None;
        }
        let (first, rest) = value.split_at_checked(6)?;
        let (middle, last) = rest.split_at_checked(rest.len().checked_sub(4)?)?;
        Some(Self::Card {
            first,
            middle,
            last,
        })
    }

    fn ciphertext(value: &'a str) -> Option<Self> {
        version_prefix(value.as_bytes())
            .and_then(|at| value.split_at_checked(at))
            .filter(|(_, rest)| !rest.is_empty())
            .map(|(version, rest)| Self::Ciphertext { version, rest })
    }

    fn json(value: &str) -> Option<Self> {
        let trimmed = value.trim_start();
        if !(trimmed.starts_with('{') || trimmed.starts_with('[')) {
            return None;
        }
        serde_json::from_str(value).ok().map(Self::Json)
    }

    fn uuid(value: &str) -> Option<Self> {
        let shaped = value.len() == 36
            && value.bytes().enumerate().all(|(at, byte)| match at {
                8 | 13 | 18 | 23 => byte == b'-',
                _ => byte.is_ascii_hexdigit(),
            });
        shaped.then_some(Self::Uuid)
    }

    fn hex(value: &str) -> Option<Self> {
        let shaped = value.len() >= 16
            && value.len().is_multiple_of(2)
            && value.bytes().all(|byte| byte.is_ascii_hexdigit())
            && !value.bytes().all(|byte| byte.is_ascii_digit());
        shaped.then_some(Self::Hex)
    }

    fn url(value: &'a str) -> Option<Self> {
        ["https://", "http://"].into_iter().find_map(|scheme| {
            let rest = value.strip_prefix(scheme)?;
            Some(Self::Url { scheme, rest })
        })
    }

    fn date(value: &str) -> Option<Self> {
        let shaped = value.len() == 10
            && value.bytes().enumerate().all(|(at, byte)| match at {
                4 | 7 => byte == b'-',
                _ => byte.is_ascii_digit(),
            });
        if !shaped {
            return None;
        }
        let year = value.get(..4)?.parse().ok()?;
        let month = time::Month::try_from(value.get(5..7)?.parse::<u8>().ok()?).ok()?;
        let day = value.get(8..)?.parse().ok()?;
        time::Date::from_calendar_date(year, month, day)
            .ok()
            .map(Self::Date)
    }

    fn pem(value: &'a str) -> Option<Self> {
        use base64::Engine;
        let (head, rest) = value.split_at_checked(value.find('\n')?.checked_add(1)?)?;
        let (body, tail) = rest.split_at_checked(rest.rfind("-----END ")?)?;
        let label = |line: &'a str, opening: &str| {
            line.trim_end()
                .strip_prefix(opening)?
                .strip_suffix("-----")
                .filter(|label| !label.is_empty())
        };
        let opened = label(head, "-----BEGIN ")?;
        if label(tail, "-----END ") != Some(opened) {
            return None;
        }
        let encoded: String = body
            .chars()
            .filter(|ch| !ch.is_ascii_whitespace())
            .collect();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .ok()
            .filter(|bytes| !bytes.is_empty())?;
        Some(Self::Pem {
            head,
            body,
            bytes,
            tail,
        })
    }

    fn base64(value: &str) -> Option<Self> {
        use base64::Engine;
        // At any length: the key manager is sent each value as base64, a three-letter name
        // included, and replay sends the base64 of that name's stand-in.
        if value.len() < 4 || !value.len().is_multiple_of(4) {
            return None;
        }
        // Digits alone are a number (a CVC, a year), whatever they decode to.
        if value.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let engine = base64::engine::general_purpose::STANDARD;
        let decoded = String::from_utf8(engine.decode(value).ok()?).ok()?;
        let readable = !decoded.is_empty()
            && decoded
                .chars()
                .all(|ch| !ch.is_control() || matches!(ch, '\n' | '\r' | '\t'));
        readable.then_some(Self::Base64(decoded))
    }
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

/// The fewest numerals of `radix` FF1 accepts: 6 digits, 5 letters, 8 hex letters, 3 bytes.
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

/// The most times [`until_luhn_fails`] asks for another stand-in.
const LUHN_TRIES: usize = 64;

/// `first`, or what `next` makes of it again and again, once it fails the Luhn check. After
/// [`LUHN_TRIES`] its last digit is moved one along, which always fails.
fn until_luhn_fails(first: String, mut next: impl FnMut(&str) -> String) -> String {
    let mut digits = first;
    for _ in 0..LUHN_TRIES {
        if !passes_luhn(&digits) {
            return digits;
        }
        digits = next(&digits);
    }
    if passes_luhn(&digits) {
        if let Some(last) = digits.pop().and_then(|digit| digit.to_digit(10)) {
            digits.extend(char::from_digit((last + 1) % 10, 10));
        }
    }
    digits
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
/// How many requests hold a key. Read by the seam before anything else, so opening a secret
/// costs one atomic load when nothing is being recorded.
static HELD: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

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
            HELD.store(keys.len(), std::sync::atomic::Ordering::Relaxed);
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
                    HELD.store(keys.len(), std::sync::atomic::Ordering::Relaxed);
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

/// Called by the seam (`common_utils::secret`) each time code opens a secret. While the
/// request that opened it is being recorded, the secret is remembered with its stand-in.
/// `strategy` is the type name of the secret's masking strategy, which says what kind of secret
/// it is: a strategy with a stand-in of its own gets that one.
pub fn opened(value: &dyn std::any::Any, strategy: &'static str) {
    // No request is being recorded: nothing to do, and nothing to pay.
    if HELD.load(std::sync::atomic::Ordering::Relaxed) == 0 || !is_recording() {
        return;
    }
    contained(
        || (),
        || {
            if let Some(key) = request_key() {
                let text = opened_text(value);
                if text.is_some_and(|text| key.by_strategy(text, strategy).is_some()) {
                    return;
                }
                key.learn(value);
            }
        },
    )
}

/// An opened secret that is text.
fn opened_text(value: &dyn std::any::Any) -> Option<&str> {
    opened_as::<String>(value).map(String::as_str)
}

/// `value` as a `T`, whether it opened as one or as an optional one.
fn opened_as<T: 'static>(value: &dyn std::any::Any) -> Option<&T> {
    value
        .downcast_ref::<T>()
        .or_else(|| value.downcast_ref::<Option<T>>()?.as_ref())
}

/// A secret that code opened, by what is remembered of it.
enum Opened<'a> {
    Text(&'a str),
    Bytes(&'a [u8]),
    Document(&'a Value),
}

impl<'a> Opened<'a> {
    /// `value` as a secret that is remembered; `None` for any other value.
    fn of(value: &'a dyn std::any::Any) -> Option<Self> {
        let json = |json: &'a Value| match json {
            Value::String(text) => Some(Self::Text(text)),
            Value::Object(_) | Value::Array(_) => Some(Self::Document(json)),
            Value::Number(_) | Value::Bool(_) | Value::Null => None,
        };
        opened_as::<String>(value)
            .map(|text| Self::Text(text))
            .or_else(|| opened_as::<Vec<u8>>(value).map(|bytes| Self::Bytes(bytes)))
            .or_else(|| opened_as::<Value>(value).and_then(json))
    }
}

/// Called by the crypto seam (`common_utils::crypto`) with what an algorithm computed from a
/// secret: a signature, a digest, a ciphertext. While the request is being recorded it is
/// remembered as a secret of its own, in the forms code writes bytes in.
pub fn computed(output: &[u8]) {
    if HELD.load(std::sync::atomic::Ordering::Relaxed) == 0 || !is_recording() {
        return;
    }
    contained(
        || (),
        || {
            if let Some(key) = request_key() {
                key.learn_computed(output);
            }
        },
    )
}

/// Called by the crypto seam with text an algorithm computed, or was given, that code cuts into
/// parts at `separator` and writes part by part: a JWE or a JWS, whose parts are joined by `.`
/// and are also sent as fields of their own. Each part is remembered as a secret of its own,
/// and the whole as those parts joined, so that the whole and its parts are replaced alike
/// wherever the request recorded them.
pub fn computed_parts(text: &[u8], separator: char) {
    if HELD.load(std::sync::atomic::Ordering::Relaxed) == 0 || !is_recording() {
        return;
    }
    contained(
        || (),
        || {
            if let (Some(key), Ok(text)) = (request_key(), std::str::from_utf8(text)) {
                key.learn_parts(text, separator);
            }
        },
    )
}

/// The stand-in for the secrets of one masking strategy: `real` is the secret, and `ordinary`
/// gives the stand-in a text gets when nothing is known about it. What comes back must still
/// be a value of the type the strategy belongs to, so that code reading a recording's value
/// through that type (replay does) reads it as it read the real one.
pub type StrategyStandIn = fn(real: &str, ordinary: &dyn Fn(&str) -> String) -> String;

/// The stand-in of each masking strategy that has one, by the strategy's type name.
static STRATEGIES: LazyLock<RwLock<HashMap<&'static str, StrategyStandIn>>> =
    LazyLock::new(Default::default);

/// Gives the text secrets of masking strategy `S` the stand-in `stand_in`. Called once per
/// strategy, where the strategy is defined, before anything is recorded.
pub fn stand_in_for_strategy<S>(stand_in: StrategyStandIn)
where
    S: hyperswitch_masking::Strategy<String> + 'static,
{
    if let Ok(mut rules) = STRATEGIES.write() {
        rules.entry(std::any::type_name::<S>()).or_insert(stand_in);
    }
}

/// Starts the mark [`Typed`] writes in place of a secret. Drawn once per process and never
/// recorded, so no value a request carries passes for a mark.
static MARK: LazyLock<String> = LazyLock::new(|| {
    let mut rng = rand::rngs::OsRng;
    format!(
        "deja-secret-{:016x}{:016x}-",
        rng.next_u64(),
        rng.next_u64()
    )
});

/// A secret a typed value holds: the type name of its masking strategy, and its real value.
#[derive(Clone)]
struct Met {
    strategy: &'static str,
    real: Value,
}

/// Where a typed value holds its secrets: `shape` is the value serialized with a mark in place
/// of each secret, and a mark ends with the secret's place in `secrets`.
#[derive(Clone)]
struct Typed {
    shape: Value,
    secrets: Vec<Met>,
}

impl Typed {
    /// The secrets of `value`, found by one walk of its type.
    fn of<T: Serialize + ?Sized>(value: &T) -> Result<Self, CaptureError> {
        let mut secrets = Vec::new();
        let shape = walk(value, |strategy, real| {
            let mark = format!("{}{}", *MARK, secrets.len());
            secrets.push(Met { strategy, real });
            Value::String(mark)
        })?;
        Ok(Self { shape, secrets })
    }

    /// The secret that `shape`, a part of this value's shape, is the mark of.
    fn secret_at(&self, shape: &Value) -> Option<&Met> {
        let at = shape.as_str()?.strip_prefix(MARK.as_str())?;
        self.secrets.get(at.parse::<usize>().ok()?)
    }

    /// Whether `shape`, a part of this value's shape, holds a secret at any depth.
    fn holds_secret(&self, shape: &Value) -> bool {
        match shape {
            Value::String(_) => self.secret_at(shape).is_some(),
            Value::Array(items) => items.iter().any(|item| self.holds_secret(item)),
            Value::Object(fields) => fields.values().any(|field| self.holds_secret(field)),
            Value::Number(_) | Value::Bool(_) | Value::Null => false,
        }
    }
}

/// `value` serialized, with what `write` gives in place of each secret. `write` is handed the
/// type name of the secret's masking strategy and the secret's real value.
fn walk<T: Serialize + ?Sized>(
    value: &T,
    mut write: impl FnMut(&'static str, Value) -> Value,
) -> Result<Value, CaptureError> {
    hyperswitch_masking::serialize_secrets_with(value, |secret| {
        Ok(write(secret.strategy(), secret.peek_value()?))
    })
    .map_err(|_| CaptureError::Masked)
}

/// What a hole starts and ends with. Between them: the closure's name, `:`, and its inputs as
/// base64 (URL-safe, unpadded) of a JSON array of texts.
pub const HOLE_OPEN: &str = "<<hole:";
const HOLE_CLOSE: &str = ">>";

/// The shortest built value that gets a hole. Shorter ones are too likely to be an unrelated
/// value that happens to be equal.
const MIN_HOLE_LEN: usize = 4;

/// The holes of requests being replayed, by request.
static REPLAY_HOLES: LazyLock<RwLock<HashMap<String, HashMap<String, String>>>> =
    LazyLock::new(Default::default);

/// The hole for what `closure` builds from `inputs`: its name and inputs, and nothing of its
/// output. `inputs` are as a recording holds them (stand-ins), so a hole holds nothing real,
/// and replay, which runs on those same stand-ins, writes the identical hole.
pub fn hole(closure: &str, inputs: &[&str]) -> String {
    use base64::Engine;
    let inputs = serde_json::to_vec(inputs).unwrap_or_default();
    let inputs = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(inputs);
    format!("{HOLE_OPEN}{closure}:{inputs}{HOLE_CLOSE}")
}

/// One input of a closure: a secret, or plain text joined with one.
#[derive(Debug, Clone, Copy)]
pub enum Part<'a> {
    /// A secret: a hole holds its stand-in.
    Secret(&'a str),
    /// Text no type calls a secret: a hole holds it as it is, and it is never learned.
    Plain(&'a str),
}

impl<'a> Part<'a> {
    fn text(self) -> &'a str {
        match self {
            Self::Secret(text) | Self::Plain(text) => text,
        }
    }
}

/// Called by the seam (`common_utils::secret::derive`) with a plain value `closure` built
/// from `inputs`, of which at least one is a secret.
///
/// The output is not recorded. While recording, every copy of it in what the request records
/// is replaced by a hole that says how to build it. While replaying, the same closure runs on
/// the stand-ins and every copy of what it built is written as that same hole, so the two
/// sides are compared on the closure and its inputs.
pub fn derived(closure: &str, inputs: &[Part<'_>], output: &str) {
    if output.len() < MIN_HOLE_LEN || !output.bytes().any(|b| b.is_ascii_alphanumeric()) {
        return;
    }
    contained(
        || (),
        || match mode() {
            Some(Mode::Recording) => {
                if HELD.load(std::sync::atomic::Ordering::Relaxed) == 0 {
                    return;
                }
                if let Some(key) = request_key() {
                    key.derived(closure, inputs, output);
                }
            }
            Some(Mode::Replaying) => {
                let Some(correlation_id) = deja::current_correlation_id() else {
                    return;
                };
                let inputs: Vec<&str> = inputs.iter().map(|input| input.text()).collect();
                let hole = hole(closure, &inputs);
                if let Ok(mut holes) = REPLAY_HOLES.write() {
                    holes
                        .entry(correlation_id)
                        .or_default()
                        .insert(output.to_owned(), hole);
                }
            }
            None => {}
        },
    )
}

impl RequestKey {
    /// Remembers `output`, built by `closure` from `inputs`, with its hole. See [`derived`].
    fn derived(&self, closure: &str, inputs: &[Part<'_>], output: &str) {
        // The recorder reads back what it recorded; a closure run on stand-ins then is not the
        // request's own work.
        let handed_back = self.known.lock().is_ok_and(|known| {
            inputs
                .iter()
                .any(|input| matches!(input, Part::Secret(text) if known.gave(text.as_bytes())))
        });
        if handed_back {
            return;
        }
        let stood_in: Vec<String> = inputs
            .iter()
            .map(|input| match input {
                Part::Secret(text) => self.learn_text(text),
                Part::Plain(text) => (*text).to_owned(),
            })
            .collect();
        let stood_in: Vec<&str> = stood_in.iter().map(String::as_str).collect();
        let hole = hole(closure, &stood_in);
        if let Ok(mut known) = self.known.lock() {
            if known.room(output.len().saturating_add(hole.len())) {
                known.holes.insert(output.to_owned(), hole);
            }
        };
    }
}

impl Known {
    /// The hole of each built value that was also learned, by the stand-in it got: a copy
    /// captured by its type holds that stand-in, which replay never builds. Short digits are
    /// left out, as a capture leaves those for the swap (see [`RequestKey::secret`]).
    fn holes_by_stand_in(&self) -> HashMap<String, String> {
        self.holes
            .iter()
            .filter(|(built, _)| {
                built.len() >= MIN_KNOWN_INSIDE_LEN || !built.bytes().all(|b| b.is_ascii_digit())
            })
            .filter_map(|(built, hole)| Some((self.texts.get(built)?.clone(), hole.clone())))
            .collect()
    }
}

/// Writes the holes of the request being replayed into `value`, what a call of that request
/// was observed to pass. The mirror of [`Swap::holes`].
pub fn replay_holes(correlation_id: &str, value: &mut Value) {
    if let Ok(holes) = REPLAY_HOLES.read() {
        if let Some(holes) = holes.get(correlation_id) {
            fill_holes(holes, value);
        }
    }
}

/// Replaces every copy of a built value in `value` by its hole: a text that is one, a longer
/// text that contains one standing on its own, and bytes that are such text.
fn fill_holes(holes: &HashMap<String, String>, value: &mut Value) {
    if holes.is_empty() {
        return;
    }
    match value {
        Value::String(text) => {
            if let Some(filled) = fill_holes_in_text(holes, text) {
                *text = filled;
            }
        }
        Value::Array(items) => match as_bytes(items) {
            Some(bytes) => {
                let filled = std::str::from_utf8(&bytes)
                    .ok()
                    .and_then(|text| fill_holes_in_text(holes, text));
                if let Some(filled) = filled {
                    *items = filled.into_bytes().into_iter().map(Value::from).collect();
                }
            }
            None => items.iter_mut().for_each(|item| fill_holes(holes, item)),
        },
        Value::Object(fields) => fields
            .values_mut()
            .for_each(|field| fill_holes(holes, field)),
        Value::Number(_) | Value::Bool(_) | Value::Null => {}
    }
}

fn fill_holes_in_text(holes: &HashMap<String, String>, text: &str) -> Option<String> {
    if let Some(hole) = holes.get(text) {
        return Some(hole.clone());
    }
    // Longest first, as in the swap.
    let mut inside: Vec<(&String, &String)> = holes
        .iter()
        .filter(|(built, _)| built.len() >= MIN_KNOWN_INSIDE_LEN && built.len() < text.len())
        .collect();
    inside.sort_by(|(a, _), (b, _)| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    let mut filled: Option<String> = None;
    for (built, hole) in inside {
        let current = filled.as_deref().unwrap_or(text);
        if !current.contains(built.as_str()) {
            continue;
        }
        let mut out = String::with_capacity(current.len());
        let mut rest = current;
        while let Some(at) = rest.find(built.as_str()) {
            let (before, after) = rest.split_at(at);
            let after = after.get(built.len()..).unwrap_or_default();
            out.push_str(before);
            // What stands before it is what has been written so far, not only what is left:
            // a card number that is its own first digits twice holds no copy standing alone.
            let alone = !out.chars().next_back().is_some_and(char::is_alphanumeric)
                && !after.chars().next().is_some_and(char::is_alphanumeric);
            out.push_str(if alone { hole } else { built });
            rest = after;
        }
        out.push_str(rest);
        if out != current {
            filled = Some(out);
        }
    }
    filled
}

/// `text` with every hole in it replaced by what `build` gives for the hole's closure and
/// inputs, or `None` when it holds none that `build` knows. Replay uses it on the recorded
/// answers before any of them is handed to the application: there the inputs are the
/// stand-ins the application runs on, so the closure builds what the application would.
pub fn resolve_holes(
    text: &str,
    build: &dyn Fn(&str, &[String]) -> Option<String>,
) -> Option<String> {
    use base64::Engine;
    if !text.contains(HOLE_OPEN) {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    let mut changed = false;
    let mut rest = text;
    while let Some(at) = rest.find(HOLE_OPEN) {
        let (before, from) = rest.split_at(at);
        out.push_str(before);
        let body = from.get(HOLE_OPEN.len()..).unwrap_or_default();
        let resolved = body.find(HOLE_CLOSE).and_then(|end| {
            let (inner, after) = body.split_at(end);
            let (closure, inputs) = inner.split_once(':')?;
            let inputs = base64::engine::general_purpose::URL_SAFE_NO_PAD
                .decode(inputs)
                .ok()?;
            let inputs: Vec<String> = serde_json::from_slice(&inputs).ok()?;
            let built = build(closure, &inputs)?;
            Some((built, after.get(HOLE_CLOSE.len()..).unwrap_or_default()))
        });
        match resolved {
            Some((built, after)) => {
                out.push_str(&built);
                changed = true;
                rest = after;
            }
            None => {
                out.push_str(HOLE_OPEN);
                rest = body;
            }
        }
    }
    out.push_str(rest);
    changed.then_some(out)
}

/// What this process does with a recording.
enum Mode {
    Recording,
    Replaying,
}

/// `None` when this process neither records nor replays.
fn mode() -> Option<Mode> {
    deja::installed_runtime_hook().map(|hook| {
        if hook.is_replay() {
            Mode::Replaying
        } else {
            Mode::Recording
        }
    })
}

thread_local! {
    /// Set on a thread while it reads a stand-in the way replay will (see [`as_replay`]).
    static AS_REPLAY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Puts [`AS_REPLAY`] back when dropped, by return or by unwinding.
struct AsReplay(bool);

impl Drop for AsReplay {
    fn drop(&mut self) {
        AS_REPLAY.set(self.0);
    }
}

/// `read`, run the way replay runs it: a type that takes a stand-in only on replay (a card
/// number that fails the Luhn check) takes it here too.
fn as_replay<T>(read: impl FnOnce() -> T) -> T {
    let _restore = AsReplay(AS_REPLAY.replace(true));
    read()
}

/// Whether this process is replaying a recording, or this thread reads a stand-in as replay
/// will.
pub fn is_replaying() -> bool {
    AS_REPLAY.get() || matches!(mode(), Some(Mode::Replaying))
}

/// The recorded form of a header value that is marked masked: as it is. A header is masked
/// freely (a version, a flow name), so the mark does not say it holds a secret. The secrets in
/// it (`Bearer <key>`) are known from where they were opened, and are replaced when the request
/// ends like every other copy.
pub fn header_stand_in(value: &str) -> String {
    value.to_owned()
}

/// Called where JSON becomes a type (`ValueExt::parse_value`) with the `document` read and
/// what it was read as. While the request is recorded, the secrets `typed` marks are learned
/// and the swap replaces those in `document`, not all of it: a tag or a name the type reads
/// stays. A document no type reads is replaced whole, and so is a part of `document` no type
/// has a place for. A document inside it is decided the same way where the type refuses its
/// stand-in. A request whose document no longer parses with those replaced is withheld.
pub fn parsed_document<T: Serialize + DeserializeOwned>(document: &Value, typed: &T) {
    if HELD.load(std::sync::atomic::Ordering::Relaxed) == 0 || !is_recording() {
        return;
    }
    contained(|| (), || parsed_in_request(document, typed))
}

/// [`parsed_document`] for the request this is called in.
fn parsed_in_request<T: Serialize + DeserializeOwned>(document: &Value, typed: &T) {
    let Some(key) = request_key() else {
        return;
    };
    let reports = key.parsed_document(document, typed);
    let unparsed = |report: &Report| matches!(report, Report::StandInUnparsed { .. });
    if reports.iter().any(unparsed) {
        withhold(
            &deja::current_correlation_id().unwrap_or_default(),
            Withheld::StandInUnparsed,
        );
    }
    reports.into_iter().for_each(Report::log);
}

/// What a parsed document shows about its type, which can be wrong either way: a plain field
/// that holds a secret, or a secret no type marks. It names a type, a place and a format,
/// never a value.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Report {
    /// A text the type does not mark secret stays real and looks sensitive. `position` is its
    /// JSON pointer, with `*` for a place in a list.
    LeftReal {
        type_name: &'static str,
        position: String,
        format: Sensitive,
    },
    /// The document does not parse with its secrets replaced, so replay could not read it.
    StandInUnparsed { type_name: &'static str },
    /// The document was opened as a secret and the type marks nothing in it secret.
    NoSecretInside { type_name: &'static str },
}

/// The most distinct reports one process logs.
const REPORTED_CAP: usize = 1024;

/// The reports this process has logged.
static REPORTED: LazyLock<Mutex<HashSet<Report>>> = LazyLock::new(Default::default);

impl Report {
    /// Whether this is new to `reported`, which then holds it. Never once that is full.
    fn is_first(&self, reported: &mut HashSet<Self>) -> bool {
        reported.len() < REPORTED_CAP && reported.insert(self.clone())
    }

    /// Logs this, the first time the process makes it.
    fn log(self) {
        let first = REPORTED
            .lock()
            .is_ok_and(|mut reported| self.is_first(&mut reported));
        match self {
            _ if !first => {}
            Self::LeftReal {
                type_name,
                position,
                format,
            } => tracing::warn!(
                deja_report = "left_real",
                type_name,
                position,
                format = format.as_str(),
                "deja: a parsed document keeps a text that looks sensitive"
            ),
            Self::StandInUnparsed { type_name } => tracing::warn!(
                deja_report = "stand_in_unparsed",
                type_name,
                "deja: a document does not parse with its secrets replaced"
            ),
            Self::NoSecretInside { type_name } => tracing::warn!(
                deja_report = "no_secret_inside",
                type_name,
                "deja: the type a secret document is read as marks nothing in it secret"
            ),
        }
    }
}

/// A [`Report::LeftReal`] for each text of `real`, a parsed document, that `swept`, its
/// recorded form, keeps and that looks sensitive: one for each position.
fn left_real(type_name: &'static str, real: &Value, swept: &Value) -> Vec<Report> {
    let mut found = BTreeSet::new();
    left_real_at(real, swept, "", &mut found);
    let report = |(position, format)| Report::LeftReal {
        type_name,
        position,
        format,
    };
    found.into_iter().map(report).collect()
}

fn left_real_at(real: &Value, swept: &Value, at: &str, found: &mut BTreeSet<(String, Sensitive)>) {
    match (real, swept) {
        (Value::String(real), Value::String(swept)) if real == swept => {
            if let Some(format) = Format::detect(real).sensitive() {
                found.insert((at.to_owned(), format));
            }
        }
        (Value::Array(real), Value::Array(swept)) => {
            let at = format!("{at}/*");
            for (real, swept) in real.iter().zip(swept) {
                left_real_at(real, swept, &at, found);
            }
        }
        (Value::Object(real), Value::Object(swept)) => {
            for (name, real) in real {
                if let Some(swept) = swept.get(name) {
                    let name = name.replace('~', "~0").replace('/', "~1");
                    left_real_at(real, swept, &format!("{at}/{name}"), found);
                }
            }
        }
        _ => {}
    }
}

/// Why none of a request's records are sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Withheld {
    /// It has no stand-ins: not recorded here, or ended long enough ago that they are dropped.
    NoStandIns,
    /// Making its stand-ins panicked.
    Panicked,
    /// It met more secrets than one request may hold.
    KnownCap,
    /// The sink held more of its records than it may.
    HeldCap,
    /// A document it parsed does not parse with its secrets replaced.
    StandInUnparsed,
}

impl Withheld {
    /// The reason as logs and records carry it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NoStandIns => "no_stand_ins",
            Self::Panicked => "panic",
            Self::KnownCap => "known_cap",
            Self::HeldCap => "held_cap",
            Self::StandInUnparsed => "stand_in_unparsed",
        }
    }
}

/// `body`, or `fallback` when it panics: recording never fails a request. A panic withholds
/// the current request, as its stand-ins may be incomplete.
fn contained<T>(fallback: impl FnOnce() -> T, body: impl FnOnce() -> T) -> T {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)).unwrap_or_else(|_| {
        withhold(
            &deja::current_correlation_id().unwrap_or_default(),
            Withheld::Panicked,
        );
        fallback()
    })
}

/// Withholds every record of request `correlation_id` not yet sent, for `reason`. The first
/// reason is kept, and logged once.
pub fn withhold(correlation_id: &str, reason: Withheld) {
    let key = KEYS
        .read()
        .ok()
        .and_then(|keys| keys.get(correlation_id).map(|(key, _)| Arc::clone(key)));
    let first = key.is_none_or(|key| {
        key.known.lock().is_ok_and(|mut known| {
            let first = known.withheld.is_none();
            known.withheld.get_or_insert(reason);
            first
        })
    });
    if first {
        tracing::error!(
            correlation_id,
            reason = reason.as_str(),
            "deja: this request's records are withheld"
        );
    }
}

/// The swap, done once when a request finishes: every secret the request met, with its
/// stand-in. The reason instead when the request has none (it was not recorded here, or it
/// ended long enough ago that they are dropped) or its records are withheld.
pub fn swap_for(correlation_id: &str) -> Result<Swap, Withheld> {
    let key = KEYS
        .read()
        .ok()
        .and_then(|keys| keys.get(correlation_id).map(|(key, _)| Arc::clone(key)))
        .ok_or(Withheld::NoStandIns)?;
    match key.known.lock().ok().and_then(|known| known.withheld) {
        Some(reason) => Err(reason),
        None => Ok(Swap(key)),
    }
}

/// See [`swap_for`].
#[derive(Debug)]
pub struct Swap(Arc<RequestKey>);

impl Swap {
    /// Replaces every copy of a secret the request met in `value`, one of its recorded
    /// payloads. A copy is a plain text or run of bytes that is one of those secrets, or
    /// longer text that contains one.
    pub fn apply(&self, value: &mut Value) {
        self.0.sweep(value);
    }

    /// Replaces every copy of a value built from secrets (see [`derived`]) in `value` by its
    /// hole. Done before [`Self::apply`], so a built value is found whole.
    pub fn holes(&self, value: &mut Value) {
        if let Ok(known) = self.0.known.lock() {
            fill_holes(&known.holes, value);
            fill_holes(&known.holes_by_stand_in(), value);
        }
    }

    /// `key`, a state key, with every copy of a secret the request met replaced. A database
    /// row key holds its values encoded, so it is read as its parts.
    pub fn state_key(&self, key: &str) -> String {
        use deja::StateKey;
        let swapped = match StateKey::parse(key) {
            Ok(StateKey::Opaque(text)) => StateKey::Opaque(self.text(text)),
            Ok(StateKey::RedisKey { key }) => StateKey::RedisKey {
                key: self.text(key),
            },
            Ok(StateKey::DbRow { table, key }) => StateKey::DbRow {
                table,
                key: key
                    .into_iter()
                    .map(|(column, value)| (column, self.text(value)))
                    .collect(),
            },
            // A query key is a one-way hash, compared only with other recorded keys.
            Ok(query @ StateKey::DbQuery { .. }) => query,
            Err(_) => return key.to_owned(),
        };
        swapped.to_wire()
    }

    fn text(&self, text: String) -> String {
        let mut value = Value::String(text);
        self.0.sweep(&mut value);
        match value {
            Value::String(text) => text,
            other => other.to_string(),
        }
    }
}

/// Whether `correlation_id` is a recorded request whose handling has not ended. Until it
/// ends the request can still open a secret, so what it has recorded so far waits for
/// [`swap`].
pub fn is_running(correlation_id: &str) -> bool {
    KEYS.read().is_ok_and(|keys| {
        keys.get(correlation_id)
            .is_some_and(|(_, guards)| *guards > 0)
    })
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
    matches!(mode(), Some(Mode::Recording))
}

/// Replaces every secret in `recorded`, which is `value` as the recorder serialized it.
///
/// Call it with the concrete type; see the module documentation.
pub fn stand_in_place<T: Serialize>(value: &T, recorded: &mut Value) -> Result<(), CaptureError> {
    contained(
        || Err(CaptureError::Panicked),
        || {
            let key = request_key().ok_or(CaptureError::NoRequestKey)?;
            stand_in_with(&key, value, recorded)
        },
    )
}

fn stand_in_with<T: Serialize>(
    key: &RequestKey,
    value: &T,
    recorded: &mut Value,
) -> Result<(), CaptureError> {
    // The recorder's own form can differ from the walk's (a set is sorted), so secrets go by place.
    let typed = Typed::of(value)?;
    key.replace_raw(recorded, &typed, &typed.shape);
    Ok(())
}

/// Learns every secret `value` holds, so that the swap replaces every copy of each when the
/// request ends, and says how many the type held. Does nothing, and serializes nothing, unless
/// the request it is called in is being recorded.
pub fn learn_secrets<T: Serialize + ?Sized>(value: &T) -> usize {
    if HELD.load(std::sync::atomic::Ordering::Relaxed) == 0 || !is_recording() {
        return 0;
    }
    contained(
        || 0,
        || request_key().map_or(0, |key| key.learn_secrets(value)),
    )
}

/// `value` as the recording holds it: serialized, with every secret replaced. While not
/// recording it is serialized as it is. A value that cannot be given stand-ins is written as
/// [`CAPTURE_FAILED`].
pub fn capture<T: Serialize>(value: &T) -> Value {
    contained(
        || failed(CaptureError::Panicked),
        || {
            if !is_recording() {
                return deja::canonical::to_value_or_null(value);
            }
            request_key()
                .ok_or(CaptureError::NoRequestKey)
                .and_then(|key| capture_with(&key, value))
                .unwrap_or_else(failed)
        },
    )
}

/// [`capture`] for the content of a secret, handed over outside its wrapper. If its own type
/// marks parts of it secret, those are replaced and the rest is kept, as [`capture`] does. If
/// its type marks nothing (text, bytes, untyped JSON), all of it is the secret.
pub fn capture_secret<T: Serialize>(value: &T) -> Value {
    contained(
        || failed(CaptureError::Panicked),
        || {
            if !is_recording() {
                return deja::canonical::to_value_or_null(value);
            }
            let Some(key) = request_key() else {
                return failed(CaptureError::NoRequestKey);
            };
            let plain = deja::canonical::to_value_or_null(value);
            let mut recorded = plain.clone();
            if stand_in_with(&key, value, &mut recorded).is_err() || recorded == plain {
                recorded = plain;
                key.secret(&mut recorded);
            }
            recorded
        },
    )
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
    /// The stand-in for a secret text, which is remembered.
    fn learn_text(&self, real: &str) -> String {
        if self
            .known
            .lock()
            .is_ok_and(|known| known.gave(real.as_bytes()))
        {
            return real.to_owned();
        }
        // A secret is opened many times in a request; its stand-in is worked out once.
        let known = self
            .known
            .lock()
            .ok()
            .and_then(|known| known.texts.get(real).cloned());
        if let Some(stand_in) = known {
            return stand_in;
        }
        let stand_in = self.text(real);
        // The part of an email address after the `@` is also used on its own.
        if let (Some((_, real)), Some((_, stand_in))) =
            (real.split_once('@'), stand_in.split_once('@'))
        {
            if real.len() >= MIN_KNOWN_INSIDE_LEN && real != stand_in {
                if let Ok(mut known) = self.known.lock() {
                    known.remember_text(real, stand_in);
                }
            }
        }
        // One or two letters (a state, a country) are kept: code reads them as codes, and they
        // say nothing alone. Everything else is remembered, so that every copy of the value in
        // what the request records is replaced the same way. A short value (a CVC, an expiry)
        // is only ever replaced where it is the whole of a value, never inside longer text.
        if real.len() < MIN_KNOWN_LEN && !real.bytes().all(|b| b.is_ascii_digit()) {
            return real.to_owned();
        }
        if stand_in != real {
            if let Ok(mut known) = self.known.lock() {
                known.remember_text(real, &stand_in);
            }
        }
        stand_in
    }

    /// The stand-in for secret bytes, which are remembered.
    fn learn_bytes(&self, real: &[u8]) -> Vec<u8> {
        if self.known.lock().is_ok_and(|known| known.gave(real)) {
            return real.to_owned();
        }
        let known = self
            .known
            .lock()
            .ok()
            .and_then(|known| known.bytes.get(real).cloned());
        if let Some(stand_in) = known {
            return stand_in;
        }
        let stand_in = self.bytes(real);
        if real.len() >= MIN_KNOWN_INSIDE_LEN && stand_in != real {
            if let Ok(mut known) = self.known.lock() {
                if !known.room(real.len().saturating_add(stand_in.len())) {
                    return stand_in;
                }
                known.bytes.insert(real.to_owned(), stand_in.clone());
                known.given.insert(stand_in.clone());
                // Bytes that are text are also met as text.
                if let (Ok(real), Ok(stand_in)) =
                    (std::str::from_utf8(real), std::str::from_utf8(&stand_in))
                {
                    known.remember_text(real, stand_in);
                }
            }
        }
        stand_in
    }

    /// Remembers bytes an algorithm computed, also as the hex and base64 they are written as.
    /// A short output is remembered as the text it is, when it is one.
    fn learn_computed(&self, real: &[u8]) {
        use base64::Engine;
        if real.len() < MIN_KNOWN_INSIDE_LEN {
            if let Ok(text) = std::str::from_utf8(real) {
                self.learn_text(text);
            }
            return;
        }
        let stand_in = self.learn_bytes(real);
        let hex = |bytes: &[u8]| -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() };
        let mut written = vec![
            (hex(real), hex(&stand_in)),
            (hex(real).to_uppercase(), hex(&stand_in).to_uppercase()),
        ];
        for engine in [
            base64::engine::general_purpose::STANDARD,
            base64::engine::general_purpose::STANDARD_NO_PAD,
            base64::engine::general_purpose::URL_SAFE,
            base64::engine::general_purpose::URL_SAFE_NO_PAD,
        ] {
            written.push((engine.encode(real), engine.encode(&stand_in)));
        }
        if let Ok(mut known) = self.known.lock() {
            for (real, stand_in) in written {
                if real != stand_in {
                    known.remember_text(&real, &stand_in);
                }
            }
        }
    }

    /// Remembers `real`, text cut into parts at `separator`, and each of its parts.
    fn learn_parts(&self, real: &str, separator: char) {
        let Ok(mut known) = self.known.lock() else {
            return;
        };
        // A stand-in handed back (see [`Known::gave`]).
        if known.gave(real.as_bytes()) {
            return;
        }
        let mut whole = String::with_capacity(real.len());
        for (at, part) in real.split(separator).enumerate() {
            if at > 0 {
                whole.push(separator);
            }
            let stand_in = match known.texts.get(part) {
                Some(stand_in) => stand_in.clone(),
                None if known.gave(part.as_bytes()) => part.to_owned(),
                None => self.words(part),
            };
            if part.len() >= MIN_KNOWN_INSIDE_LEN && stand_in != part {
                known.remember_text(part, &stand_in);
            }
            whole.push_str(&stand_in);
        }
        if real.len() >= MIN_KNOWN_INSIDE_LEN && whole != real {
            known.remember_text(real, &whole);
        }
    }

    /// See [`parsed_document`]: what there is to report. The mark holds whether `document`
    /// was opened before or is opened after, and for each type it is read as. The check that
    /// it still parses reads it as replay will.
    fn parsed_document<T: Serialize + DeserializeOwned>(
        &self,
        document: &Value,
        typed: &T,
    ) -> Vec<Report> {
        let type_name = std::any::type_name::<T>();
        // Untyped JSON says nothing about its document: it stays replaced whole.
        if type_name == std::any::type_name::<Value>() {
            return Vec::new();
        }
        // Nor does a type the walk cannot read, which is not one that holds no secret.
        let Ok(walked) = Typed::of(typed) else {
            return Vec::new();
        };
        // Nor does an open map, which names no key.
        if walked.secrets.is_empty() && is_open_map::<T>(document) {
            return Vec::new();
        }
        // Each secret is learned by its value, and as the document holds it at its place.
        for met in &walked.secrets {
            self.secret_of(met.strategy, &mut met.real.clone());
        }
        self.replace_raw(&mut document.clone(), &walked, &walked.shape);
        // A type that is one secret says all of the document is: it stays replaced whole.
        let whole = walked.secret_at(&walked.shape).is_some();
        // Built before the lock is taken: a leaf's stand-in can take it.
        let mut unread = document.clone();
        self.document_leaves(&mut unread);
        // Tried before the lock is taken too: a type can open a secret as it reads.
        let inside = if whole {
            Vec::new()
        } else {
            closed_inside::<T>(document, &walked, &unread)
        };
        // The document as the swap would write it now.
        let mut stand_in = document.clone();
        let Ok(mut known) = self.known.lock() else {
            return Vec::new();
        };
        let secrets = walked.secrets.len();
        let own = (!whole)
            .then(|| known.parse(document, &walked.shape, &unread, type_name, secrets))
            .flatten();
        // A document inside that the type reads something closed in is one it read too.
        let no_secret = inside
            .into_iter()
            .fold(own, |report, (part, shape, part_stand_in)| {
                report.or(known.parse(part, shape, part_stand_in, type_name, 0))
            });
        sweep_with(&known, &mut stand_in);
        drop(known);
        let mut reports = left_real(type_name, document, &stand_in);
        reports.extend(no_secret);
        let unparsed =
            stand_in != *document && as_replay(|| serde_json::from_value::<T>(stand_in)).is_err();
        if unparsed {
            reports.push(Report::StandInUnparsed { type_name });
        }
        reports
    }

    /// Remembers a secret that code has just opened.
    fn learn(&self, opened: &dyn std::any::Any) {
        match Opened::of(opened) {
            Some(Opened::Text(text)) => {
                self.learn_text(text);
            }
            Some(Opened::Bytes(bytes)) => {
                self.learn_bytes(bytes);
            }
            Some(Opened::Document(document)) => self.learn_document(document),
            None => {}
        }
    }

    /// Replaces every copy of a known secret in `value`: a plain text or byte value that is
    /// one, and any occurrence of a longer one inside other text.
    fn sweep(&self, value: &mut Value) {
        let Ok(known) = self.known.lock() else {
            return;
        };
        if known.texts.is_empty() && known.bytes.is_empty() && known.documents.is_empty() {
            return;
        }
        sweep_with(&known, value);
    }
}

fn sweep_with(known: &Known, value: &mut Value) {
    if let Some(stand_in) = document_stand_in(known, value) {
        *value = stand_in;
        return;
    }
    match value {
        Value::String(text) => {
            if let Some(swept) = sweep_text(known, text)
                .or_else(|| sweep_hex(known, text))
                .or_else(|| sweep_base64(known, text))
            {
                *text = swept;
            }
        }
        Value::Array(items) => match as_bytes(items) {
            Some(bytes) => {
                if let Some(swept) = sweep_bytes(known, &bytes) {
                    *items = swept.into_iter().map(Value::from).collect();
                }
            }
            None => items.iter_mut().for_each(|item| sweep_with(known, item)),
        },
        Value::Object(fields) => fields
            .values_mut()
            .for_each(|field| sweep_with(known, field)),
        Value::Number(_) | Value::Bool(_) | Value::Null => {}
    }
}

/// Whether `T` is an open map: handed one of `document`'s values under a key nobody named, it
/// reads the key and keeps it. Read the way replay reads.
fn is_open_map<T: Serialize + DeserializeOwned>(document: &Value) -> bool {
    let Some(value) = document
        .as_object()
        .and_then(|fields| fields.values().next())
    else {
        return false;
    };
    let unnamed = Value::Object([(MARK.clone(), value.clone())].into_iter().collect());
    as_replay(|| serde_json::from_value::<T>(unnamed))
        .ok()
        .and_then(|read| serde_json::to_value(read).ok())
        .is_some_and(|written| written.get(MARK.as_str()).is_some())
}

/// The stand-in of `value` when it is a secret document the request met. That of a document a
/// type read is swept wherever a type has a place for it.
fn document_stand_in(known: &Known, value: &Value) -> Option<Value> {
    if known.documents.is_empty() || !(value.is_object() || value.is_array()) {
        return None;
    }
    let hash = document_hash(value);
    let mut stand_in = known.documents.get(&hash)?.clone();
    match known.parsed.get(&hash) {
        None => {}
        // Nobody opened it as a secret: it is as plain as JSON no type reads.
        Some(Parsed { opened: false, .. }) => return None,
        Some(Parsed { opened: true, .. }) => sweep_named(known, &mut stand_in, value),
    }
    Some(stand_in)
}

/// Sweeps the parts of `stand_in`, a parsed document's, that are as in `real`: those a type
/// has a place for.
fn sweep_named(known: &Known, stand_in: &mut Value, real: &Value) {
    let sweep = |part: &mut Value, real: &Value| {
        if part == real {
            sweep_with(known, part);
        } else {
            sweep_named(known, part, real);
        }
    };
    match (stand_in, real) {
        (Value::Object(stand_in), Value::Object(real)) => {
            for (name, part) in stand_in.iter_mut() {
                if let Some(real) = real.get(name) {
                    sweep(part, real);
                }
            }
        }
        (Value::Array(stand_in), Value::Array(real)) => {
            for (part, real) in stand_in.iter_mut().zip(real) {
                sweep(part, real);
            }
        }
        _ => {}
    }
}

/// Whether `value` is, or holds, a secret document the request met.
fn holds_document(known: &Known, value: &Value) -> bool {
    document_stand_in(known, value).is_some()
        || match value {
            Value::Array(items) => items.iter().any(|item| holds_document(known, item)),
            Value::Object(fields) => fields.values().any(|field| holds_document(known, field)),
            _ => false,
        }
}

/// `text`, JSON that holds a secret document, swept as JSON so the document is found before
/// any of its texts is replaced. `None` when it is not JSON or holds none.
fn sweep_document_text(known: &Known, text: &str) -> Option<String> {
    if known.documents.is_empty() {
        return None;
    }
    let (lead, json) = match text.strip_prefix('\u{1}') {
        Some(json) => ("\u{1}", json),
        None => ("", text),
    };
    if !json.trim_start().starts_with(['{', '[']) {
        return None;
    }
    let mut value: Value = serde_json::from_str(json).ok()?;
    if !holds_document(known, &value) {
        return None;
    }
    sweep_with(known, &mut value);
    Some(format!("{lead}{value}"))
}

/// `hex`, the bytes of a database column as the recording holds them, with every known secret
/// in those bytes replaced. `None` when it is not hex or holds none.
fn sweep_hex(known: &Known, hex: &str) -> Option<String> {
    // A database parameter writes bytes as `\x` and hex.
    if let Some(parameter) = hex.strip_prefix("\\x") {
        return sweep_hex(known, parameter).map(|swept| format!("\\x{swept}"));
    }
    if hex.len() < 2 * MIN_KNOWN_INSIDE_LEN || !hex.len().is_multiple_of(2) {
        return None;
    }
    let digit = |b: u8| {
        char::from(b)
            .to_digit(16)
            .filter(|_| !b.is_ascii_uppercase())
    };
    let bytes = hex
        .as_bytes()
        .chunks(2)
        .map(|pair| match pair {
            [high, low] => Some(u8::try_from(digit(*high)? * 16 + digit(*low)?).ok()?),
            _ => None,
        })
        .collect::<Option<Vec<u8>>>()?;
    let swept = sweep_bytes(known, &bytes)?;
    Some(swept.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// `bytes`, which are a known secret or text, with every known secret in them replaced.
/// `None` when they hold none.
fn sweep_bytes(known: &Known, bytes: &[u8]) -> Option<Vec<u8>> {
    known.bytes.get(bytes).cloned().or_else(|| {
        let text = std::str::from_utf8(bytes).ok()?;
        sweep_text(known, text).map(String::into_bytes)
    })
}

/// `encoded`, base64 of text, with every known secret in that text replaced. `None` when it
/// is not base64 of text or holds none.
fn sweep_base64(known: &Known, encoded: &str) -> Option<String> {
    use base64::Engine;
    if encoded.len() < 2 * MIN_KNOWN_INSIDE_LEN {
        return None;
    }
    [
        base64::engine::general_purpose::STANDARD,
        base64::engine::general_purpose::STANDARD_NO_PAD,
        base64::engine::general_purpose::URL_SAFE,
        base64::engine::general_purpose::URL_SAFE_NO_PAD,
    ]
    .iter()
    .find_map(|engine| {
        let bytes = engine.decode(encoded).ok()?;
        let swept = sweep_text(known, std::str::from_utf8(&bytes).ok()?)?;
        Some(engine.encode(swept))
    })
}

/// `text` with every known secret in it replaced, or `None` when it holds none.
fn sweep_text(known: &Known, text: &str) -> Option<String> {
    if let Some(stand_in) = known.texts.get(text) {
        return Some(stand_in.clone());
    }
    if let Some(swept) = sweep_document_text(known, text) {
        return Some(swept);
    }
    // Longest first: a secret can hold another (an email address holds its domain).
    let mut inside: Vec<(&String, &String)> = known
        .texts
        .iter()
        .filter(|(real, _)| real.len() >= MIN_KNOWN_INSIDE_LEN && real.len() < text.len())
        .collect();
    inside.sort_by(|(a, _), (b, _)| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    let mut swept: Option<String> = None;
    for (real, stand_in) in inside {
        let current = swept.as_deref().unwrap_or(text);
        if !current.contains(real.as_str()) {
            continue;
        }
        // Only where the secret stands on its own, not inside a longer word.
        let mut out = String::with_capacity(current.len());
        let mut rest = current;
        while let Some(at) = rest.find(real.as_str()) {
            let (before, after) = rest.split_at(at);
            let after = after.get(real.len()..).unwrap_or_default();
            // Not inside a longer word. A secret that is itself one plain word is not looked
            // for inside a name either (`totp_secret` does not hold `secret`); any other is,
            // as ids and keys are joined with `_`.
            let plain_word = real.bytes().all(|b| b.is_ascii_lowercase());
            let in_word = |c: char| c.is_alphanumeric() || (plain_word && c == '_');
            let alone = !before.chars().next_back().is_some_and(in_word)
                && !after.chars().next().is_some_and(in_word);
            out.push_str(before);
            out.push_str(if alone { stand_in } else { real });
            rest = after;
        }
        out.push_str(rest);
        if out != current {
            swept = Some(out);
        }
    }
    // Base64 inside the text (a field of a JSON body) can hold a secret too.
    let within = sweep_base64_within(known, swept.as_deref().unwrap_or(text));
    let swept = within.or(swept);
    // JSON carried as text (a body, a JSON column, a cached record) can hold a short secret as
    // the whole of one of its values, or a secret written as a list of bytes, which only
    // reading it as JSON finds.
    let json = sweep_json_text(known, swept.as_deref().unwrap_or(text));
    json.or(swept)
}

/// `text`, when it is a JSON object or array, with every known secret replaced that is the
/// whole of a value in it or is written there in another form (see [`sweep_exact`]). `None`
/// when it is not JSON or holds none. PostgreSQL sends `jsonb` with one leading byte, which is
/// kept.
fn sweep_json_text(known: &Known, text: &str) -> Option<String> {
    let (lead, json) = match text.strip_prefix('\u{1}') {
        Some(json) => ("\u{1}", json),
        None => ("", text),
    };
    if !json.trim_start().starts_with(['{', '[']) {
        return None;
    }
    let mut value: Value = serde_json::from_str(json).ok()?;
    let before = value.clone();
    sweep_exact(known, &mut value);
    (value != before).then(|| format!("{lead}{value}"))
}

/// Replaces the secrets in `value`, read from JSON text, that the search of that text does not
/// find: a text that is a secret as a whole, and secrets inside a list of bytes, hex, or JSON
/// held as text, at any depth. Secrets inside longer text were found before this.
fn sweep_exact(known: &Known, value: &mut Value) {
    if let Some(stand_in) = document_stand_in(known, value) {
        *value = stand_in;
        return;
    }
    match value {
        Value::String(text) => {
            let swept = match known.texts.get(text.as_str()) {
                Some(stand_in) => Some(stand_in.clone()),
                None => sweep_hex(known, text).or_else(|| sweep_json_text(known, text)),
            };
            if let Some(swept) = swept {
                *text = swept;
            }
        }
        // A short list of small numbers is more likely numbers than bytes.
        Value::Array(items) => match as_bytes(items).filter(|b| b.len() >= MIN_KNOWN_INSIDE_LEN) {
            Some(bytes) => {
                if let Some(swept) = sweep_bytes(known, &bytes) {
                    *items = swept.into_iter().map(Value::from).collect();
                }
            }
            None => items.iter_mut().for_each(|item| sweep_exact(known, item)),
        },
        Value::Object(fields) => fields
            .values_mut()
            .for_each(|field| sweep_exact(known, field)),
        Value::Number(_) | Value::Bool(_) | Value::Null => {}
    }
}

/// The shortest run of base64 characters inside longer text that is decoded and looked into.
const MIN_BASE64_WITHIN_LEN: usize = 24;

/// `text` with every known secret replaced inside each run of base64 that it holds, or `None`
/// when no run holds one. A run that is all of `text` is left to [`sweep_base64`].
fn sweep_base64_within(known: &Known, text: &str) -> Option<String> {
    let in_run = |c: char| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=' | '-' | '_');
    let mut out = String::with_capacity(text.len());
    let mut changed = false;
    let mut rest = text;
    while !rest.is_empty() {
        let run_len = rest.find(|c| !in_run(c)).unwrap_or(rest.len());
        let (run, after) = rest.split_at(run_len);
        let swept = (run.len() >= MIN_BASE64_WITHIN_LEN && run.len() < text.len())
            .then(|| sweep_base64(known, run))
            .flatten();
        changed |= swept.is_some();
        out.push_str(swept.as_deref().unwrap_or(run));
        // The characters up to the next run are kept as they are.
        let gap_len = after.find(in_run).unwrap_or(after.len());
        let (gap, next) = after.split_at(gap_len);
        out.push_str(gap);
        rest = next;
    }
    changed.then_some(out)
}

impl RequestKey {
    /// Replaces the secrets in `raw`, a value as it travelled, by what its typed form says:
    /// `shape` is the part of `typed`'s shape for this part of `raw`. A part of `raw` the type
    /// has no place for is kept.
    fn replace_raw(&self, raw: &mut Value, typed: &Typed, shape: &Value) {
        match (raw, typed.secret_at(shape), shape) {
            // A strategy's stand-in is for the value its type read; another form goes by shape.
            (raw, Some(met), _) if raw.is_string() && *raw == met.real => {
                self.secret_of(met.strategy, raw)
            }
            (raw, Some(_), _) => self.secret(raw),
            (Value::Object(raw), None, Value::Object(shape)) => {
                for (name, field) in raw.iter_mut() {
                    if let Some(shape) = shape.get(name) {
                        self.replace_raw(field, typed, shape);
                    }
                }
            }
            (Value::Array(raw), None, Value::Array(shape)) if raw.len() == shape.len() => {
                for (item, shape) in raw.iter_mut().zip(shape) {
                    self.replace_raw(item, typed, shape);
                }
            }
            // The two do not line up: all of `raw` here is taken for the secret the type holds.
            (raw, None, shape) if typed.holds_secret(shape) => self.secret(raw),
            _ => {}
        }
    }

    /// Replaces `value`, a secret of masking strategy `strategy`: by the strategy's own
    /// stand-in when it has one, and by the value's shape otherwise.
    fn secret_of(&self, strategy: &str, value: &mut Value) {
        let by_strategy = value
            .as_str()
            .and_then(|real| self.by_strategy(real, strategy));
        match by_strategy {
            Some(stand_in) => *value = Value::String(stand_in),
            None => self.secret(value),
        }
    }

    /// `value` serialized with every secret replaced and remembered, and how many it held.
    fn with_stand_ins<T: Serialize + ?Sized>(
        &self,
        value: &T,
    ) -> Result<(Value, usize), CaptureError> {
        let mut secrets = 0_usize;
        let stood_in = walk(value, |strategy, mut real| {
            secrets = secrets.saturating_add(1);
            self.secret_of(strategy, &mut real);
            real
        })?;
        Ok((stood_in, secrets))
    }

    /// See [`learn_secrets`]. None are counted for a value that does not serialize.
    fn learn_secrets<T: Serialize + ?Sized>(&self, value: &T) -> usize {
        self.with_stand_ins(value).map_or(0, |(_, secrets)| secrets)
    }

    /// The stand-in of `real` by its masking strategy, when the strategy has one: `strategy`
    /// is its type name, as [`stand_in_for_strategy`] keeps it. The stand-in is remembered, so
    /// every other copy of the value in what the request records gets the same one when the
    /// request ends.
    fn by_strategy(&self, real: &str, strategy: &str) -> Option<String> {
        let rule = STRATEGIES.read().ok()?.get(strategy).copied()?;
        let handed_back = self
            .known
            .lock()
            .is_ok_and(|known| known.gave(real.as_bytes()));
        if handed_back {
            return Some(real.to_owned());
        }
        let stand_in = rule(real, &|text| self.text(text));
        if stand_in != real {
            if let Ok(mut known) = self.known.lock() {
                known.remember_text(real, &stand_in);
                // The part of an email address after the `@` is also used on its own.
                if let (Some((_, real)), Some((_, stand_in))) =
                    (real.split_once('@'), stand_in.split_once('@'))
                {
                    if real.len() >= MIN_KNOWN_INSIDE_LEN && real != stand_in {
                        known.remember_text(real, stand_in);
                    }
                }
            }
        }
        Some(stand_in)
    }
}

/// A request's payload as its handler read it, by type: which parts of the body are secret.
/// The handler leaves it in the request's extensions for the middleware that records the
/// request, which holds the body only as bytes.
#[derive(Clone)]
pub struct TypedRequest(Typed);

impl std::fmt::Debug for TypedRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TypedRequest(..)")
    }
}

impl Known {
    /// Remembers the texts of `shape`, a part of the payload `typed`'s shape, that are not
    /// secrets.
    fn remember_plain(&mut self, typed: &Typed, shape: &Value) {
        match shape {
            Value::Object(fields) => fields
                .values()
                .for_each(|field| self.remember_plain(typed, field)),
            Value::Array(items) => items
                .iter()
                .for_each(|item| self.remember_plain(typed, item)),
            Value::String(text)
                if typed.secret_at(shape).is_none()
                    && !self.plain.contains(text)
                    && self.room(text.len()) =>
            {
                self.plain.insert(text.clone());
            }
            _ => {}
        }
    }
}

/// `payload` for the middleware that records the request. `None` while not recording.
pub fn typed_request<T: Serialize>(payload: &T) -> Option<TypedRequest> {
    contained(
        || None,
        || {
            if !is_recording() {
                return None;
            }
            let typed = Typed::of(payload).ok()?;
            // The payload's secrets are met now, before the handler makes copies of them.
            if let Some(key) = request_key() {
                if let Ok(mut known) = key.known.lock() {
                    known.remember_plain(&typed, &typed.shape);
                }
                for met in &typed.secrets {
                    key.secret_of(met.strategy, &mut met.real.clone());
                }
            }
            Some(TypedRequest(typed))
        },
    )
}

impl TypedRequest {
    /// `body`, a request's JSON body as it arrived, with its secrets replaced. `None` when the
    /// body is not JSON or the request has no key; the caller then records no body.
    pub fn stand_in_body(&self, body: &[u8]) -> Option<Vec<u8>> {
        contained(
            || None,
            || {
                let key = request_key()?;
                let mut raw: Value = serde_json::from_slice(body).ok()?;
                key.replace_raw(&mut raw, &self.0, &self.0.shape);
                serde_json::to_vec(&raw).ok()
            },
        )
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
    contained(
        || {
            serde_json::to_vec(&failed(CaptureError::Panicked))
                .ok()
                .map(RecordedResponseBody)
        },
        || {
            if !is_recording() {
                return None;
            }
            let stood_in = request_key()
                .ok_or(CaptureError::NoRequestKey)
                .and_then(|key| key.with_stand_ins(body))
                .map(|(stood_in, _)| stood_in)
                .unwrap_or_else(failed);
            serde_json::to_vec(&stood_in).ok().map(RecordedResponseBody)
        },
    )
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
                    .learn_bytes(&bytes)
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
    contained(
        || failed(CaptureError::Panicked),
        || {
            let done = request_key()
                .ok_or(CaptureError::NoRequestKey)
                .and_then(|key| key.binds(debug_statement, &mut binds));
            match done {
                Ok(()) => binds,
                Err(error) => failed(error),
            }
        },
    )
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

/// What a configuration key's name starts with in a crypto call's `args`.
const CONFIG_KEY: &str = "config:";

/// Hashes configuration keys under a key of this process, so no key bytes are kept.
static CONFIG_KEY_HASHER: LazyLock<std::hash::RandomState> = LazyLock::new(Default::default);

/// The name of each configuration secret used as a key, by the digest of its bytes.
static CONFIG_KEYS: LazyLock<RwLock<HashMap<u64, String>>> = LazyLock::new(Default::default);

/// A digest of `key` that only this process can compute.
fn config_key_digest(key: &[u8]) -> u64 {
    use std::hash::BuildHasher;
    CONFIG_KEY_HASHER.hash_one(key)
}

/// Names `key`, a configuration secret used as a key; the first name of a key is kept.
pub fn name_config_key(name: impl Into<String>, key: &[u8]) {
    if key.is_empty() {
        return;
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if let Ok(mut names) = CONFIG_KEYS.write() {
            names
                .entry(config_key_digest(key))
                .or_insert_with(|| name.into());
        }
    }));
}

/// The name `key` was given by [`name_config_key`].
fn config_key_name(key: &[u8]) -> Option<String> {
    let names = CONFIG_KEYS.read().ok()?;
    if names.is_empty() {
        return None;
    }
    names.get(&config_key_digest(key)).cloned()
}

/// `key` as `args` hold it: a configuration key's name, else its bytes, learned while recording.
pub fn key_arg(key: &[u8]) -> Value {
    contained(
        || Value::Null,
        || {
            let recording = HELD.load(std::sync::atomic::Ordering::Relaxed) != 0 && is_recording();
            let request = recording.then(request_key).flatten();
            key_arg_with(request.as_deref(), key)
        },
    )
}

/// [`key_arg`], with `request` the recorded request `key` is used in, if there is one.
fn key_arg_with(request: Option<&RequestKey>, key: &[u8]) -> Value {
    if key.is_empty() {
        return Value::Array(Vec::new());
    }
    if let Some(name) = config_key_name(key) {
        return Value::String(format!("{CONFIG_KEY}{name}"));
    }
    if let Some(request) = request {
        request.learn_key(key);
    }
    Value::from(key)
}

impl RequestKey {
    /// Remembers a key nothing may have opened, as text when it is the bytes of text.
    fn learn_key(&self, real: &[u8]) {
        match std::str::from_utf8(real) {
            Ok(text) => {
                self.learn_text(text);
            }
            Err(_) => {
                self.learn_bytes(real);
            }
        }
    }
}

#[cfg(test)]
#[allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing
)]
mod key_tests {
    use serde_json::json;

    use super::*;

    fn request() -> RequestKey {
        RequestKey::random().expect("key")
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// The `key` of a call's `args` as the recording holds it once the request has ended.
    fn as_recorded(request: &RequestKey, key: &[u8]) -> Value {
        let mut args =
            json!({ "algorithm": "HmacSha256", "key": key_arg_with(Some(request), key) });
        request.sweep(&mut args);
        args["key"].take()
    }

    /// The key replay passes: read from a text column of a row the same request recorded.
    fn replayed_from_text(request: &RequestKey, key: &str) -> Vec<u8> {
        let mut row = json!({ "secret": key });
        request.sweep(&mut row);
        row["secret"].as_str().expect("text").as_bytes().to_vec()
    }

    /// The same, read from a bytes column, which a row holds as hex.
    fn replayed_from_bytes(request: &RequestKey, key: &[u8]) -> Vec<u8> {
        let mut row = json!({ "secret": format!("\\x{}", hex(key)) });
        request.sweep(&mut row);
        let column = row["secret"].as_str().expect("text");
        let column = column.strip_prefix("\\x").expect("bytes column");
        column
            .as_bytes()
            .chunks(2)
            .map(|pair| {
                u8::from_str_radix(std::str::from_utf8(pair).expect("hex"), 16).expect("hex")
            })
            .collect()
    }

    #[test]
    fn a_configuration_key_is_recorded_by_its_name() {
        let key: &[u8] = b"key-tests: a configuration key in use";
        name_config_key("secrets.key_tests", key);
        name_config_key("secrets.key_tests_again", key);
        name_config_key("secrets.key_tests_empty", b"");
        let named = json!("config:secrets.key_tests");
        // With no recorded request, which is also what replay does.
        assert_eq!(key_arg(key), named);
        // With one in progress, and its name is all the recording then knows of it.
        let _recording = deja::test_support::recording_correlation("req_key_arg_named");
        let _guard = begin("req_key_arg_named").expect("guard");
        assert_eq!(key_arg(key), named);
        let request = request();
        assert_eq!(as_recorded(&request, key), named);
        let known = request.known.lock().unwrap();
        assert!(known.texts.is_empty() && known.bytes.is_empty());
        drop(known);
        // A key that was given no name is its bytes, written as `input` is.
        let other: &[u8] = b"key-tests: a key with no name";
        assert_eq!(key_arg(other), json!(other));
        assert_eq!(key_arg(b""), json!([]));
        assert_eq!(as_recorded(&request, b""), json!([]));
    }

    #[test]
    fn a_key_opened_as_bytes_is_recorded_as_the_stand_in_replay_passes() {
        let request = request();
        let key: Vec<u8> = (0_u8..32).map(|byte| 0x80 | byte).collect();
        request.learn(&key);
        let recorded = as_recorded(&request, &key);
        assert_ne!(recorded, json!(key));
        assert_eq!(recorded, key_arg(&replayed_from_bytes(&request, &key)));
        // Bytes that are readable text, held as a bytes secret.
        let key = b"webhook-secret-Tq9mZk4Lw2".to_vec();
        request.learn(&key);
        let recorded = as_recorded(&request, &key);
        assert_ne!(recorded, json!(key));
        assert_eq!(recorded, key_arg(&replayed_from_bytes(&request, &key)));
        assert_eq!(
            recorded,
            key_arg(&replayed_from_text(&request, "webhook-secret-Tq9mZk4Lw2"))
        );
    }

    #[test]
    fn a_key_that_is_the_bytes_of_an_opened_text_is_recorded_as_the_bytes_of_its_stand_in() {
        let request = request();
        let key = String::from("merchant-secret-Xy7Bn2Rq9m");
        request.learn(&key);
        let stand_in = request.learn_text(&key);
        let recorded = as_recorded(&request, key.as_bytes());
        assert_ne!(recorded, json!(key.as_bytes()));
        assert_eq!(recorded, json!(stand_in.as_bytes()));
        assert_eq!(recorded, key_arg(&replayed_from_text(&request, &key)));
        // The stand-in its masking strategy chose, not the ordinary one, is the one kept.
        let key = "merchant-key@example.com";
        request
            .known
            .lock()
            .unwrap()
            .remember_text(key, "chosen-key@example.net");
        let recorded = as_recorded(&request, key.as_bytes());
        assert_eq!(recorded, json!(b"chosen-key@example.net"));
        assert_eq!(recorded, key_arg(&replayed_from_text(&request, key)));
    }

    #[test]
    fn a_key_nothing_opened_is_remembered_and_recorded_as_its_stand_in() {
        let request = request();
        // The bytes of text: every copy of the text is replaced with it.
        let key = "never_opened_Tq9mZk4Lw2XyBn7R";
        let recorded = as_recorded(&request, key.as_bytes());
        assert_ne!(recorded, json!(key.as_bytes()));
        assert_eq!(recorded, key_arg(&replayed_from_text(&request, key)));
        assert_eq!(
            recorded,
            key_arg(&replayed_from_bytes(&request, key.as_bytes()))
        );
        // Bytes that are no text.
        let key: Vec<u8> = (0_u8..32).map(|byte| 0xc0 | byte).collect();
        let recorded = as_recorded(&request, &key);
        assert_ne!(recorded, json!(key));
        assert_eq!(recorded, key_arg(&replayed_from_bytes(&request, &key)));
        // A key shorter than the engine remembers is kept, as every value that short is.
        assert_eq!(
            as_recorded(&request, &[0xff, 0xfe, 0xfd]),
            json!([0xff, 0xfe, 0xfd])
        );
    }

    #[test]
    fn two_keys_are_recorded_apart_and_one_key_the_same_each_time() {
        let request = request();
        let first = as_recorded(&request, b"key-tests: the first key");
        let other = as_recorded(&request, b"key-tests: the other key");
        assert_ne!(first, other);
        assert_eq!(first, as_recorded(&request, b"key-tests: the first key"));
        let bytes =
            |tail: u8| -> Vec<u8> { (0_u8..31).map(|byte| 0x80 | byte).chain([tail]).collect() };
        assert_ne!(
            as_recorded(&request, &bytes(0xfe)),
            as_recorded(&request, &bytes(0xff))
        );
        assert_eq!(
            as_recorded(&request, &bytes(0xfe)),
            as_recorded(&request, &bytes(0xfe))
        );
    }

    #[test]
    fn outside_a_recorded_request_a_key_is_not_remembered() {
        let key: &[u8] = b"key-tests: used with nothing recorded";
        // No request at all.
        assert_eq!(key_arg(key), json!(key));
        // A request that holds a key, in a process that is not recording.
        let _guard = begin("req_key_arg_idle").expect("guard");
        let _current = deja::test_support::recording_correlation("req_key_arg_idle");
        assert_eq!(key_arg(key), json!(key));
        let request = request_key().expect("request key");
        let known = request.known.lock().unwrap();
        assert!(known.texts.is_empty() && known.bytes.is_empty());
    }
}

#[cfg(test)]
#[allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing
)]
mod tests {
    use hyperswitch_masking::{Secret, StrongSecret};
    use serde_json::json;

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

    fn stood_in<T: Serialize>(key: &RequestKey, value: &T) -> Value {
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
        // A secret document is not replaced here: its secrets are replaced by value, with
        // every other copy, when the request ends.
        assert_eq!(recorded.pointer("/metadata"), plain.pointer("/metadata"));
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
    fn values_the_key_manager_handles_keep_their_form() {
        use base64::Engine;
        let key = key();
        let engine = base64::engine::general_purpose::STANDARD;
        // Ciphertext keeps its version, so the code can still tell how to decrypt it.
        let cipher = "v1:dGhpcyBpcyBub3QgcmVhbGx5IGNpcGhlcnRleHQ/+w==";
        let stand_in = key.text(cipher);
        assert!(
            stand_in.starts_with("v1:") && stand_in != cipher && stand_in.len() == cipher.len()
        );
        assert!(
            engine.decode(stand_in.trim_start_matches("v1:")).is_ok(),
            "{stand_in}"
        );
        let raw = [b"v12:".as_slice(), &[0xff, 0x00, 0xfe, 0x9c, 0x80, 0x81]].concat();
        let raw_stand_in = key.bytes(&raw);
        assert!(
            raw_stand_in.starts_with(b"v12:")
                && raw_stand_in != raw
                && raw_stand_in.len() == raw.len()
        );
        // A name that is not ciphertext is not taken for it.
        assert!(!key.text("vivian").starts_with("vi"));
        // A short value sent as base64 becomes the base64 of its own stand-in.
        for name in ["Doe", "Li", "577"] {
            assert_eq!(
                key.text(&engine.encode(name)),
                engine.encode(key.text(name)),
                "{name}"
            );
        }
    }

    #[test]
    fn every_copy_of_a_value_is_replaced_the_same_way() {
        let key = key();
        let hex = |bytes: &[u8]| -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() };
        // A short secret is replaced where it is the whole of a value, in JSON and in JSON
        // carried as text, and nowhere else.
        let month = key.learn_text("10");
        // Encrypted bytes, as an encryption answer holds them and as a database parameter does.
        let cipher: Vec<u8> = (0..40_u8)
            .map(|i| i.wrapping_mul(37).wrapping_add(200))
            .collect();
        let cipher_stand_in = key.learn_bytes(&cipher);
        // An id-like secret joined into a longer key, and a plain word inside a column name.
        let token = key.learn_text("tok_9Kf2LmQx7T");
        key.learn_text("secret");
        let mut recorded = json!({
            "column": { "card": { "card_exp_month": "10", "amount": "1099" } },
            "row": hex(br#"{"card":{"card_exp_month":"10"}}"#),
            "note": "10 items",
            "answer": cipher.iter().map(|b| Value::from(*b)).collect::<Vec<_>>(),
            "parameter": format!("\\x{}", hex(&cipher)),
            "cache_key": "merchant_1_tok_9Kf2LmQx7T",
            "name": "totp_secret",
        });
        key.sweep(&mut recorded);
        assert_eq!(
            recorded,
            json!({
                "column": { "card": { "card_exp_month": month, "amount": "1099" } },
                "row": hex(format!(r#"{{"card":{{"card_exp_month":"{month}"}}}}"#).as_bytes()),
                "note": "10 items",
                "answer": cipher_stand_in.iter().map(|b| Value::from(*b)).collect::<Vec<_>>(),
                "parameter": format!("\\x{}", hex(&cipher_stand_in)),
                "cache_key": format!("merchant_1_{token}"),
                "name": "totp_secret",
            })
        );
    }

    #[test]
    fn the_swap_finds_a_secret_inside_text_and_inside_a_row_image() {
        let key = key();
        let stand_in = key.learn_text("jane.doe@example.com");
        let hex = |text: &str| -> String { text.bytes().map(|b| format!("{b:02x}")).collect() };
        let base64 = |text: &str| -> String {
            use base64::Engine;
            base64::engine::general_purpose::STANDARD.encode(text)
        };
        let mut recorded = json!({
            "url": "https://api.test/customers?email=jane.doe@example.com",
            "row": [{ "name": "email", "bytes": hex("jane.doe@example.com") }],
            "document": hex("\u{1}{\"email\":\"jane.doe@example.com\"}"),
            "other": "jane.doe@example.community",
            "body": format!(r#"{{"id":"pay_1","authorization":"{}"}}"#, base64("a=1,email=jane.doe@example.com,b=2")),
        });
        key.sweep(&mut recorded);
        assert_eq!(
            recorded,
            json!({
                "url": format!("https://api.test/customers?email={stand_in}"),
                "row": [{ "name": "email", "bytes": hex(&stand_in) }],
                "document": hex(&format!("\u{1}{{\"email\":\"{stand_in}\"}}")),
                "other": "jane.doe@example.community",
                "body": format!(r#"{{"id":"pay_1","authorization":"{}"}}"#, base64(&format!("a=1,email={stand_in},b=2"))),
            })
        );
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
            // What hyperswitch stores and shows of a card is the same for its stand-in.
            assert_eq!(stand_in.get(..6), card.get(..6));
            assert_eq!(
                stand_in.get(stand_in.len() - 4..),
                card.get(card.len() - 4..)
            );
        }
    }

    #[test]
    fn a_stand_in_that_keeps_passing_the_luhn_check_still_ends() {
        let zeros = |digits: &str| "0".repeat(digits.len());
        let stand_in = until_luhn_fails(zeros("4242424242424242"), zeros);
        assert_eq!(stand_in, "0000000000000001");
        assert!(!passes_luhn(&stand_in));
    }

    #[test]
    fn an_ascii_stand_in_is_unchanged() {
        let key = RequestKey::from_key(&[7; 32]).expect("key");
        // The output at 51c588a2bd, before non-ASCII letters and digits were replaced.
        assert_eq!(
            key.words("Carter.Example-1234567 Ab12cdE3456"),
            "Lphtsr.Xutbubg-4093121 Hy73hdT7309"
        );
    }

    #[test]
    fn a_non_ascii_name_is_replaced() {
        let key = key();
        for real in [
            "Zoë Müller",
            "Ægir Øster-Ångström",
            "王小明",
            "Ἀλέξανδρος ٣٤٥",
        ] {
            let stand_in = key.words(real);
            assert_eq!(stand_in.chars().count(), real.chars().count());
            assert!(
                !stand_in
                    .chars()
                    .any(|c| !c.is_ascii() && c.is_alphanumeric()),
                "{real} -> {stand_in}"
            );
            let cases = |s: &str| s.chars().map(char::is_uppercase).collect::<Vec<_>>();
            assert_eq!(cases(&stand_in), cases(real));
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

    /// A masking strategy for this test that shows the whole value.
    enum Shown {}

    impl hyperswitch_masking::Strategy<String> for Shown {
        fn fmt(value: &String, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(value)
        }
    }

    #[test]
    fn a_secret_whose_mask_is_its_value_is_still_replaced() {
        #[derive(Serialize)]
        struct Account {
            holder: Secret<String, Shown>,
            bank: String,
        }
        let account = Account {
            holder: Secret::new("Renata Okonkwo".into()),
            bank: "First Example Bank".into(),
        };
        let masked = hyperswitch_masking::masked_serialize(&account).unwrap();
        assert_eq!(masked, serde_json::to_value(&account).unwrap());
        let key = key();
        let recorded = stood_in(&key, &account);
        assert_eq!(recorded["holder"], json!(key.text("Renata Okonkwo")));
        assert_eq!(recorded["bank"], json!("First Example Bank"));
        // It is a secret of the request, not a text its type shows in the clear.
        let typed = Typed::of(&account).unwrap();
        let mut known = Known::default();
        known.remember_plain(&typed, &typed.shape);
        assert!(known.plain.contains("First Example Bank"));
        assert!(!known.plain.contains("Renata Okonkwo"));
    }

    /// Two masking strategies for this test that print the same mask.
    enum Front {}
    enum Back {}

    impl hyperswitch_masking::Strategy<String> for Front {
        fn fmt(_: &String, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("**")
        }
    }

    impl hyperswitch_masking::Strategy<String> for Back {
        fn fmt(_: &String, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("**")
        }
    }

    #[test]
    fn two_strategies_that_print_the_same_mask_get_their_own_rules() {
        #[derive(Serialize)]
        struct Pair {
            front: Secret<String, Front>,
            back: Secret<String, Back>,
            other: Secret<String>,
        }
        stand_in_for_strategy::<Front>(|real, ordinary| match real.split_once('_') {
            Some((kept, rest)) => format!("{kept}_{}", ordinary(rest)),
            None => ordinary(real),
        });
        stand_in_for_strategy::<Back>(|real, ordinary| match real.rsplit_once('_') {
            Some((rest, kept)) => format!("{}_{kept}", ordinary(rest)),
            None => ordinary(real),
        });
        let pair = Pair {
            front: Secret::new("front_Tq9mZk4Lw2".into()),
            back: Secret::new("Hx3nVb8Rk5_back".into()),
            other: Secret::new("other_Jd7sWp2Yc6".into()),
        };
        let masked = hyperswitch_masking::masked_serialize(&pair).unwrap();
        assert_eq!(masked["front"], masked["back"]);
        let key = key();
        // By the recorder's form and by the walk's own: the same stand-ins.
        let recorded = stood_in(&key, &pair);
        assert_eq!(key.with_stand_ins(&pair).unwrap(), (recorded.clone(), 3));
        let text = |name: &str| recorded[name].as_str().expect("text").to_owned();
        assert!(text("front").starts_with("front_") && text("front") != "front_Tq9mZk4Lw2");
        assert!(text("back").ends_with("_back") && text("back") != "Hx3nVb8Rk5_back");
        // A strategy with no rule goes by the value's shape.
        assert_eq!(text("other"), key.text("other_Jd7sWp2Yc6"));
        // An opened secret is told by the same name.
        let opened = self::key();
        let front = opened.by_strategy("front_Tq9mZk4Lw2", std::any::type_name::<Front>());
        assert!(front.is_some_and(|front| front.starts_with("front_")));
        let back = opened.by_strategy("Hx3nVb8Rk5_back", std::any::type_name::<Back>());
        assert!(back.is_some_and(|back| back.ends_with("_back")));
        assert!(opened
            .by_strategy("other_Jd7sWp2Yc6", std::any::type_name::<Shown>())
            .is_none());
    }

    #[derive(Serialize)]
    #[serde(untagged)]
    enum Contact {
        Named { name: Secret<String> },
        Number(Secret<String>),
    }

    #[derive(Serialize)]
    #[serde(rename_all = "snake_case")]
    enum Wallet {
        Token(Secret<String>),
        Redirect { url: String },
    }

    #[derive(Serialize)]
    struct Customer {
        id: String,
        nickname: Option<Secret<String>>,
        absent: Option<Secret<String>>,
        contacts: Vec<Contact>,
        wallets: Vec<Wallet>,
        billing: Inner,
        #[serde(flatten)]
        flat: Inner,
        method: Method,
    }

    fn customer() -> Customer {
        Customer {
            id: "cus_123".into(),
            nickname: Some(Secret::new("Jay Carter".into())),
            absent: None,
            contacts: vec![
                Contact::Named {
                    name: Secret::new("Renata Okonkwo".into()),
                },
                Contact::Number(Secret::new("4155550132".into())),
            ],
            wallets: vec![
                Wallet::Token(Secret::new("wal_8Hn3KpVx2Q".into())),
                Wallet::Redirect {
                    url: "https://wallet.test/return".into(),
                },
            ],
            billing: Inner {
                token: Secret::new("tok_4Wd8ZrNq1B".into()),
                note: "billing note".into(),
            },
            flat: Inner {
                token: Secret::new("tok_9Kf2LmQx7T".into()),
                note: "plain note".into(),
            },
            method: Method::Card {
                number: StrongSecret::new("4000056655665556".into()),
                network: "Visa".into(),
            },
        }
    }

    const CUSTOMER_SECRETS: [&str; 7] = [
        "/nickname",
        "/contacts/0/name",
        "/contacts/1",
        "/wallets/0/token",
        "/billing/token",
        "/token",
        "/method/number",
    ];

    #[test]
    fn a_secret_is_found_wherever_the_type_holds_it() {
        let (key, real) = (key(), customer());
        let plain = serde_json::to_value(&real).unwrap();
        let (recorded, secrets) = key.with_stand_ins(&real).unwrap();
        assert_eq!(secrets, CUSTOMER_SECRETS.len());
        for path in CUSTOMER_SECRETS {
            let (was, now) = (plain.pointer(path), recorded.pointer(path));
            assert!(was.is_some() && now.is_some() && was != now, "{path}");
        }
        for path in [
            "/id",
            "/absent",
            "/wallets/1/redirect/url",
            "/billing/note",
            "/note",
            "/method/type",
            "/method/network",
        ] {
            assert_eq!(recorded.pointer(path), plain.pointer(path), "{path}");
        }
        // The recorder's own form of the value gets the same stand-ins.
        assert_eq!(capture_with(&key, &real), Ok(recorded));
    }

    #[test]
    fn a_secret_a_parsed_response_holds_and_nobody_opens_is_replaced_in_its_raw_body() {
        #[derive(Serialize)]
        struct PaymentIntent {
            id: String,
            client_secret: Option<Secret<String>>,
            status: String,
        }
        let parsed = PaymentIntent {
            id: "pi_3Nq8".into(),
            client_secret: Some(Secret::new("pi_3Nq8_secret_Tq9mZk4Lw2Hx3nVb".into())),
            status: "requires_action".into(),
        };
        let key = key();
        assert_eq!(key.learn_secrets(&parsed), 1);
        // The body as the connector sent it, recorded as text and as JSON.
        let body = serde_json::to_value(&parsed).unwrap();
        let mut recorded = json!({ "text": body.to_string(), "json": body });
        key.sweep(&mut recorded);
        let stand_in = key.text("pi_3Nq8_secret_Tq9mZk4Lw2Hx3nVb");
        let swept = json!({
            "id": "pi_3Nq8",
            "client_secret": stand_in,
            "status": "requires_action",
        });
        assert_eq!(
            recorded,
            json!({ "text": swept.to_string(), "json": swept })
        );
    }

    #[test]
    fn learning_a_value_s_secrets_replaces_their_copies_elsewhere() {
        let (key, real) = (key(), customer());
        assert_eq!(key.learn_secrets(&real), CUSTOMER_SECRETS.len());
        let mut unrelated = json!({
            "url": "https://api.test/v1/tokens/tok_4Wd8ZrNq1B?expand=card",
            "body": r#"{"id":"cus_123","name":"Renata Okonkwo","wallet":"wal_8Hn3KpVx2Q"}"#,
            "row": ["Jay Carter", "plain note"],
        });
        key.sweep(&mut unrelated);
        let stand_in = |text: &str| key.text(text);
        assert_eq!(
            unrelated,
            json!({
                "url": format!("https://api.test/v1/tokens/{}?expand=card", stand_in("tok_4Wd8ZrNq1B")),
                "body": format!(
                    r#"{{"id":"cus_123","name":"{}","wallet":"{}"}}"#,
                    stand_in("Renata Okonkwo"),
                    stand_in("wal_8Hn3KpVx2Q")
                ),
                "row": [stand_in("Jay Carter"), "plain note"],
            })
        );
        // A value with no secrets, and a call outside a recorded request.
        assert_eq!(key.learn_secrets(&json!({ "id": "cus_123" })), 0);
        assert_eq!(learn_secrets(&real), 0);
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
        // A secret document carried as text is kept, like one carried as JSON.
        let document = r#"{"name":"Jane Carter","age":41,"vip":true}"#;
        assert_eq!(key.text(document), document);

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
    fn a_stand_in_handed_back_is_not_taken_for_a_secret() {
        let key = key();
        let name = key.learn_text("Jane Carter");
        let line = key.learn_bytes(b"Flat 4B");
        // The recorder rebuilds what it recorded and reads it; that opens the stand-ins.
        assert_eq!(key.learn_text(&name), name);
        assert_eq!(key.learn_bytes(&line), line);
        let mut recorded = json!({ "name": "Jane Carter", "line": "Flat 4B" });
        key.sweep(&mut recorded);
        key.sweep(&mut recorded);
        assert_eq!(recorded["name"], json!(name));
        assert_eq!(recorded["line"], json!(String::from_utf8(line).unwrap()));
    }

    #[test]
    fn a_built_value_is_written_as_a_hole_and_read_back() {
        let mut holes = HashMap::new();
        let hole = hole("full_name", &["Xqob", "Zgj"]);
        holes.insert("Mira Okafor".to_owned(), hole.clone());
        let mut recorded = json!({
            "name": "Mira Okafor",
            "note": "ship to Mira Okafor, door 2",
            "other": "Mira Okafors",
        });
        fill_holes(&holes, &mut recorded);
        assert_eq!(recorded["name"], json!(hole));
        assert_eq!(recorded["note"], json!(format!("ship to {hole}, door 2")));
        assert_eq!(recorded["other"], json!("Mira Okafors"));
        // A value that is a built value twice over holds no copy of it standing alone.
        holes.insert(
            "42424242".to_owned(),
            super::hole("card_prefix_8", &["4242420000004242"]),
        );
        let mut number = json!("4242424242424242");
        fill_holes(&holes, &mut number);
        assert_eq!(number, json!("4242424242424242"));
        // Replay builds the value from the stand-ins the hole carries.
        let build =
            |closure: &str, inputs: &[String]| (closure == "full_name").then(|| inputs.join(" "));
        let text = recorded.to_string();
        let resolved = resolve_holes(&text, &build).expect("holes");
        assert!(resolved.contains("\"name\":\"Xqob Zgj\""));
        assert!(resolved.contains("ship to Xqob Zgj, door 2"));
        assert!(!resolved.contains(HOLE_OPEN));
    }

    #[derive(Serialize)]
    struct Holder {
        held: Secret<String>,
        strong: StrongSecret<String>,
        plain: String,
    }

    /// One request's record of a value joined from a plain part and a secret one, as recording
    /// leaves it and as replay writes it.
    struct Joined {
        recorded: Value,
        replayed: Value,
        /// What replay is handed: the recording with its holes resolved.
        resolved: Value,
        /// What replay builds, before its holes are written.
        rebuilt: Value,
        hole: String,
        /// The joined value as a form body writes it, after the swap.
        form: Value,
    }

    /// Runs what the code does once the secret part is learned on `key`: it opens that part,
    /// joins it to `plain`, and holds the result in secrets that are opened and captured by
    /// type. Then the request ends, and replay does the same on the stand-in.
    fn joined(
        key: &Arc<RequestKey>,
        closure: &str,
        (plain, secret): (&str, &str),
        join: fn(&str, &str) -> String,
    ) -> Joined {
        let holder = |built: &str| Holder {
            held: Secret::new(built.to_owned()),
            strong: StrongSecret::new(built.to_owned()),
            plain: plain.to_owned(),
        };
        let record = |built: &str, secret: &str, typed: Value| {
            json!({
                "whole": built,
                "text": format!("to {built}, and {built} again"),
                "typed": typed,
                "secret": secret,
                "plain": plain,
                "plain_text": format!("code {plain} only"),
            })
        };
        let built = join(plain, secret);
        key.learn(&secret.to_owned());
        key.derived(closure, &[Part::Plain(plain), Part::Secret(secret)], &built);
        key.learn(&built);
        let typed = capture_with(key, &holder(&built)).expect("captured");
        let mut recorded = record(&built, secret, typed);
        let encoded = built.replace('+', "%2B").replace('#', "%23");
        let mut form = json!(format!("shipping[phone]={encoded}&name=x"));
        let swap = Swap(Arc::clone(key));
        for value in [&mut recorded, &mut form] {
            swap.holes(value);
            swap.apply(value);
        }
        assert!(!recorded.to_string().contains(secret), "{recorded}");

        // Replay runs on what the recording holds: the secret part is its stand-in.
        let stand_in = key.learn_text(secret);
        assert_ne!(stand_in, secret);
        let rebuilt = join(plain, &stand_in);
        let hole = hole(closure, &[plain, &stand_in]);
        let holes = HashMap::from([(rebuilt.clone(), hole.clone())]);
        let typed = serde_json::to_value(holder(&rebuilt)).expect("serializes");
        let rebuilt = record(&rebuilt, &stand_in, typed);
        let mut replayed = rebuilt.clone();
        fill_holes(&holes, &mut replayed);
        let build = |name: &str, inputs: &[String]| match inputs {
            [plain, secret] if name == closure => Some(join(plain, secret)),
            _ => None,
        };
        let resolved = resolve_holes(&recorded.to_string(), &build).expect("holes");
        Joined {
            recorded,
            replayed,
            resolved: serde_json::from_str(&resolved).expect("json"),
            rebuilt,
            hole,
            form,
        }
    }

    impl Joined {
        /// Recording and replay hold the same thing in every place, the plain part as it is.
        fn check(&self, plain: &str) {
            assert_eq!(self.recorded, self.replayed);
            assert_eq!(self.resolved, self.rebuilt);
            let hole = &self.hole;
            assert_eq!(self.recorded["whole"], json!(hole));
            assert_eq!(
                self.recorded["text"],
                json!(format!("to {hole}, and {hole} again"))
            );
            assert_eq!(self.recorded["typed"]["held"], json!(hole));
            assert_eq!(self.recorded["typed"]["strong"], json!(hole));
            assert_eq!(self.recorded["typed"]["plain"], json!(plain));
            assert_eq!(self.recorded["plain"], json!(plain));
            assert_eq!(
                self.recorded["plain_text"],
                json!(format!("code {plain} only"))
            );
        }
    }

    #[test]
    fn a_phone_joined_to_its_country_code_is_a_hole_on_both_sides() {
        let key = Arc::new(key());
        let join = |code: &str, number: &str| format!("{code}{number}");
        let joined = joined(&key, "phone_with_country_code", ("+91", "9876543210"), join);
        joined.check("+91");
        assert!(!key.known.lock().unwrap().texts.contains_key("+91"));
        // The swap does not read percent-encoding: a copy written that way is kept.
        assert_eq!(joined.form, json!("shipping[phone]=%2B919876543210&name=x"));
    }

    #[test]
    fn a_phone_joined_to_its_country_code_by_a_hash_is_a_hole_on_both_sides() {
        let key = Arc::new(key());
        let join = |code: &str, number: &str| format!("{code}#{number}");
        let joined = joined(
            &key,
            "phone_with_hash_country_code",
            ("91", "9876543210"),
            join,
        );
        joined.check("91");
        assert_eq!(joined.form, json!("shipping[phone]=91%239876543210&name=x"));
    }

    #[test]
    fn an_api_key_joined_from_its_prefix_is_a_hole_on_both_sides() {
        let key = Arc::new(key());
        let random = "Zq8Lm2XyPd4RtV7nKb3HsW9cJf6GaE1uQo5TiY0zMxNwBvCr8DlSkAhUjFgIeOp2";
        // The generator learns what it made before anyone opens it.
        key.learn_computed(random.as_bytes());
        let mut generated = json!(random);
        Swap(Arc::clone(&key)).apply(&mut generated);
        assert_eq!(generated, json!(key.learn_text(random)));
        let join = |env: &str, random: &str| format!("{env}_{random}");
        let joined = joined(&key, "api_key", ("snd", random), join);
        joined.check("snd");
        assert!(!key.known.lock().unwrap().texts.contains_key("snd"));
        // Nothing in the key is percent-encoded, so a form body holds the hole too.
        let hole = &joined.hole;
        assert_eq!(joined.form, json!(format!("shipping[phone]={hole}&name=x")));
    }

    /// A masking strategy for this test: an order reference, `ord_<number>_<token>`, of which
    /// it shows `ord_<number>`.
    enum OrderRef {}

    impl hyperswitch_masking::Strategy<String> for OrderRef {
        fn fmt(value: &String, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match value.rsplit_once('_') {
                Some((shown, token)) => write!(f, "{shown}_{}", "*".repeat(token.len())),
                None => hyperswitch_masking::WithType::fmt(value, f),
            }
        }
    }

    #[derive(Serialize)]
    struct Order {
        reference: Secret<String, OrderRef>,
        same_value_other_type: Secret<String>,
        other: Secret<String>,
    }

    #[test]
    fn a_secret_gets_the_stand_in_of_its_masking_strategy() {
        stand_in_for_strategy::<OrderRef>(|real, ordinary| match real.rsplit_once('_') {
            Some((shown, token)) => format!("{shown}_{}", ordinary(token)),
            None => ordinary(real),
        });
        let key = key();
        let order = Order {
            reference: Secret::new("ord_1042_Tq9mZk4Lw2".into()),
            same_value_other_type: Secret::new("ord_1042_Tq9mZk4Lw2".into()),
            other: Secret::new("ord_7_Abcdefgh".into()),
        };
        let recorded = stood_in(&key, &order);
        let reference = recorded["reference"].as_str().expect("text").to_owned();
        // The part the type's code reads is kept, and only the rest is replaced.
        assert!(reference.starts_with("ord_1042_"), "{reference}");
        assert_ne!(reference, "ord_1042_Tq9mZk4Lw2");
        assert_eq!(reference.len(), "ord_1042_Tq9mZk4Lw2".len());
        // A later copy of the same value under another type gets the same stand-in.
        assert_eq!(recorded["same_value_other_type"], recorded["reference"]);
        // A secret of the default strategy is replaced as a whole.
        assert!(!recorded["other"]
            .as_str()
            .expect("text")
            .starts_with("ord_7_"));
        // A plain copy, anywhere in what the request records, gets it too when the request ends.
        let mut plain_copies = json!({
            "row": "ord_1042_Tq9mZk4Lw2",
            "query": "/orders?reference=ord_1042_Tq9mZk4Lw2&page=1",
        });
        key.sweep(&mut plain_copies);
        assert_eq!(plain_copies["row"], json!(reference));
        assert_eq!(
            plain_copies["query"],
            json!(format!("/orders?reference={reference}&page=1"))
        );

        // An address: the part after the `@`, used on its own, is replaced with it.
        enum Address {}
        impl hyperswitch_masking::Strategy<String> for Address {
            fn fmt(value: &String, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                match value.split_once('@') {
                    Some((user, domain)) => write!(f, "{}@{domain}", "*".repeat(user.len())),
                    None => hyperswitch_masking::WithType::fmt(value, f),
                }
            }
        }
        stand_in_for_strategy::<Address>(|real, ordinary| ordinary(real));
        let address = String::from("jane.carter@example.org");
        let stand_in = key
            .by_strategy(&address, std::any::type_name::<Address>())
            .expect("a strategy with a stand-in");
        let mut domain = json!("example.org");
        key.sweep(&mut domain);
        assert_eq!(
            Some(domain.as_str().expect("text")),
            stand_in.split_once('@').map(|(_, d)| d)
        );

        // The same when the secret is opened, not recorded by type.
        let other_request = RequestKey::random().expect("key");
        let opened = String::from("ord_1042_Tq9mZk4Lw2");
        let strategy = std::any::type_name::<OrderRef>();
        assert!(other_request.by_strategy(&opened, strategy).is_some());
        let mut row = json!("ord_1042_Tq9mZk4Lw2");
        other_request.sweep(&mut row);
        assert!(row.as_str().expect("text").starts_with("ord_1042_"));
        assert_ne!(row, json!("ord_1042_Tq9mZk4Lw2"));
    }

    #[test]
    fn a_lock_whose_holder_panicked_still_stands_in() {
        let key = Arc::new(key());
        let stand_in = key.learn_text("jane.doe@example.com");
        let poisoner = Arc::clone(&key);
        let _ = std::thread::spawn(move || {
            let _known = poisoner.known.lock();
            panic!("poison the lock");
        })
        .join();
        assert!(key.known.0.is_poisoned());
        let mut value = serde_json::json!({ "note": "sent to jane.doe@example.com today" });
        key.sweep(&mut value);
        assert_eq!(
            value.get("note"),
            Some(&Value::String(format!("sent to {stand_in} today")))
        );
    }

    #[test]
    fn a_state_key_holds_the_stand_in_of_each_secret_in_it() {
        let key = Arc::new(key());
        let stand_in = key.learn_text("merchant_1700000000");
        let swap = Swap(Arc::clone(&key));
        let row = |merchant: &str| {
            deja::StateKey::DbRow {
                table: "payment_intent".to_owned(),
                key: vec![
                    ("payment_id".to_owned(), "pay_1".to_owned()),
                    ("merchant_id".to_owned(), merchant.to_owned()),
                ],
            }
            .to_wire()
        };
        let query = deja::StateKey::DbQuery {
            table: "payment_intent".to_owned(),
            fingerprint: "00ff".to_owned(),
        }
        .to_wire();

        assert_eq!(
            swap.state_key("public:lock_merchant_1700000000_pay_1"),
            format!("public:lock_{stand_in}_pay_1")
        );
        assert_eq!(swap.state_key(&row("merchant_1700000000")), row(&stand_in));
        assert_eq!(swap.state_key(&query), query);
        assert_eq!(swap.state_key("public:lock_pay_1"), "public:lock_pay_1");
    }

    /// A masking strategy for this test whose stand-in panics.
    enum Panics {}

    impl hyperswitch_masking::Strategy<String> for Panics {
        fn fmt(value: &String, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "panics_test:{}", value.len())
        }
    }

    #[test]
    fn a_panic_while_standing_in_withholds_the_request() {
        stand_in_for_strategy::<Panics>(|_, _| panic!("a stand-in that panics"));
        let _recording = deja::test_support::recording_correlation("req_panic_test");
        let _guard = begin("req_panic_test").expect("guard");
        assert!(swap_for("req_panic_test").is_ok());
        let secret: Secret<String, Panics> = Secret::new("jane.doe@example.com".into());
        let mut recorded = json!("jane.doe@example.com");
        assert_eq!(
            stand_in_place(&secret, &mut recorded),
            Err(CaptureError::Panicked)
        );
        assert_eq!(swap_for("req_panic_test").err(), Some(Withheld::Panicked));
        // A later reason does not replace the first.
        withhold("req_panic_test", Withheld::HeldCap);
        assert_eq!(swap_for("req_panic_test").err(), Some(Withheld::Panicked));
        assert_eq!(
            swap_for("req_no_such_request").err(),
            Some(Withheld::NoStandIns)
        );
    }

    #[test]
    fn a_withheld_reason_is_written_as_it_always_was() {
        let written = [
            Withheld::NoStandIns,
            Withheld::Panicked,
            Withheld::KnownCap,
            Withheld::HeldCap,
            Withheld::StandInUnparsed,
        ]
        .map(Withheld::as_str);
        assert_eq!(
            written,
            [
                "no_stand_ins",
                "panic",
                "known_cap",
                "held_cap",
                "stand_in_unparsed"
            ]
        );
    }

    #[test]
    fn a_request_past_the_known_cap_is_withheld() {
        let _guard = begin("req_known_cap").expect("guard");
        let key = KEYS
            .read()
            .unwrap()
            .get("req_known_cap")
            .map(|(key, _)| Arc::clone(key))
            .unwrap();
        key.known.lock().unwrap().size = KNOWN_CAP - 8;
        assert!(swap_for("req_known_cap").is_ok());
        assert_ne!(
            key.learn_text("jane.doe@example.com"),
            "jane.doe@example.com"
        );
        let known = key.known.lock().unwrap();
        assert!(known.texts.is_empty() && known.size <= KNOWN_CAP);
        drop(known);
        assert_eq!(swap_for("req_known_cap").err(), Some(Withheld::KnownCap));
    }

    #[test]
    fn a_document_keeps_what_the_request_shows_in_the_clear() {
        #[derive(Serialize)]
        struct Details {
            contact: Secret<String>,
            website: String,
            about: String,
        }
        #[derive(Serialize)]
        struct Merchant {
            details: Details,
            owner: Secret<String>,
        }
        // `about` is plain in one place and secret in another: secret wins.
        let merchant = Merchant {
            details: Details {
                contact: Secret::new("Jane Carter".into()),
                website: "www.example-shop.com".into(),
                about: "Renata Okonkwo".into(),
            },
            owner: Secret::new("Renata Okonkwo".into()),
        };
        let plain = serde_json::to_value(&merchant).unwrap();
        let document = plain["details"].clone();
        let typed = Typed::of(&merchant).unwrap();
        let key = key();
        key.known
            .lock()
            .unwrap()
            .remember_plain(&typed, &typed.shape);
        let mut body = plain.clone();
        key.replace_raw(&mut body, &typed, &typed.shape);
        let mut recorded = json!({ "body": body["details"], "stored": document });
        key.learn(&document);
        key.sweep(&mut recorded);
        assert_eq!(recorded["body"], recorded["stored"]);
        assert_eq!(recorded["stored"]["website"], json!("www.example-shop.com"));
        assert_ne!(recorded["stored"]["contact"], json!("Jane Carter"));
        assert_ne!(recorded["stored"]["about"], json!("Renata Okonkwo"));

        // A request that only reads the document has no type for it: all of it is replaced.
        let reader = self::key();
        reader.learn(&document);
        let mut read = document.clone();
        reader.sweep(&mut read);
        assert_ne!(read["website"], document["website"]);
    }

    #[test]
    fn a_secret_document_counts_toward_the_known_cap() {
        let key = key();
        key.learn(&json!({ "name": "Jane Carter" }));
        let used = key.known.lock().unwrap().size;
        assert!(used > 0);
        key.known.lock().unwrap().size = KNOWN_CAP - 8;
        key.learn(&json!({ "name": "Renata Okonkwo" }));
        let known = key.known.lock().unwrap();
        assert_eq!(known.documents.len(), 1);
        assert_eq!(known.withheld, Some(Withheld::KnownCap));
    }

    #[test]
    fn an_opened_secret_is_told_by_its_type() {
        let text = |value: &dyn std::any::Any| match Opened::of(value) {
            Some(Opened::Text(text)) => Some(text.to_owned()),
            _ => None,
        };
        let bytes = |value: &dyn std::any::Any| match Opened::of(value) {
            Some(Opened::Bytes(bytes)) => Some(bytes.to_vec()),
            _ => None,
        };
        let document = |value: &dyn std::any::Any| match Opened::of(value) {
            Some(Opened::Document(document)) => Some(document.clone()),
            _ => None,
        };
        let jane = || Some("jane".to_owned());
        assert_eq!(text(&"jane".to_owned()), jane());
        assert_eq!(text(&jane()), jane());
        assert_eq!(text(&json!("jane")), jane());
        assert_eq!(text(&Some(json!("jane"))), jane());
        assert_eq!(bytes(&vec![1_u8, 2]), Some(vec![1, 2]));
        assert_eq!(bytes(&Some(vec![1_u8, 2])), Some(vec![1, 2]));
        for real in [json!({ "name": "jane" }), json!(["jane"])] {
            assert_eq!(document(&real), Some(real.clone()));
            assert_eq!(document(&Some(real.clone())), Some(real));
        }
        // An absent secret, JSON that is neither text nor a document, and any other type.
        assert!(Opened::of(&None::<String>).is_none());
        assert!(Opened::of(&None::<Vec<u8>>).is_none());
        assert!(Opened::of(&None::<Value>).is_none());
        for other in [json!(41), json!(true), Value::Null] {
            assert!(Opened::of(&other).is_none());
        }
        assert!(Opened::of(&41_u32).is_none());
        assert!(Opened::of(&"jane").is_none());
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
        let typed = Typed::of(&payment()).unwrap();
        // As it arrived: one field the type has no place for, and fewer fields than the type.
        let arrived = serde_json::json!({
            "id": "pay_123",
            "email": "Jane.Carter@Example.com",
            "unknown_to_the_type": "kept",
            "metadata": { "name": "Jane Carter", "vip": true, "age": 41 },
            "method": { "type": "card", "number": "4000056655665556", "network": "Visa" },
        });
        let mut raw = arrived.clone();
        key.replace_raw(&mut raw, &typed, &typed.shape);
        for path in [
            "/id",
            "/unknown_to_the_type",
            "/method/type",
            "/method/network",
            "/metadata",
        ] {
            assert_eq!(raw.pointer(path), arrived.pointer(path), "{path}");
        }
        for path in ["/email", "/method/number"] {
            assert_ne!(raw.pointer(path), arrived.pointer(path), "{path}");
        }
        // The same value gets the same stand-in as in the typed form.
        assert_eq!(
            raw.pointer("/email"),
            stood_in(&key, &payment()).pointer("/email")
        );
    }

    #[test]
    fn a_copy_of_a_secret_the_request_has_met_is_replaced() {
        let key = key();
        // Met by type, and met by being opened.
        stood_in(&key, &payment());
        key.learn(&String::from("Deja Saved Card"));
        // A word inside a secret document is not a secret wherever else it appears.
        key.secret(&mut serde_json::json!({ "currency": "USDOLLAR", "kind": ["cardtype"] }));
        key.learn(&serde_json::json!({ "currency": "USDOLLAR" }));
        let mut value = serde_json::json!({
            "payment_method_data": { "card": { "card_holder_name": "Jane.Carter@Example.com", "card_network": "Visa" } },
            "note": "sent to Jane.Carter@Example.com today",
            "inside_a_word": "xJane.Carter@Example.comx",
            "nick": "Deja Saved Card",
            "short": "737",
            "currency": "USDOLLAR",
            "kind": "cardtype",
            "bytes": "Jane.Carter@Example.com".bytes().collect::<Vec<u8>>(),
        });
        let before = value.clone();
        key.sweep(&mut value);
        let email = key.text("Jane.Carter@Example.com");
        assert_eq!(
            value.pointer("/payment_method_data/card/card_holder_name"),
            Some(&Value::String(email.clone()))
        );
        assert_eq!(
            value.pointer("/payment_method_data/card/card_network"),
            before.pointer("/payment_method_data/card/card_network")
        );
        assert_eq!(
            value.get("note"),
            Some(&Value::String(format!("sent to {email} today")))
        );
        assert_eq!(value.get("inside_a_word"), before.get("inside_a_word"));
        assert_eq!(
            value.get("nick"),
            Some(&Value::String(key.text("Deja Saved Card")))
        );
        assert_eq!(value.get("short"), before.get("short"));
        assert_eq!(value.get("currency"), before.get("currency"));
        assert_eq!(value.get("kind"), before.get("kind"));
        let bytes: Vec<u8> = value
            .get("bytes")
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .filter_map(|b| u8::try_from(b.as_u64()?).ok())
            .collect();
        assert_eq!(bytes, email.into_bytes());
    }

    #[test]
    fn an_ip_address_stays_an_ip_address() {
        let key = key();
        for address in ["127.0.0.1", "203.0.113.77", "2001:db8::1"] {
            let stand_in = key.text(address);
            assert!(
                stand_in.parse::<std::net::IpAddr>().is_ok(),
                "{address} -> {stand_in}"
            );
            assert_ne!(stand_in, address);
            assert_eq!(stand_in, key.text(address));
        }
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

    /// A cached record is JSON in a Redis value, and an encrypted field in it is a list of
    /// bytes: the field is inside a list of bytes inside JSON inside a list of bytes. A secret
    /// is replaced at any such depth, as the plain copy of it is, and nothing else changes.
    #[test]
    fn a_secret_is_replaced_at_any_depth_of_encoding() {
        let key = key();
        let cipher = b"v1:YSBtYWRlLXVwIGNpcGhlcnRleHQsIGZvciBhIHRlc3Qgb25seQ==".to_vec();
        let stand_in = key.learn_bytes(&cipher);
        assert_ne!(cipher, stand_in);
        let hex = |bytes: &[u8]| -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() };
        let record = |cipher: &[u8]| {
            json!({
                "merchant_id": "m_1",
                "merchant_name": { "inner": cipher, "encrypted": cipher },
                "column": hex(cipher),
                "ids": [790, 12, 7],
                "bytes": [1, 2, 3, 4, 5, 6, 7, 8],
                "note": json!({ "name": { "inner": cipher } }).to_string(),
            })
        };
        let cached = |cipher: &[u8]| json!({ "BulkString": record(cipher).to_string().as_bytes() });
        let mut recorded = cached(&cipher);
        key.sweep(&mut recorded);
        assert_eq!(recorded, cached(&stand_in));

        // A record that holds no secret is kept to the byte, spaces included.
        let plain = json!({ "BulkString": b"{ \"ids\": [1, 2, 3, 4, 5, 6, 7, 8] }".to_vec() });
        let mut recorded = plain.clone();
        key.sweep(&mut recorded);
        assert_eq!(recorded, plain);
    }

    /// A card sent to a vault is signed, the signed text is encrypted, and both are cut at `.`
    /// and written part by part; the reply comes back the same way. What the recording holds
    /// for each step must be what replay, which is handed the recorded result of the step
    /// before, passes to it: a lookup that misses runs the algorithm on stand-ins.
    #[test]
    fn a_text_cut_into_parts_is_replaced_alike_whole_and_in_parts() {
        use base64::Engine;
        let engine = base64::engine::general_purpose::URL_SAFE_NO_PAD;
        let bytes = |text: &str| json!(text.as_bytes());
        let text_of = |value: &Value| -> String {
            let bytes = as_bytes(value.as_array().expect("bytes")).expect("bytes");
            String::from_utf8(bytes).expect("text")
        };
        let key = key();
        // The card, met by type in the request.
        let number = key.learn_text("4000056655665556");
        let month = key.learn_text("07");
        let holder = key.learn_text("Renata Okonkwo");
        let card = |number: &str, month: &str, holder: &str| {
            format!(
                r#"{{"merchant_id":"m_1","card":{{"card_number":"{number}","card_exp_month":"{month}","name_on_card":"{holder}","card_isin":"400005"}}}}"#
            )
        };
        let real_card = card("4000056655665556", "07", "Renata Okonkwo");

        // Signing: the card goes in, a signed text of three parts comes out.
        let signed = format!(
            "{}.{}.{}",
            engine.encode(r#"{"alg":"RS256","kid":"1"}"#),
            engine.encode(&real_card),
            engine.encode([7_u8, 200, 13, 91, 255, 0, 64, 129, 33, 250, 17, 99]),
        );
        key.learn_computed(signed.as_bytes());
        key.learn_parts(&signed, '.');
        let mut sign_input = bytes(&real_card);
        let mut sign_output = bytes(&signed);
        key.sweep(&mut sign_input);
        key.sweep(&mut sign_output);
        // Replay builds the card from the recorded request, which holds the stand-ins.
        assert_eq!(text_of(&sign_input), card(&number, &month, &holder));
        let signed_stand_in = text_of(&sign_output);
        let signed_parts: Vec<&str> = signed_stand_in.split('.').collect();
        assert_eq!(signed_parts.len(), 3);

        // Encrypting: the signed text goes in as three fields, five parts come out.
        let fields = |parts: &[&str]| {
            format!(
                r#"{{"header":"{}","payload":"{}","signature":"{}"}}"#,
                parts.first().expect("header"),
                parts.get(1).expect("payload"),
                parts.get(2).expect("signature"),
            )
        };
        let real_signed_parts: Vec<&str> = signed.split('.').collect();
        let mut encrypt_input = bytes(&fields(&real_signed_parts));
        key.sweep(&mut encrypt_input);
        assert_eq!(text_of(&encrypt_input), fields(&signed_parts));
        let encrypted = format!(
            "{}.{}.{}.{}.{}",
            engine.encode(r#"{"enc":"A256GCM","typ":"JWT","alg":"RSA-OAEP-256"}"#),
            engine.encode([9_u8; 48]),
            engine.encode([3_u8, 141, 59, 26, 53, 58, 97, 93, 238, 46, 26, 43]),
            engine.encode([201_u8, 4, 77, 190, 12, 8, 250, 63, 91, 118, 5, 222, 140, 31]),
            engine.encode([88_u8, 1, 240, 16, 73, 199, 34, 250, 6, 111, 45, 180, 9, 67, 22, 130]),
        );
        key.learn_computed(encrypted.as_bytes());
        key.learn_parts(&encrypted, '.');
        let mut encrypt_output = bytes(&encrypted);
        key.sweep(&mut encrypt_output);
        let encrypted_stand_in = text_of(&encrypt_output);
        let sent = |whole: &str| {
            let parts: Vec<&str> = whole.split('.').collect();
            json!({
                "header": parts.first(), "encryptedKey": parts.get(1), "iv": parts.get(2),
                "encryptedPayload": parts.get(3), "tag": parts.get(4),
            })
        };
        // The request the recording holds is the one replay sends.
        let mut request = sent(&encrypted);
        key.sweep(&mut request);
        assert_eq!(request, sent(&encrypted_stand_in));

        // The reply: five fields nothing in the code opens, joined and decrypted.
        let reply = format!(
            "{}.{}.{}.{}.{}",
            engine.encode(r#"{"alg":"RSA-OAEP-256","enc":"A256GCM"}"#),
            engine.encode([5_u8; 48]),
            engine.encode([61_u8, 2, 190, 44, 7, 250, 13, 99, 180, 31, 6, 77]),
            engine.encode([14_u8, 233, 90, 1, 67, 200, 45, 8, 119, 250, 36, 72, 5, 161]),
            engine.encode([250_u8, 9, 31, 144, 2, 78, 201, 66, 13, 5, 190, 27, 108, 44, 3, 91]),
        );
        key.learn_parts(&reply, '.');
        let mut reply_body = sent(&reply);
        let mut decrypt_input = bytes(&reply);
        key.sweep(&mut reply_body);
        key.sweep(&mut decrypt_input);
        let joined = |body: &Value| {
            ["header", "encryptedKey", "iv", "encryptedPayload", "tag"]
                .map(|field| body[field].as_str().expect("part").to_owned())
                .join(".")
        };
        assert_eq!(text_of(&decrypt_input), joined(&reply_body));
        assert_ne!(reply_body, sent(&reply));

        // What decrypting gives is a signed text again, as three fields, then checked whole.
        let reply_signed = format!(
            "{}.{}.{}",
            engine.encode(r#"{"alg":"RS256"}"#),
            engine.encode(&real_card),
            engine.encode([77_u8, 3, 250, 18, 164, 9, 31, 200, 5, 66, 143, 12]),
        );
        key.learn_parts(&reply_signed, '.');
        let reply_signed_parts: Vec<&str> = reply_signed.split('.').collect();
        let mut decrypt_output = bytes(&fields(&reply_signed_parts));
        let mut verify_input = bytes(&reply_signed);
        let mut verify_output = bytes(&real_card);
        key.sweep(&mut decrypt_output);
        key.sweep(&mut verify_input);
        key.sweep(&mut verify_output);
        let decrypted: Value = serde_json::from_str(&text_of(&decrypt_output)).expect("fields");
        let rejoined = ["header", "payload", "signature"]
            .map(|field| decrypted[field].as_str().expect("part").to_owned())
            .join(".");
        assert_eq!(text_of(&verify_input), rejoined);
        assert_eq!(text_of(&verify_output), card(&number, &month, &holder));

        // The card is in none of it, as it is or under the base64 of a part.
        for recorded in [
            &sign_input,
            &sign_output,
            &encrypt_input,
            &encrypt_output,
            &decrypt_input,
            &decrypt_output,
            &verify_input,
            &verify_output,
        ] {
            let text = text_of(recorded);
            let mut texts = vec![text.clone()];
            texts.extend(
                text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
                    .filter_map(|part| String::from_utf8(engine.decode(part).ok()?).ok()),
            );
            for text in texts {
                assert!(!text.contains("4000056655665556"), "{text}");
                assert!(!text.contains("Renata Okonkwo"), "{text}");
            }
        }
    }

    #[test]
    fn a_secret_document_is_replaced_whole_by_the_swap() {
        use base64::Engine;
        let key = key();
        let document = json!({
            "email": "jane.doe@example.com",
            "name": "Jane Carter",
            "country": "US",
            "age": 41,
            "tags": ["vip", "gold-tier"],
        });
        // A text in it is also a secret on its own, so the text sweep would otherwise change it
        // before the document is found.
        let email = key.learn_text("jane.doe@example.com");
        key.secret(&mut document.clone());
        let stand_in = key.known.lock().unwrap().documents[&document_hash(&document)].clone();
        assert_eq!(stand_in["email"], json!(email));
        assert_eq!(stand_in["name"], json!(key.text("Jane Carter")));
        assert_eq!(stand_in["country"], json!("US"));
        assert_eq!(stand_in["age"], json!(41));
        assert_eq!(stand_in["tags"][1], json!(key.text("gold-tier")));

        let encoded = base64::engine::general_purpose::STANDARD.encode(document.to_string());
        let mut recorded = json!({
            "json": document,
            "text": document.to_string(),
            "base64": encoded,
            "bytes": document.to_string().as_bytes(),
        });
        key.sweep(&mut recorded);
        assert_eq!(recorded["json"], stand_in);
        assert_eq!(recorded["text"], json!(stand_in.to_string()));
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(recorded["base64"].as_str().unwrap())
            .unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&decoded).unwrap(), stand_in);
        assert_eq!(recorded["bytes"], json!(stand_in.to_string().as_bytes()));
        // A word in the document is not a secret anywhere else.
        let mut word = json!({ "name": "Jane Carter" });
        key.sweep(&mut word);
        assert_eq!(word, json!({ "name": "Jane Carter" }));
    }

    #[test]
    fn a_short_value_an_algorithm_computed_is_replaced_where_it_is_a_whole_value() {
        let key = key();
        // A decrypted postcode.
        key.learn_computed(b"90210");
        let stand_in = key.text("90210");
        assert_ne!(stand_in, "90210");
        let mut recorded = json!({
            "result": b"90210",
            "text": "90210",
            "inside": "order 90210 shipped",
        });
        key.sweep(&mut recorded);
        assert_eq!(recorded["result"], json!(stand_in.as_bytes()));
        assert_eq!(recorded["text"], json!(stand_in));
        assert_eq!(recorded["inside"], json!("order 90210 shipped"));

        // Short bytes that are not text are not remembered, as before.
        let key = self::key();
        key.learn_computed(&[0xff, 0xfe, 0x00, 0x01]);
        let known = key.known.lock().unwrap();
        assert!(known.texts.is_empty() && known.bytes.is_empty());
    }

    #[test]
    fn a_secret_document_carried_as_text_is_replaced_however_it_is_spelt() {
        use base64::Engine;
        let engine = base64::engine::general_purpose::STANDARD;
        let compact = r#"{"name":"Jane Carter","note":"flat 4/b","age":41}"#;
        let spelt = [
            compact.to_owned(),
            r#"{ "name": "Jane Carter", "note": "flat 4/b", "age": 41 }"#.to_owned(),
            r#"{"name":"Jane \u0043arter","note":"flat 4\/b","age":41}"#.to_owned(),
            format!("\n  {compact}\n"),
        ];
        // Met as text, as bytes and as base64.
        let learn: [fn(&RequestKey, &str); 3] = [
            |key, text| drop(key.learn_text(text)),
            |key, text| drop(key.learn_bytes(text.as_bytes())),
            |key, text| {
                drop(key.learn_text(&base64::engine::general_purpose::STANDARD.encode(text)))
            },
        ];
        for (text, learn) in spelt
            .iter()
            .flat_map(|text| learn.map(|learn| (text, learn)))
        {
            let key = key();
            learn(&key, text);
            let known = key.known.lock().unwrap();
            assert!(
                known.texts.is_empty() && known.bytes.is_empty() && known.given.is_empty(),
                "{text}"
            );
            drop(known);
            let stand_in = json!({
                "name": key.text("Jane Carter"),
                "note": key.text("flat 4/b"),
                "age": 41,
            })
            .to_string();
            let mut recorded = json!({
                "text": text,
                "bytes": text.as_bytes(),
                "base64": engine.encode(text),
            });
            key.sweep(&mut recorded);
            assert_eq!(recorded["text"], json!(stand_in), "{text}");
            assert_eq!(recorded["bytes"], json!(stand_in.as_bytes()), "{text}");
            assert_eq!(
                recorded["base64"],
                json!(engine.encode(&stand_in)),
                "{text}"
            );
        }
        // A list of bytes written as JSON is not a document: it has a stand-in of its own.
        let key = key();
        let bytes = "[ 74, 97, 110, 101, 32, 67, 97, 114, 116, 101, 114 ]";
        let stand_in = key.learn_text(bytes);
        assert_eq!(
            stand_in,
            json!(key.text("Jane Carter").as_bytes()).to_string()
        );
        let mut recorded = json!({ "text": bytes });
        key.sweep(&mut recorded);
        assert_eq!(recorded["text"], json!(stand_in));
    }

    #[test]
    fn a_short_secret_is_found_in_json_text_with_leading_white_space() {
        let key = key();
        let cvc = key.learn_text("737");
        assert_ne!(cvc, "737");
        // A short secret is replaced only as the whole of a value, which reading the JSON finds.
        let body = |cvc: &str| json!({ "cvc": cvc, "note": "order 737 shipped" });
        let inside = |cvc: &str| json!({ "body": format!("\t{}", body(cvc)) });
        let mut recorded = json!({
            "text": format!("\n  {}\n", body("737")),
            "inside": format!(" {}", inside("737")),
        });
        key.sweep(&mut recorded);
        assert_eq!(recorded["text"], json!(body(&cvc).to_string()));
        let swept = json!({ "body": body(&cvc).to_string() });
        assert_eq!(recorded["inside"], json!(swept.to_string()));
    }

    #[test]
    fn a_json_text_inside_a_secret_document_is_replaced_too() {
        let key = key();
        let inside = json!({ "name": "Jane Carter", "age": 41 });
        let twice = json!({ "blob": inside.to_string() });
        let document = json!({
            "blob": inside.to_string(),
            "spaced": r#"{ "name": "Jane Carter", "age": 41 }"#,
            "twice": twice.to_string(),
            "note": "Renata Okonkwo",
        });
        key.learn(&document);
        let stand_in = json!({ "name": key.text("Jane Carter"), "age": 41 });
        let mut recorded = json!({ "row": document, "alone": inside });
        key.sweep(&mut recorded);
        let row = &recorded["row"];
        assert_eq!(row["blob"], json!(stand_in.to_string()));
        assert_eq!(row["spaced"], json!(stand_in.to_string()));
        let twice = json!({ "blob": stand_in.to_string() });
        assert_eq!(row["twice"], json!(twice.to_string()));
        assert_eq!(row["note"], json!(key.text("Renata Okonkwo")));
        // The document in the text is met as one, and replaced alike on its own.
        assert_eq!(recorded["alone"], stand_in);
        // A text met on its own is still left to the swap as it is spelt.
        assert_eq!(key.text(&inside.to_string()), inside.to_string());
    }

    #[test]
    fn a_plain_document_that_shares_a_key_name_is_kept() {
        let key = key();
        key.learn(&json!({ "name": "Jane Carter", "city": "London" }));
        let plain = json!({ "name": "Acme Ltd", "city": "London" });
        let mut recorded = json!({ "json": plain, "text": plain.to_string() });
        let before = recorded.clone();
        key.sweep(&mut recorded);
        assert_eq!(recorded, before);
    }

    #[test]
    fn a_secret_document_inside_a_payload_is_replaced_and_the_rest_kept() {
        let key = key();
        let details = json!({ "contact": "Renata Okonkwo", "vat": "GB123456789" });
        key.learn(&details);
        let stand_in = key.known.lock().unwrap().documents[&document_hash(&details)].clone();
        assert_ne!(stand_in, details);
        let payload = |details: &Value| {
            json!({
                "merchant_id": "m_1",
                "amount": 6540,
                "merchant_details": details,
                "note": "plain note",
            })
        };
        let mut recorded =
            json!({ "row": payload(&details), "body": payload(&details).to_string() });
        key.sweep(&mut recorded);
        assert_eq!(recorded["row"], payload(&stand_in));
        assert_eq!(recorded["body"], json!(payload(&stand_in).to_string()));
    }

    #[test]
    fn a_secret_document_keeps_its_first_stand_in() {
        let key = key();
        let document = json!({ "name": "Jane Carter", "currency": "USD", "age": 41 });
        key.learn(&document);
        let first = document_stand_in(&key.known.lock().unwrap(), &document).expect("met");
        // A text in it later gets a stand-in of its own, as a masking strategy gives one.
        key.known
            .lock()
            .unwrap()
            .remember_text("Jane Carter", "Qwer Tyuiop");
        key.secret(&mut document.clone());
        assert_eq!(
            document_stand_in(&key.known.lock().unwrap(), &document),
            Some(first.clone())
        );
        let mut recorded = json!({ "json": document, "text": document.to_string() });
        key.sweep(&mut recorded);
        assert_eq!(
            recorded,
            json!({ "json": first, "text": first.to_string() })
        );
    }

    /// A connector's keys as a secret document holds them: the tag says which keys they are.
    #[derive(Debug, Serialize, serde::Deserialize)]
    #[serde(tag = "auth_type")]
    enum Auth {
        HeaderKey {
            api_key: Secret<String>,
        },
        BodyKey {
            api_key: Secret<String>,
            key1: Secret<String>,
        },
    }

    fn body_key() -> (Value, Auth) {
        let document = json!({
            "auth_type": "BodyKey",
            "api_key": "sk_live_9Kf2LmQx7T",
            "key1": "merchant-4411",
        });
        let auth = serde_json::from_value(document.clone()).expect("parses");
        (document, auth)
    }

    #[test]
    fn a_parsed_document_keeps_what_its_type_does_not_mark_secret() {
        let _recording = deja::test_support::recording_correlation("req_parsed_auth");
        let _guard = begin("req_parsed_auth").expect("guard");
        let (document, auth) = body_key();
        // Neither secret is opened: the type alone says which values they are.
        parsed_in_request(&document, &auth);
        let mut recorded = json!({ "row": document, "text": document.to_string() });
        swap_for("req_parsed_auth")
            .expect("swap")
            .apply(&mut recorded);
        let row = recorded["row"].clone();
        assert_eq!(row["auth_type"], json!("BodyKey"));
        assert_ne!(row["api_key"], document["api_key"]);
        assert_ne!(row["key1"], document["key1"]);
        assert_eq!(recorded["text"], json!(row.to_string()));
        // Replay parses the recorded document as it is.
        assert!(matches!(
            serde_json::from_value(row),
            Ok(Auth::BodyKey { .. })
        ));
    }

    #[test]
    fn a_document_is_parsed_whether_it_is_opened_before_or_after() {
        for opened_first in [true, false] {
            let key = key();
            let (document, auth) = body_key();
            if opened_first {
                key.learn(&document);
            }
            assert_eq!(key.parsed_document(&document, &auth), []);
            // Opened again, as code does each time it reads the secret.
            key.learn(&document);
            let mut recorded = document.clone();
            key.sweep(&mut recorded);
            assert_eq!(
                recorded,
                json!({
                    "auth_type": "BodyKey",
                    "api_key": key.text("sk_live_9Kf2LmQx7T"),
                    "key1": key.text("merchant-4411"),
                }),
                "opened first: {opened_first}"
            );
            assert!(key.known.lock().unwrap().documents.is_empty());
        }
        // Opened and read as no type: all of it is replaced, the tag too.
        let reader = key();
        let (document, _) = body_key();
        reader.learn(&document);
        let mut recorded = document.clone();
        reader.sweep(&mut recorded);
        for name in ["auth_type", "api_key", "key1"] {
            assert_ne!(recorded[name], document[name], "{name}");
        }
    }

    #[test]
    fn a_document_read_as_two_types_has_the_secrets_of_both_replaced() {
        #[derive(Serialize, serde::Deserialize)]
        struct First {
            api_key: Secret<String>,
        }
        #[derive(Serialize, serde::Deserialize)]
        struct Second {
            key1: Secret<String>,
        }
        let key = key();
        let (document, _) = body_key();
        key.learn(&document);
        let first: First = serde_json::from_value(document.clone()).unwrap();
        key.parsed_document(&document, &first);
        let second: Second = serde_json::from_value(document.clone()).unwrap();
        key.parsed_document(&document, &second);
        let mut recorded = document.clone();
        key.sweep(&mut recorded);
        // Neither type has a field for the tag.
        assert_ne!(recorded["auth_type"], document["auth_type"]);
        assert_ne!(recorded["api_key"], document["api_key"]);
        assert_ne!(recorded["key1"], document["key1"]);
    }

    #[test]
    fn a_part_of_a_parsed_document_no_type_has_a_field_for_keeps_its_stand_in() {
        #[derive(Serialize, serde::Deserialize)]
        struct Narrow {
            prefix: Secret<String>,
        }
        #[derive(Serialize, serde::Deserialize)]
        struct Wider {
            prefix: Secret<String>,
            unread_key: String,
        }
        let document = json!({
            "prefix": "sk_live_9Kf2LmQx7T",
            "unread_key": "whsec_4Tz8QpLm2Xc9",
            "owner": { "name": "Renata Okonkwo", "age": 41 },
        });
        // The document as the swap writes it, alone and inside text.
        let swept = |key: &RequestKey| {
            let body = |details: &Value| json!({ "id": "m_1", "details": details }).to_string();
            let mut recorded = json!({
                "row": document,
                "text": document.to_string(),
                "body": body(&document),
            });
            key.sweep(&mut recorded);
            let row = recorded["row"].clone();
            assert_eq!(recorded["text"], json!(row.to_string()));
            assert_eq!(recorded["body"], json!(body(&row)));
            row
        };
        for opened_first in [true, false] {
            let key = key();
            if opened_first {
                key.learn(&document);
            }
            let narrow: Narrow = serde_json::from_value(document.clone()).unwrap();
            assert_eq!(key.parsed_document(&document, &narrow), []);
            if !opened_first {
                // Not opened as a secret, the rest is as plain as JSON no type reads.
                let row = swept(&key);
                assert_ne!(row["prefix"], document["prefix"]);
                assert_eq!(row["unread_key"], document["unread_key"]);
                assert_eq!(row["owner"], document["owner"]);
            }
            key.learn(&document);
            let stand_in = json!({
                "prefix": key.text("sk_live_9Kf2LmQx7T"),
                "unread_key": key.text("whsec_4Tz8QpLm2Xc9"),
                "owner": { "name": key.text("Renata Okonkwo"), "age": 41 },
            });
            assert_eq!(swept(&key), stand_in, "opened first: {opened_first}");

            // A type that has a field for a part says what it is there.
            let wider: Wider = serde_json::from_value(document.clone()).unwrap();
            assert_eq!(key.parsed_document(&document, &wider), []);
            let row = swept(&key);
            assert_eq!(row["prefix"], stand_in["prefix"]);
            assert_eq!(row["unread_key"], document["unread_key"]);
            assert_eq!(row["owner"], stand_in["owner"]);
        }
    }

    /// One entry of a routing list: a connector by name, or with its share.
    #[derive(Serialize, serde::Deserialize)]
    #[serde(untagged)]
    enum Choice {
        Name(String),
        Split { connector: String, split: u8 },
    }

    fn routing() -> (Value, Vec<Choice>) {
        let document = json!(["stripe", { "connector": "adyen", "split": 40 }]);
        let choices = serde_json::from_value(document.clone()).expect("parses");
        (document, choices)
    }

    #[test]
    fn a_parsed_document_whose_type_marks_nothing_is_kept_and_reported() {
        let no_secret = || Report::NoSecretInside {
            type_name: std::any::type_name::<Vec<Choice>>(),
        };
        let key = key();
        let (document, choices) = routing();
        key.learn(&document);
        assert_eq!(key.parsed_document(&document, &choices), [no_secret()]);
        let mut recorded = json!({ "row": document, "text": document.to_string() });
        key.sweep(&mut recorded);
        assert_eq!(
            recorded,
            json!({ "row": document, "text": document.to_string() })
        );

        // Not opened as a secret, it is no candidate; opened later, it is one.
        let later = self::key();
        assert_eq!(later.parsed_document(&document, &choices), []);
        let hash = document_hash(&document);
        let opened = |key: &RequestKey| key.known.lock().unwrap().open_parsed(hash);
        assert_eq!(opened(&later), Some(vec![no_secret()]));
        assert_eq!(opened(&later), Some(vec![]));
        assert_eq!(opened(&self::key()), None);
        later.learn(&document);
        assert!(later.known.lock().unwrap().documents.is_empty());
    }

    #[test]
    fn a_report_is_logged_once_and_the_reports_kept_are_bounded() {
        let at = |place: usize| Report::LeftReal {
            type_name: "Type",
            position: format!("/{place}"),
            format: Sensitive::Hex,
        };
        let mut reported = HashSet::new();
        assert!(at(0).is_first(&mut reported));
        assert!(!at(0).is_first(&mut reported));
        assert!((1..REPORTED_CAP).all(|place| at(place).is_first(&mut reported)));
        assert!(!at(REPORTED_CAP).is_first(&mut reported));
        assert_eq!(reported.len(), REPORTED_CAP);

        // Opening a parsed document logs the types that marked nothing in it.
        #[derive(Serialize, serde::Deserialize)]
        struct Plain {
            connector: String,
        }
        let key = key();
        let document = json!({ "connector": "stripe" });
        let plain: Plain = serde_json::from_value(document.clone()).unwrap();
        assert_eq!(key.parsed_document(&document, &plain), []);
        key.learn(&document);
        assert!(REPORTED.lock().unwrap().contains(&Report::NoSecretInside {
            type_name: std::any::type_name::<Plain>()
        }));
    }

    #[test]
    fn a_plain_text_that_looks_sensitive_is_kept_and_reported_by_its_place() {
        #[derive(Serialize, serde::Deserialize)]
        struct Endpoint {
            url: String,
            signing_key: String,
        }
        #[derive(Serialize, serde::Deserialize)]
        struct Webhooks {
            label: String,
            created: String,
            token: Secret<String>,
            endpoints: Vec<Endpoint>,
        }
        let keys = [
            "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
            "60303ae22b998861bce3b28f33eec1be758a213c86c93c076dbe9f558c11c752",
        ];
        let document = json!({
            "label": "primary",
            "created": "2026-12-22",
            "token": "tok_9Kf2LmQx7T",
            "endpoints": [
                { "url": "https://example.com/a", "signing_key": keys[0] },
                { "url": "https://example.com/b", "signing_key": keys[1] },
            ],
        });
        let webhooks: Webhooks = serde_json::from_value(document.clone()).unwrap();
        let key = key();
        let reports = key.parsed_document(&document, &webhooks);
        assert_eq!(
            reports,
            [Report::LeftReal {
                type_name: std::any::type_name::<Webhooks>(),
                position: "/endpoints/*/signing_key".into(),
                format: Sensitive::Hex,
            }]
        );
        // A report never holds a value.
        let written = format!("{reports:?}");
        assert!(keys.iter().all(|key| !written.contains(key)), "{written}");
        let mut recorded = document.clone();
        key.sweep(&mut recorded);
        assert_eq!(recorded["endpoints"], document["endpoints"]);
        assert_ne!(recorded["token"], document["token"]);
    }

    #[test]
    fn a_text_left_real_is_reported_when_its_format_may_be_a_secret_s() {
        use base64::Engine;
        let base64 = |text: &str| base64::engine::general_purpose::STANDARD.encode(text);
        let pem = format!(
            "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
            base64::engine::general_purpose::STANDARD.encode([7_u8; 48])
        );
        let document = json!({
            "card": "4000056655665556",
            "cipher": "v1:9Kf2LmQx7TpWz4",
            "hex": "9f86d081884c7d65",
            "pem": pem,
            "base64": base64("a readable text"),
            "a/b~c": base64("a readable text"),
            "word": "Visa",
            "short": base64("abc"),
            "date": "2026-12-22",
            "url": "https://example.com/hook",
            "uuid": "0191a2b3-c4d5-7e6f-8a9b-0c1d2e3f4a5b",
            "ip": "203.0.113.7",
            "digits": "4000056655665557",
            "age": 41,
        });
        let found: Vec<_> = left_real("Type", &document, &document)
            .into_iter()
            .map(|report| match report {
                Report::LeftReal {
                    position, format, ..
                } => (position, format.as_str()),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(
            found,
            [
                ("/a~1b~0c".to_owned(), "base64"),
                ("/base64".to_owned(), "base64"),
                ("/card".to_owned(), "card"),
                ("/cipher".to_owned(), "ciphertext"),
                ("/hex".to_owned(), "hex"),
                ("/pem".to_owned(), "pem"),
            ]
        );
        // A text the swap replaced is not left real.
        let mut swept = document.clone();
        swept["card"] = json!("4000056655665557");
        assert_eq!(left_real("Type", &document, &swept).len(), found.len() - 1);
    }

    /// A card number that is read only when it passes the Luhn check, as a stand-in does not.
    #[derive(Debug, Serialize, serde::Deserialize)]
    struct Checked {
        #[serde(deserialize_with = "luhn_checked")]
        number: Secret<String>,
    }

    fn luhn_checked<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Secret<String>, D::Error> {
        let number = <String as serde::Deserialize>::deserialize(from)?;
        if passes_luhn(&number) {
            Ok(Secret::new(number))
        } else {
            Err(serde::de::Error::custom("not a card number"))
        }
    }

    /// As [`Checked`], for a type that takes a stand-in on replay, as a card number does.
    #[derive(Debug, Serialize, serde::Deserialize)]
    struct OnReplay {
        #[serde(deserialize_with = "luhn_checked_or_replaying")]
        number: Secret<String>,
    }

    fn luhn_checked_or_replaying<'de, D: serde::Deserializer<'de>>(
        from: D,
    ) -> Result<Secret<String>, D::Error> {
        let number = <String as serde::Deserialize>::deserialize(from)?;
        if passes_luhn(&number) || is_replaying() {
            Ok(Secret::new(number))
        } else {
            Err(serde::de::Error::custom("not a card number"))
        }
    }

    #[test]
    fn a_stand_in_document_is_checked_the_way_replay_reads_it() {
        let document = json!({ "number": "4000056655665556" });
        let on_replay: OnReplay = serde_json::from_value(document.clone()).unwrap();
        let key = key();
        assert_eq!(key.parsed_document(&document, &on_replay), []);
        // Only the check reads so: here the stand-in is refused again.
        assert!(!is_replaying());
        let mut recorded = document.clone();
        key.sweep(&mut recorded);
        assert_ne!(recorded, document);
        assert!(serde_json::from_value::<OnReplay>(recorded.clone()).is_err());
        assert!(as_replay(|| serde_json::from_value::<OnReplay>(recorded)).is_ok());
        // A read that panics, and one inside another, leave nothing set.
        let panicked =
            std::panic::catch_unwind(|| as_replay(|| -> () { panic!("a read that panics") }));
        assert!(panicked.is_err() && !is_replaying());
        assert!(as_replay(|| as_replay(is_replaying) && is_replaying()));
        assert!(!is_replaying());
    }

    #[test]
    fn a_document_read_as_untyped_json_or_as_a_type_that_does_not_serialize_decides_nothing() {
        /// A type the walk cannot read.
        #[derive(Debug, serde::Deserialize)]
        struct Unwalked {
            auth_type: String,
        }
        impl Serialize for Unwalked {
            fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
                Err(serde::ser::Error::custom(&self.auth_type))
            }
        }
        let (document, _) = body_key();
        let replaced_whole = |key: &RequestKey| {
            let mut recorded = document.clone();
            key.sweep(&mut recorded);
            assert!(key.known.lock().unwrap().parsed.is_empty());
            ["auth_type", "api_key", "key1"]
                .iter()
                .all(|name| recorded[name] != document[name])
        };

        let key = key();
        key.learn(&document);
        let untyped: Value = serde_json::from_value(document.clone()).unwrap();
        assert_eq!(key.parsed_document(&document, &untyped), []);
        assert!(replaced_whole(&key));

        let key = self::key();
        key.learn(&document);
        let unwalked: Unwalked = serde_json::from_value(document.clone()).unwrap();
        assert_eq!(key.parsed_document(&document, &unwalked), []);
        assert!(replaced_whole(&key));
    }

    #[test]
    fn a_parse_decides_a_document_inside_where_its_type_refuses_the_stand_in() {
        #[derive(Serialize, serde::Deserialize)]
        #[serde(rename_all = "snake_case")]
        enum Method {
            Card,
            Wallet,
        }
        #[derive(Serialize, serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Enabled {
            payment_method: Method,
            types: Vec<String>,
        }
        let elements = [
            json!({ "payment_method": "card", "types": ["credit", "debit"] }),
            json!({ "payment_method": "wallet", "types": ["apple_pay"] }),
        ];
        let document = Value::Array(elements.to_vec());
        let no_secret = || Report::NoSecretInside {
            type_name: std::any::type_name::<Option<Vec<Enabled>>>(),
        };
        // Each element is opened as a secret on its own, before the list is read or after.
        for opened_first in [true, false] {
            let key = key();
            let open = || elements.iter().for_each(|element| key.learn(element));
            if opened_first {
                open();
            }
            let enabled: Option<Vec<Enabled>> = serde_json::from_value(document.clone()).unwrap();
            let reports = key.parsed_document(&document, &enabled);
            match opened_first {
                true => assert_eq!(reports, [no_secret()]),
                false => assert_eq!(reports, []),
            }
            open();
            assert!(key.known.lock().unwrap().documents.is_empty());
            let mut recorded = json!({ "row": document, "text": document.to_string() });
            key.sweep(&mut recorded);
            assert_eq!(recorded["row"], document, "opened first: {opened_first}");
            assert_eq!(recorded["text"], json!(document.to_string()));
            assert!(
                serde_json::from_value::<Option<Vec<Enabled>>>(recorded["row"].clone()).is_ok()
            );
        }

        // A part the type reads whatever it holds stays the secret document it is opened as.
        #[derive(Serialize, serde::Deserialize)]
        struct Holder {
            id: String,
            extra: Value,
            labels: HashMap<String, String>,
            enabled: Vec<Enabled>,
        }
        let extra = json!({ "contact": "Renata Okonkwo" });
        let labels = json!({ "owner": "Jane Carter" });
        let document = json!({
            "id": "m_1",
            "extra": extra,
            "labels": labels,
            "enabled": elements,
        });
        for opened_first in [true, false] {
            let key = key();
            let open = || [&extra, &labels].map(|part| key.learn(part));
            if opened_first {
                open();
            }
            let holder: Holder = serde_json::from_value(document.clone()).unwrap();
            assert_eq!(key.parsed_document(&document, &holder), []);
            open();
            let marked = |part: &Value| {
                let known = key.known.lock().unwrap();
                known.parsed.contains_key(&document_hash(part))
            };
            assert!(marked(&document) && marked(&document["enabled"]) && marked(&elements[0]));
            assert!(!marked(&extra) && !marked(&labels) && !marked(&elements[0]["types"]));
            let mut recorded = json!({ "extra": extra, "labels": labels, "row": document });
            key.sweep(&mut recorded);
            let row = recorded["row"].clone();
            let stand_in = json!({ "contact": key.text("Renata Okonkwo") });
            assert_eq!(recorded["extra"], stand_in, "opened first: {opened_first}");
            assert_eq!(row["extra"], stand_in);
            let stand_in = json!({ "owner": key.text("Jane Carter") });
            assert_eq!(recorded["labels"], stand_in, "opened first: {opened_first}");
            assert_eq!(row["labels"], stand_in);
            assert_eq!(row["id"], document["id"]);
            assert_eq!(row["enabled"], document["enabled"]);
            assert!(serde_json::from_value::<Holder>(row).is_ok());
        }

        // No more are tried than the bound; the nearest are tried first.
        let many: Vec<Value> = (0..INSIDE_TRIES + 6)
            .map(|at| json!({ "payment_method": "card", "types": [format!("type-{at}")] }))
            .collect();
        let document = Value::Array(many);
        let key = key();
        let enabled: Vec<Enabled> = serde_json::from_value(document.clone()).unwrap();
        assert_eq!(key.parsed_document(&document, &enabled), []);
        let known = key.known.lock().unwrap();
        assert_eq!(known.parsed.len(), 1 + INSIDE_TRIES);
        assert!(known.parsed.contains_key(&document_hash(&document[0])));
        assert!(!known
            .parsed
            .contains_key(&document_hash(&document[INSIDE_TRIES])));
    }

    #[test]
    fn a_document_read_as_an_open_map_decides_nothing() {
        use std::collections::BTreeMap;
        #[derive(Serialize, serde::Deserialize)]
        struct Labels(HashMap<String, String>);
        let document = json!({ "contact": "Renata Okonkwo", "vat": "GB123456789" });
        let replaced_whole = |key: &RequestKey| {
            let mut recorded = document.clone();
            key.sweep(&mut recorded);
            assert!(key.known.lock().unwrap().parsed.is_empty());
            ["contact", "vat"]
                .iter()
                .all(|name| recorded[name] != document[name])
        };
        // A plain document read as a map has the content of a secret one, opened before or after.
        for opened_first in [true, false] {
            let key = key();
            if opened_first {
                key.learn(&document);
            }
            let map: HashMap<String, String> = serde_json::from_value(document.clone()).unwrap();
            assert_eq!(key.parsed_document(&document, &map), []);
            let newtype: Labels = serde_json::from_value(document.clone()).unwrap();
            assert_eq!(key.parsed_document(&document, &newtype), []);
            let optional: Option<BTreeMap<String, String>> =
                serde_json::from_value(document.clone()).unwrap();
            assert_eq!(key.parsed_document(&document, &optional), []);
            key.learn(&document);
            assert!(replaced_whole(&key), "opened first: {opened_first}");
        }
        // Whatever its values are.
        let key = key();
        let counts = json!({ "visa": { "count": 3 }, "amex": { "count": 1 } });
        let map: HashMap<String, HashMap<String, u32>> =
            serde_json::from_value(counts.clone()).unwrap();
        assert_eq!(key.parsed_document(&counts, &map), []);
        assert!(key.known.lock().unwrap().parsed.is_empty());

        // A map of secrets says what each of its values is.
        let key = self::key();
        let secrets: HashMap<String, Secret<String>> =
            serde_json::from_value(document.clone()).unwrap();
        assert_eq!(key.parsed_document(&document, &secrets), []);
        let known = key.known.lock().unwrap();
        assert!(known.parsed.contains_key(&document_hash(&document)));
        assert!(known.texts.contains_key("Renata Okonkwo"));
    }

    /// A secret that is a typed value, not text.
    #[derive(Clone, Serialize, serde::Deserialize)]
    struct Payer {
        name: String,
        phone: Option<String>,
    }

    impl hyperswitch_masking::SerializableSecret for Payer {}

    #[test]
    fn a_document_read_as_one_secret_stays_replaced_whole() {
        let document = json!({ "name": "Jane Carter" });
        for opened_first in [true, false] {
            let key = key();
            if opened_first {
                key.learn(&document);
            }
            let contact: Secret<Payer> = serde_json::from_value(document.clone()).unwrap();
            assert_eq!(key.parsed_document(&document, &contact), []);
            let mut recorded = document.clone();
            key.sweep(&mut recorded);
            assert_ne!(recorded["name"], document["name"], "{opened_first}");
            assert!(key.known.lock().unwrap().parsed.is_empty());
        }
    }

    #[test]
    fn a_secret_that_is_a_typed_value_is_replaced_as_the_document_holds_it() {
        #[derive(Serialize, serde::Deserialize)]
        struct Account {
            kind: String,
            contact: Secret<Payer>,
        }
        // The type writes an absent phone as `null`, so its value is not what the document holds.
        let document = json!({ "kind": "business", "contact": { "name": "Jane Carter" } });
        let account: Account = serde_json::from_value(document.clone()).unwrap();
        assert_ne!(serde_json::to_value(&account).unwrap(), document);
        let key = key();
        key.learn(&document);
        assert_eq!(key.parsed_document(&document, &account), []);
        let mut recorded = document.clone();
        key.sweep(&mut recorded);
        assert_eq!(recorded["kind"], json!("business"));
        assert_ne!(recorded["contact"]["name"], document["contact"]["name"]);
        assert!(serde_json::from_value::<Account>(recorded).is_ok());
    }

    #[test]
    fn a_document_that_does_not_parse_with_its_secrets_replaced_withholds_the_request() {
        let _recording = deja::test_support::recording_correlation("req_stand_in_unparsed");
        let _guard = begin("req_stand_in_unparsed").expect("guard");
        let document = json!({ "number": "4000056655665556" });
        let checked: Checked = serde_json::from_value(document.clone()).unwrap();
        assert!(swap_for("req_stand_in_unparsed").is_ok());
        parsed_in_request(&document, &checked);
        assert_eq!(
            swap_for("req_stand_in_unparsed").err(),
            Some(Withheld::StandInUnparsed)
        );
        let unparsed = Report::StandInUnparsed {
            type_name: std::any::type_name::<Checked>(),
        };
        assert!(REPORTED.lock().unwrap().contains(&unparsed));
        assert_eq!(key().parsed_document(&document, &checked), [unparsed]);
    }

    #[test]
    fn outside_a_recorded_request_a_parsed_document_changes_nothing() {
        let _guard = begin("req_parsed_outside").expect("guard");
        let (document, auth) = body_key();
        // No request is current here, and this process does not record.
        parsed_in_request(&document, &auth);
        parsed_document(&document, &auth);
        let key = KEYS
            .read()
            .unwrap()
            .get("req_parsed_outside")
            .map(|(key, _)| Arc::clone(key))
            .unwrap();
        let known = key.known.lock().unwrap();
        assert!(known.texts.is_empty() && known.parsed.is_empty());
        let auth = std::any::type_name::<Auth>();
        let reported = format!("{:?}", REPORTED.lock().unwrap());
        assert!(!reported.contains(auth), "{reported}");
    }

    /// The name of the format `text` is told to be.
    fn format_of(text: &str) -> &'static str {
        match Format::detect(text) {
            Format::Card { .. } => "card",
            Format::Ciphertext { .. } => "ciphertext",
            Format::Digits => "digits",
            Format::Ip(_) => "ip",
            Format::Json(_) => "json",
            Format::Uuid => "uuid",
            Format::Hex => "hex",
            Format::Url { .. } => "url",
            Format::Date(_) => "date",
            Format::Pem { .. } => "pem",
            Format::Base64(_) => "base64",
            Format::Words => "words",
        }
    }

    #[test]
    fn a_text_is_the_first_format_it_passes_for() {
        for (text, format) in [
            ("4000056655665556", "card"),
            ("4000056655665557", "digits"),
            ("40000566556", "words"),
            (
                "v1:dGhpcyBpcyBub3QgcmVhbGx5IGNpcGhlcnRleHQ/+w==",
                "ciphertext",
            ),
            ("v1:", "words"),
            ("vivian", "words"),
            ("192.168.10.24", "ip"),
            ("2001:db8::ff00:42:8329", "ip"),
            (r#"{"name":"Jane Carter"}"#, "json"),
            (r#" ["Jane Carter"]"#, "json"),
            ("{Jane Carter", "words"),
            ("SmFuZSBDYXJ0ZXI=", "base64"),
            ("AAECAwQFBgcICQ==", "words"),
            ("Jane Carter", "words"),
            ("", "words"),
        ] {
            assert_eq!(format_of(text), format, "{text}");
        }
    }

    /// Distinct hex digits to build test values from.
    fn hex_of(n: u64) -> String {
        format!(
            "{:032x}",
            u128::from(n).wrapping_mul(0x9e37_79b9_7f4a_7c15_f39c_c060_5ced_c835)
        )
    }

    #[test]
    fn a_uuid_stays_a_uuid() {
        let key = key();
        let class = |text: &str| -> Vec<u8> {
            text.chars()
                .map(|ch| match ch {
                    ch if ch.is_ascii_digit() => 0,
                    ch if ch.is_ascii_lowercase() => 1,
                    ch if ch.is_ascii_uppercase() => 2,
                    _ => 3,
                })
                .collect()
        };
        for real in [
            "550e8400-e29b-41d4-a716-446655440000",
            "550E8400-E29B-41D4-A716-446655440000",
            "c9bF9e57-1685-4c89-bAfb-ff5af830be8a",
            "00000000-0000-0000-0000-000000000000",
        ] {
            let stand_in = key.text(real);
            assert_eq!(format_of(&stand_in), "uuid", "{real} -> {stand_in}");
            assert_ne!(stand_in, real);
            // Hyphens, digits and each letter's case are where they were.
            assert_eq!(class(&stand_in), class(real));
            assert_eq!(key.text(real), stand_in);
        }
        // One-to-one.
        let uuid = |n: u64| -> String {
            let hex = hex_of(n);
            [0..8, 8..12, 12..16, 16..20, 20..32]
                .map(|group| hex.get(group).unwrap().to_owned())
                .join("-")
        };
        let stand_ins: HashSet<String> = (0..2_000).map(|n| key.text(&uuid(n))).collect();
        assert_eq!(stand_ins.len(), 2_000);
        // Not a UUID: a group too short, a hyphen out of place, a letter past `f`, not ASCII.
        for other in [
            "550e8400-e29b-41d4-a716-44665544000",
            "550e8400e-29b-41d4-a716-446655440000",
            "550e8400-e29b-41d4-a716-44665544000g",
            "550e8400-e29b-41d4-a716-4466554400\u{e9}",
            "",
        ] {
            assert_eq!(format_of(other), "words", "{other}");
            assert_eq!(key.text(other).chars().count(), other.chars().count());
        }
    }

    #[test]
    fn hex_stays_hex() {
        let key = key();
        let case = |text: &str| -> Vec<Option<bool>> {
            text.chars()
                .map(|ch| ch.is_ascii_alphabetic().then_some(ch.is_ascii_uppercase()))
                .collect()
        };
        for real in [
            "9f86d081884c7d65",
            "9F86D081884C7D659A2FEAA0C55AD015",
            "DeadBeef00112233",
            "000000000000000a",
            hex_of(7).repeat(20).as_str(),
        ] {
            let stand_in = key.text(real);
            assert_eq!(format_of(&stand_in), "hex", "{real} -> {stand_in}");
            assert_ne!(stand_in, real);
            // A digit is still a digit, and a letter a letter of the same case.
            assert_eq!(case(&stand_in), case(real));
            assert_eq!(key.text(real), stand_in);
        }
        // One-to-one.
        let stand_ins: HashSet<String> = (0..2_000)
            .map(|n| key.text(&format!("f{}f", hex_of(n))))
            .collect();
        assert_eq!(stand_ins.len(), 2_000);
        // Hex that is also the base64 of readable text (`kG8kG8kG8kG8`) is taken for hex.
        assert_eq!(format_of("a0c4a0c4a0c4a0c4"), "hex");
        // Not hex: too short, an odd count, all decimal, a letter past `f`, not ASCII.
        for other in [
            "9f86d081884c7d",
            "9f86d081884c7d659",
            "12345678901234567890",
            "9f86d081884c7d6g",
            "9f86d081884c7d\u{e9}",
        ] {
            assert_ne!(format_of(other), "hex", "{other}");
            let _ = key.text(other);
        }
    }

    #[test]
    fn a_url_keeps_its_scheme() {
        let key = key();
        for (scheme, rest) in [
            ("https://", "shop.example.com/orders?id=1042"),
            ("http://", "localhost:8080/webhooks/merchant_1700"),
            ("https://", "ex\u{e4}mple.com/caf\u{e9}"),
        ] {
            let real = format!("{scheme}{rest}");
            let stand_in = key.text(&real);
            assert!(
                matches!(Format::detect(&stand_in), Format::Url { scheme: kept, .. } if kept == scheme),
                "{real} -> {stand_in}"
            );
            // The rest is replaced by the word rule.
            assert_eq!(stand_in, format!("{scheme}{}", key.words(rest)));
            assert_ne!(stand_in, real);
            assert_eq!(key.text(&real), stand_in);
        }
        // One-to-one.
        let stand_ins: HashSet<String> = (0..2_000)
            .map(|n| key.text(&format!("https://shop-{n:06}.example.com/orders")))
            .collect();
        assert_eq!(stand_ins.len(), 2_000);
        // Not a URL: another scheme, a scheme in capitals, one not at the start.
        for other in [
            "ftp://example.com",
            "HTTPS://example.com",
            " https://example.com",
        ] {
            assert_ne!(format_of(other), "url", "{other}");
        }
        assert_eq!(key.text("https://"), "https://");
    }

    #[test]
    fn digits_of_a_length_base64_has_stay_digits() {
        // "1584" is also the base64 of readable text; as a CVC it must still parse as a number.
        for _ in 0..50 {
            let key = RequestKey::random().expect("key");
            for real in ["1584", "2400", "3780", "15842400"] {
                let stand_in = key.text(real);
                assert_eq!(stand_in.len(), real.len());
                assert!(
                    stand_in.bytes().all(|byte| byte.is_ascii_digit()),
                    "{stand_in}"
                );
            }
        }
    }

    #[test]
    fn a_date_stays_a_real_date_of_its_year() {
        // Under any key, and at either end of the years.
        for key in std::iter::repeat_with(key).take(300) {
            for real in ["1987-06-21", "2024-02-29", "0000-01-01", "9999-12-31"] {
                let stand_in = key.text(real);
                assert_eq!(format_of(&stand_in), "date", "{real} -> {stand_in}");
                assert_eq!(stand_in.get(..5), real.get(..5), "{real} -> {stand_in}");
            }
        }
        let key = key();
        // One-to-one among the days of a leap year and of a year that is not.
        for (year, days) in [(2024, 366_u16), (2023, 365)] {
            let reals: Vec<String> = (1..=days)
                .map(|day| time::Date::from_ordinal_date(year, day).unwrap())
                .map(|day| format!("{year:04}-{:02}-{:02}", u8::from(day.month()), day.day()))
                .collect();
            let stand_ins: Vec<String> = reals.iter().map(|real| key.text(real)).collect();
            for (real, stand_in) in reals.iter().zip(&stand_ins) {
                assert_eq!(format_of(stand_in), "date", "{real} -> {stand_in}");
                assert_eq!(stand_in.get(..5), real.get(..5), "{real} -> {stand_in}");
                assert_eq!(&key.text(real), stand_in);
            }
            let distinct: HashSet<&String> = stand_ins.iter().collect();
            assert_eq!(distinct.len(), usize::from(days));
            // A permutation may leave a day where it is, but not most of them.
            let moved = reals.iter().zip(&stand_ins).filter(|(a, b)| a != b).count();
            assert!(moved > usize::from(days) / 2, "{moved} of {days} moved");
        }
        // Not a date: no such day, no such month, another way of writing one, not ASCII.
        for other in [
            "2023-02-29",
            "2024-13-01",
            "2024-1-01",
            "21-06-1987",
            "2024-01-01T00:00:00Z",
            "2024-01-0\u{e9}",
        ] {
            assert_eq!(format_of(other), "words", "{other}");
            assert_eq!(key.text(other).chars().count(), other.chars().count());
        }
    }

    #[test]
    fn a_pem_block_keeps_its_lines_and_stays_base64() {
        use base64::Engine;
        let engine = base64::engine::general_purpose::STANDARD;
        let key = key();
        // A block of `len` bytes that differ with `n`, its body in lines of 64 joined by `end`.
        let pem = |n: u64, len: usize, label: &str, end: &str| -> String {
            let bytes: Vec<u8> = hex_of(n).bytes().cycle().take(len).collect();
            let encoded = engine.encode(bytes).into_bytes();
            let lines: Vec<&str> = encoded
                .chunks(64)
                .map(|line| std::str::from_utf8(line).unwrap())
                .collect();
            format!(
                "-----BEGIN {label}-----{end}{}{end}-----END {label}-----{end}",
                lines.join(end)
            )
        };
        let decoded = |body: &str| -> Vec<u8> {
            let encoded: String = body.split_ascii_whitespace().collect();
            engine.decode(encoded).expect("still base64")
        };
        for real in [
            pem(1, 300, "PRIVATE KEY", "\n"),
            pem(2, 97, "RSA PRIVATE KEY", "\r\n"),
            pem(3, 4, "CERTIFICATE", "\n"),
            pem(4, 48, "PUBLIC KEY", "\n").trim_end().to_owned(),
        ] {
            let stand_in = key.text(&real);
            let (
                Format::Pem {
                    head, body, tail, ..
                },
                Format::Pem {
                    head: kept_head,
                    body: new_body,
                    tail: kept_tail,
                    ..
                },
            ) = (Format::detect(&real), Format::detect(&stand_in))
            else {
                panic!("{real} -> {stand_in}");
            };
            assert_eq!((kept_head, kept_tail), (head, tail));
            // The same lines, and base64 of as many bytes.
            let line_lens = |body: &str| body.lines().map(str::len).collect::<Vec<_>>();
            assert_eq!(line_lens(new_body), line_lens(body));
            assert_eq!(decoded(new_body).len(), decoded(body).len());
            assert_ne!(stand_in, real);
            assert_eq!(key.text(&real), stand_in);
        }
        // One-to-one.
        let stand_ins: HashSet<String> = (0..500)
            .map(|n| key.text(&pem(n, 96, "PRIVATE KEY", "\n")))
            .collect();
        assert_eq!(stand_ins.len(), 500);
        // Not a block: another label at the end, no body, not base64, half, no label, not ASCII.
        for other in [
            "-----BEGIN PRIVATE KEY-----\nTUlJ\n-----END PUBLIC KEY-----\n",
            "-----BEGIN PRIVATE KEY-----\n-----END PRIVATE KEY-----\n",
            "-----BEGIN PRIVATE KEY-----\nProc-Type: 4,ENCRYPTED\n\nTUlJ\n-----END PRIVATE KEY-----\n",
            "-----BEGIN PRIVATE KEY-----\nTUlJ\n",
            "-----BEGIN -----\nTUlJ\n-----END -----\n",
            "-----BEGIN CL\u{c9}-----\nTUl\u{e9}\n-----END CL\u{c9}-----",
        ] {
            assert_eq!(format_of(other), "words", "{other}");
            assert_eq!(key.text(other).chars().count(), other.chars().count());
        }
    }

    #[test]
    fn a_stand_in_keeps_its_format_under_any_key() {
        let formats = [
            ("550e8400-e29b-41d4-a716-446655440000", "uuid"),
            ("9f86d081884c7d659a2feaa0c55ad015", "hex"),
            ("https://shop.example.com/orders?id=1042", "url"),
            ("1987-06-21", "date"),
            (
                "-----BEGIN PRIVATE KEY-----\nMIIBVQIBADANBgkqhkiG9w0BAQEFAASCAT8wggE7AgEAAkEA\n-----END PRIVATE KEY-----\n",
                "pem",
            ),
        ];
        for _ in 0..300 {
            let key = key();
            for (real, format) in formats {
                let stand_in = key.text(real);
                assert_eq!(format_of(&stand_in), format, "{real} -> {stand_in}");
            }
        }
    }
}
