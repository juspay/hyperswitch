//! The stand-in a recording holds for a real value.
//!
//! Every stand-in is a keyed permutation of the real value: the same value always gets the same
//! stand-in, in any process and at any time, and two values never share one. Text keeps its shape
//! (a digit stays a digit, a capital stays a capital), a card number keeps its network and a valid
//! check digit, and ciphertext keeps its nonce and length.
//!
//! The key is read from [`KEY_VARIABLE`] and is held only by the recording service. Whoever holds
//! it can map candidate values to their stand-ins, so it must never reach deja or replay.

use std::sync::LazyLock;

/// The environment variable holding the stand-in key.
pub const KEY_VARIABLE: &str = "DEJA_STAND_IN_KEY";

/// Used when [`KEY_VARIABLE`] is unset, for development only.
const DEVELOPMENT_KEY: &str = "deja stand-in development key, never for real data";

static KEY: LazyLock<[u8; 32]> = LazyLock::new(|| {
    let material = std::env::var(KEY_VARIABLE).unwrap_or_else(|_| DEVELOPMENT_KEY.to_owned());
    blake3::derive_key("hyperswitch deja stand-in v1", material.as_bytes())
});

/// Feistel rounds, as in FF1.
const ROUNDS: u8 = 10;

/// Longest run of numerals permuted as one block. Half a block of base-256 numerals still fits in
/// a `u128`.
const BLOCK_LEN: usize = 30;

/// The stand-in for a text value, word by word. A word is a run of ASCII letters and digits;
/// everything between words is kept. In each word the digits are permuted among the digits and
/// the letters among the letters, and each letter keeps the case it had.
///
/// Word by word and case by position is what lets hyperswitch's own handling of a secret give
/// the same result on a stand-in: lowercasing an email, taking the part before its `@`, or
/// splitting a name, each gives the stand-in of the lowercased email, of that part, of that
/// name. The same text has the same stand-in, and two texts never share one.
pub fn text(value: &str) -> String {
    if let Some(address) = ipv4(value) {
        return address;
    }
    let mut stand_in = String::with_capacity(value.len());
    let mut word_chars = Vec::new();
    for ch in value.chars() {
        if ch.is_ascii_alphanumeric() {
            word_chars.push(ch);
        } else {
            stand_in.extend(word(&word_chars));
            word_chars.clear();
            stand_in.push(ch);
        }
    }
    stand_in.extend(word(&word_chars));
    stand_in
}

/// The stand-in for one word of [`text`].
fn word(real: &[char]) -> Vec<char> {
    let mut chars: Vec<char> = real.iter().map(char::to_ascii_lowercase).collect();
    for (class, radix, first) in [("digit", 10, '0'), ("letter", 26, 'a')] {
        let positions: Vec<usize> = chars
            .iter()
            .enumerate()
            .filter(|(_, ch)| match class {
                "digit" => ch.is_ascii_digit(),
                _ => ch.is_ascii_lowercase(),
            })
            .map(|(index, _)| index)
            .collect();
        let numerals: Vec<u32> = positions
            .iter()
            .filter_map(|&index| chars.get(index))
            .map(|&ch| u32::from(ch) - u32::from(first))
            .collect();
        let permuted = permute(&numerals, radix, format!("text:{class}").as_bytes());
        for (&index, numeral) in positions.iter().zip(permuted) {
            if let (Some(slot), Some(ch)) = (
                chars.get_mut(index),
                char::from_u32(u32::from(first) + numeral),
            ) {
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

/// The stand-in for an IPv4 address: another valid address, its four octets permuted as one
/// base-256 number, so different addresses never share one.
fn ipv4(value: &str) -> Option<String> {
    let address: std::net::Ipv4Addr = value.parse().ok()?;
    let octets: Vec<u32> = address
        .octets()
        .iter()
        .map(|&octet| u32::from(octet))
        .collect();
    let permuted: Vec<u8> = permute(&octets, 256, b"ipv4")
        .into_iter()
        .filter_map(|octet| u8::try_from(octet).ok())
        .collect();
    let permuted: [u8; 4] = permuted.try_into().ok()?;
    Some(std::net::Ipv4Addr::from(permuted).to_string())
}

/// The stand-in for key material or other bytes with no structure: the same length, the same for
/// the same bytes.
pub fn bytes(value: &[u8], domain: &str) -> Vec<u8> {
    let numerals: Vec<u32> = value.iter().map(|&byte| u32::from(byte)).collect();
    permute(&numerals, 256, format!("bytes:{domain}").as_bytes())
        .into_iter()
        .filter_map(|numeral| u8::try_from(numeral).ok())
        .collect()
}

/// How `common_utils::pii::EncryptionStrategy` masks ciphertext, which is how a secret that is
/// bytes is told to be ciphertext: `*** Encrypted data of length N bytes ***`.
pub const CIPHERTEXT_MASK_PREFIX: &str = "*** Encrypted data of length ";

/// The stand-in for a secret that is bytes, masked as `mask`: ciphertext by its own
/// permutation, anything else as key material.
pub fn secret_bytes(value: &[u8], mask: Option<&str>) -> Vec<u8> {
    if mask.is_some_and(|mask| mask.starts_with(CIPHERTEXT_MASK_PREFIX)) {
        ciphertext(value)
    } else {
        bytes(value, "bytes")
    }
}

/// Length of an AES-GCM nonce, which leads its ciphertext.
const NONCE_LEN: usize = 12;

/// The stand-in for an AES-GCM ciphertext: the nonce kept, the rest permuted under it. The key
/// manager's `v1:<base64>` spelling keeps its prefix and length.
pub fn ciphertext(value: &[u8]) -> Vec<u8> {
    if let Some(stand_in) = key_manager_ciphertext(value) {
        return stand_in;
    }
    match (value.get(..NONCE_LEN), value.get(NONCE_LEN..)) {
        (Some(nonce), Some(sealed)) if !sealed.is_empty() => {
            let mut tweak = b"ciphertext:".to_vec();
            tweak.extend_from_slice(nonce);
            let numerals: Vec<u32> = sealed.iter().map(|&byte| u32::from(byte)).collect();
            let mut stand_in = nonce.to_vec();
            stand_in.extend(
                permute(&numerals, 256, &tweak)
                    .into_iter()
                    .filter_map(|numeral| u8::try_from(numeral).ok()),
            );
            stand_in
        }
        _ => bytes(value, "ciphertext"),
    }
}

fn key_manager_ciphertext(value: &[u8]) -> Option<Vec<u8>> {
    use base64::Engine as _;

    let encoded = value.strip_prefix(b"v1:")?;
    let sealed = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .ok()?;
    let stand_in = ciphertext(&sealed);
    let mut spelled = b"v1:".to_vec();
    spelled.extend(
        base64::engine::general_purpose::STANDARD
            .encode(stand_in)
            .into_bytes(),
    );
    Some(spelled)
}

/// The stand-in for a card number: a test number of the same network and length, with the digits
/// after its test prefix permuted from the real ones and a check digit that is always wrong.
/// Spaces and dashes are kept where they were, so `4000 0566 5566 5556` and `4000056655665556` get
/// the same digits. `None` when `value` does not hold 12 to 19 digits.
///
/// The check digit is wrong on purpose. Every card hyperswitch accepts passes the Luhn check, so a
/// stand-in can never be a card hyperswitch has seen, nor anyone's live card. Replay accepts it
/// because the Luhn check is itself a recorded boundary (`cards::validate::luhn`).
pub fn card_number(value: &str) -> Option<String> {
    let is_separator = |ch: char| ch.is_whitespace() || ch == '-';
    if !value
        .chars()
        .all(|ch| ch.is_ascii_digit() || is_separator(ch))
    {
        return None;
    }
    let digits: String = value.chars().filter(char::is_ascii_digit).collect();
    let stand_in = card_digits(&digits)?;
    let mut stand_in_digits = stand_in.chars();
    Some(
        value
            .chars()
            .map(|ch| {
                if ch.is_ascii_digit() {
                    stand_in_digits.next().unwrap_or(ch)
                } else {
                    ch
                }
            })
            .collect(),
    )
}

/// The ways a card number is commonly spelled in a request body: its digits in groups of four,
/// separated by spaces or by dashes. Empty when `value` is not bare digits.
pub fn card_spellings(value: &str) -> Vec<String> {
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return Vec::new();
    }
    let groups: Vec<&str> = value
        .as_bytes()
        .chunks(4)
        .filter_map(|group| std::str::from_utf8(group).ok())
        .collect();
    vec![groups.join(" "), groups.join("-")]
}

fn card_digits(value: &str) -> Option<String> {
    let is_card = (12..=19).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_digit());
    if !is_card {
        return None;
    }
    let network = Network::of(value);
    let prefix = network.test_prefix();
    let body = value.get(prefix.len()..value.len() - 1)?;
    let replaced = value.get(..prefix.len())?;
    let numerals: Vec<u32> = body.bytes().map(|b| u32::from(b - b'0')).collect();
    let tweak = format!("card:{}:{replaced}", value.len());
    let mut stand_in = prefix.to_owned();
    stand_in.extend(
        permute(&numerals, 10, tweak.as_bytes())
            .into_iter()
            .filter_map(|numeral| char::from_digit(numeral, 10)),
    );
    stand_in.push(wrong_check_digit(&stand_in));
    Some(stand_in)
}

/// The networks `get_card_issuer` (`hyperswitch_connectors::utils`) tells apart, checked in its
/// order, each with the length it accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Network {
    /// Mastercard
    Mastercard,
    /// American Express
    AmericanExpress,
    /// Visa
    Visa,
    /// Discover
    Discover,
    /// Maestro
    Maestro,
    /// Carte Blanche
    CarteBlanche,
    /// Diners Club
    DinersClub,
    /// JCB
    Jcb,
    /// UnionPay
    UnionPay,
    /// None of the above
    Unknown,
}

impl Network {
    /// The network of a card number, as `get_card_issuer` decides it.
    pub fn of(card: &str) -> Self {
        let len = card.len();
        let starts = |prefixes: &[&str]| prefixes.iter().any(|prefix| card.starts_with(prefix));
        let second = card.as_bytes().get(1).copied().unwrap_or_default();
        if len == 16 && card.starts_with('5') && (b'1'..=b'5').contains(&second) {
            Self::Mastercard
        } else if len == 15 && starts(&["34", "37"]) {
            Self::AmericanExpress
        } else if matches!(len, 13 | 16 | 19) && card.starts_with('4') {
            Self::Visa
        } else if (16..=19).contains(&len)
            && starts(&["65", "644", "645", "646", "647", "648", "649", "6011"])
        {
            Self::Discover
        } else if starts(&[
            "5018", "5020", "5038", "5893", "6304", "6759", "6761", "6762", "6763",
        ]) {
            Self::Maestro
        } else if len == 14 && card.starts_with("389") {
            Self::CarteBlanche
        } else if (14..=19).contains(&len)
            && starts(&[
                "300", "301", "302", "303", "304", "305", "3095", "36", "38", "39",
            ])
        {
            Self::DinersClub
        } else if (16..=19).contains(&len)
            && (starts(&["3088", "3096", "3112", "3158", "3337", "3528", "3529"])
                || (card.starts_with("35")
                    && (b'3'..=b'8')
                        .contains(&card.as_bytes().get(2).copied().unwrap_or_default())))
        {
            Self::Jcb
        } else if (16..=19).contains(&len) && starts(&["62", "81"]) {
            Self::UnionPay
        } else {
            Self::Unknown
        }
    }

    /// Published test-card prefix of the network; `Unknown` gets one no network above claims.
    fn test_prefix(self) -> &'static str {
        match self {
            Self::Mastercard => "555555",
            Self::AmericanExpress => "378282",
            Self::Visa => "424242",
            Self::Discover => "601111",
            Self::Maestro => "675964",
            Self::CarteBlanche => "389500",
            Self::DinersClub => "305693",
            Self::Jcb => "356600",
            Self::UnionPay => "620000",
            Self::Unknown => "222100",
        }
    }
}

/// Keys whose values stay real inside a secret. `auth_type` is the tag naming a credential's
/// shape inside secret JSON (`ConnectorAuthType`): not a secret, and a stand-in for it makes the
/// JSON fail to parse. Card expiry is provisional: validation rejects a random month or a past
/// year. To be replaced by the decision on expiry.
pub fn is_kept_real(key: &str) -> bool {
    matches!(
        key,
        "auth_type"
            | "card_exp_month"
            | "card_exp_year"
            | "card_expiry_month"
            | "card_expiry_year"
            | "expiry_month"
            | "expiry_year"
            | "exp_month"
            | "exp_year"
            | "token_exp_month"
            | "token_exp_year"
    )
}

/// Whether `digits` is all digits and passes the Luhn check.
pub fn passes_luhn(digits: &str) -> bool {
    let split = digits
        .len()
        .checked_sub(1)
        .and_then(|at| digits.split_at_checked(at));
    match split {
        Some((body, check)) if digits.bytes().all(|byte| byte.is_ascii_digit()) => {
            check.starts_with(luhn_check_digit(body))
        }
        _ => false,
    }
}

/// The stand-in for a secret number: the stand-in of its decimal text, read back as a number.
pub fn json_number(value: &serde_json::Number) -> Option<serde_json::Number> {
    let stand_in = text(&value.to_string());
    if let Ok(unsigned) = stand_in.parse::<u64>() {
        Some(serde_json::Number::from(unsigned))
    } else if let Ok(signed) = stand_in.parse::<i64>() {
        Some(serde_json::Number::from(signed))
    } else {
        stand_in
            .parse::<f64>()
            .ok()
            .and_then(serde_json::Number::from_f64)
    }
}

/// A digit that makes `body` followed by it fail the Luhn check: one more than the right one.
fn wrong_check_digit(body: &str) -> char {
    let right = luhn_check_digit(body).to_digit(10).unwrap_or_default();
    char::from_digit((right + 1) % 10, 10).unwrap_or('1')
}

/// The digit that makes `body` followed by it pass the Luhn check.
fn luhn_check_digit(body: &str) -> char {
    let sum: u32 = body
        .bytes()
        .rev()
        .enumerate()
        .map(|(position, byte)| {
            let digit = u32::from(byte - b'0');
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

/// A keyed permutation of `numerals` in base `radix`: FF1-style Feistel rounds over each block.
fn permute(numerals: &[u32], radix: u32, tweak: &[u8]) -> Vec<u32> {
    numerals
        .chunks(BLOCK_LEN)
        .enumerate()
        .flat_map(|(index, block)| permute_block(block, radix, tweak, index))
        .collect()
}

fn permute_block(block: &[u32], radix: u32, tweak: &[u8], index: usize) -> Vec<u32> {
    let modulus = |len: usize| (0..len).fold(1_u128, |acc, _| acc * u128::from(radix));
    match block.len() {
        0 => Vec::new(),
        1 => {
            let shift = round_value(tweak, radix, 1, 0, index, &[]) % u128::from(radix);
            let first = block.first().copied().unwrap_or_default();
            let numeral = (u128::from(first) + shift) % u128::from(radix);
            vec![u32::try_from(numeral).unwrap_or_default()]
        }
        len => {
            let (left, right) = block.split_at(len / 2);
            let (mut left, mut right) = (left.to_vec(), right.to_vec());
            for round in 0..ROUNDS {
                let size = if round % 2 == 0 {
                    len / 2
                } else {
                    len - len / 2
                };
                let modulus = modulus(size);
                let mixed = (number(&left, radix)
                    + round_value(tweak, radix, len, round, index, &right) % modulus)
                    % modulus;
                left = std::mem::replace(&mut right, numerals(mixed, radix, size));
            }
            left.extend(right);
            left
        }
    }
}

fn round_value(
    tweak: &[u8],
    radix: u32,
    len: usize,
    round: u8,
    index: usize,
    half: &[u32],
) -> u128 {
    let mut hasher = blake3::Hasher::new_keyed(&KEY);
    hasher.update(&u64::try_from(tweak.len()).unwrap_or_default().to_be_bytes());
    hasher.update(tweak);
    hasher.update(&radix.to_be_bytes());
    hasher.update(&u64::try_from(len).unwrap_or_default().to_be_bytes());
    hasher.update(&[round]);
    hasher.update(&u64::try_from(index).unwrap_or_default().to_be_bytes());
    for numeral in half {
        hasher.update(&numeral.to_be_bytes());
    }
    let digest = hasher.finalize();
    let first = digest.as_bytes().first_chunk::<16>().copied();
    u128::from_be_bytes(first.unwrap_or_default())
}

fn number(numerals: &[u32], radix: u32) -> u128 {
    numerals.iter().fold(0, |acc, &numeral| {
        acc * u128::from(radix) + u128::from(numeral)
    })
}

fn numerals(mut value: u128, radix: u32, len: usize) -> Vec<u32> {
    let mut out = vec![0; len];
    for slot in out.iter_mut().rev() {
        *slot = u32::try_from(value % u128::from(radix)).unwrap_or_default();
        value /= u128::from(radix);
    }
    out
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use std::collections::HashSet;

    #[test]
    fn what_hyperswitch_does_to_a_secret_gives_the_stand_in_of_the_result() {
        let email = "Jane.Carter@Example.com";
        // Lowercasing.
        assert_eq!(text(email).to_lowercase(), text(&email.to_lowercase()));
        // The part before the `@` (a user's name) and the part after it (the email domain).
        let stand_in = text(email);
        let (local, domain) = stand_in.split_once('@').unwrap_or_default();
        assert_eq!(local, text("Jane.Carter"));
        assert_eq!(domain, text("Example.com"));
        // Splitting a name into its words, and joining them.
        assert_eq!(
            text("Jane Carter"),
            format!("{} {}", text("Jane"), text("Carter"))
        );
        // Two texts never share a stand-in, and a word keeps its shape.
        assert_ne!(text("Jane"), text("Jana"));
        assert_eq!(text("sk_test_51Mabc").len(), "sk_test_51Mabc".len());
    }

    #[test]
    fn an_ipv4_address_becomes_another_valid_address() {
        let mut seen = std::collections::HashSet::new();
        for last in 0..=255_u8 {
            let real = format!("192.168.1.{last}");
            let stand_in = text(&real);
            assert!(stand_in.parse::<std::net::Ipv4Addr>().is_ok(), "{stand_in}");
            assert_ne!(stand_in, real);
            assert_eq!(text(&real), stand_in);
            assert!(seen.insert(stand_in));
        }
    }

    use super::*;

    fn is_luhn_valid(card: &str) -> bool {
        passes_luhn(card)
    }

    #[test]
    fn the_same_value_gets_the_same_stand_in() {
        assert_eq!(text("Jane Carter"), text("Jane Carter"));
        assert_eq!(
            card_number("4000056655665556"),
            card_number("4000056655665556")
        );
        assert_eq!(bytes(&[1, 2, 3], "key"), bytes(&[1, 2, 3], "key"));
    }

    #[test]
    fn every_zip_code_gets_its_own_stand_in() {
        let stand_ins: HashSet<String> =
            (0..100_000).map(|zip| text(&format!("{zip:05}"))).collect();
        assert_eq!(stand_ins.len(), 100_000);
    }

    #[test]
    fn a_stand_in_keeps_the_shape() {
        for value in [
            "Jane Carter",
            "jane.carter@example.com",
            "+1 415-555-0199",
            "94105",
            "x",
        ] {
            let stand_in = text(value);
            assert_eq!(stand_in.len(), value.len());
            for (real, fake) in value.chars().zip(stand_in.chars()) {
                assert_eq!(real.is_ascii_digit(), fake.is_ascii_digit(), "{value}");
                assert_eq!(
                    real.is_ascii_uppercase(),
                    fake.is_ascii_uppercase(),
                    "{value}"
                );
                assert_eq!(
                    real.is_ascii_lowercase(),
                    fake.is_ascii_lowercase(),
                    "{value}"
                );
                if !real.is_ascii_alphanumeric() {
                    assert_eq!(real, fake, "{value}");
                }
            }
        }
        assert_ne!(text("Jane Carter"), "Jane Carter");
    }

    #[test]
    fn a_card_keeps_its_network_and_fails_the_luhn_check() {
        // Card numbers without their check digit; the right one is added below.
        let samples = [
            ("510510510510510", Network::Mastercard),
            ("37144963539843", Network::AmericanExpress),
            ("400005665566555", Network::Visa),
            ("422222222222", Network::Visa),
            ("601100099013942", Network::Discover),
            ("675964982643845", Network::Maestro),
            ("501800000000000", Network::Maestro),
            ("3895123456789", Network::CarteBlanche),
            ("3056930902590", Network::DinersClub),
            ("3622720627166", Network::DinersClub),
            ("356600202036050", Network::Jcb),
            ("620000000000000", Network::UnionPay),
            ("222300312200322", Network::Unknown),
        ]
        .map(|(body, network)| (format!("{body}{}", luhn_check_digit(body)), network));
        for (real, network) in &samples {
            let (real, network) = (real.as_str(), *network);
            assert_eq!(Network::of(real), network, "{real}");
            let stand_in = card_number(real).expect("a card number");
            assert_eq!(stand_in.len(), real.len(), "{real}");
            assert_eq!(Network::of(&stand_in), network, "{real} -> {stand_in}");
            assert!(is_luhn_valid(real), "{real}");
            assert!(!is_luhn_valid(&stand_in), "{real} -> {stand_in}");
            assert_ne!(stand_in, real);
        }
    }

    #[test]
    fn a_spaced_card_gets_the_same_digits_in_the_same_groups() {
        let bare = card_number("4000056655665556").unwrap_or_default();
        let spaced = card_number("4000 0566 5566 5556").unwrap_or_default();
        let dashed = card_number("4000-0566-5566-5556").unwrap_or_default();
        assert_eq!(spaced.replace(' ', ""), bare);
        assert_eq!(dashed.replace('-', ""), bare);
        assert_eq!(spaced.matches(' ').count(), 3);
        assert_eq!(card_spellings(&bare), vec![spaced, dashed]);
    }

    #[test]
    fn cards_of_one_network_get_distinct_stand_ins() {
        let stand_ins: HashSet<String> = (0..10_000)
            .filter_map(|account| card_number(&format!("400005{account:09}0")))
            .collect();
        assert_eq!(stand_ins.len(), 10_000);
        assert!(stand_ins.iter().all(|stand_in| !is_luhn_valid(stand_in)));
    }

    #[test]
    fn ciphertext_keeps_its_nonce_and_length() {
        let sealed: Vec<u8> = (0..60).collect();
        let stand_in = ciphertext(&sealed);
        assert_eq!(stand_in.len(), sealed.len());
        assert_eq!(stand_in.get(..NONCE_LEN), sealed.get(..NONCE_LEN));
        assert_ne!(stand_in, sealed);

        let key_manager = b"v1:AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
        let stand_in = ciphertext(key_manager);
        assert!(stand_in.starts_with(b"v1:"));
        assert_eq!(stand_in.len(), key_manager.len());
        assert_ne!(stand_in.as_slice(), key_manager.as_slice());
    }
}
