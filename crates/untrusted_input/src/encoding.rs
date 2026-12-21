//! Makes text readable for the rules: undoes encodings, and the disguises that a browser or a
//! person would see through.
//!
//! Nothing here allocates unless there is something to undo.

use std::{borrow::Cow, ops::RangeInclusive};

use super::consts;

/// Text without invisible characters, in which any character that looks like an ASCII one is
/// replaced by it.
pub(super) struct ReadableText<'a>(Cow<'a, str>);

impl<'a> From<Cow<'a, str>> for ReadableText<'a> {
    fn from(text: Cow<'a, str>) -> Self {
        if text.contains(char::is_disguise) {
            Self(Cow::Owned(
                text.chars().filter_map(char::undisguised).collect(),
            ))
        } else {
            Self(text)
        }
    }
}

impl AsRef<str> for ReadableText<'_> {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl ReadableText<'_> {
    /// Undoes one layer of URL, HTML and JavaScript encoding, or returns `None` if there was none.
    pub(super) fn decode(&self) -> Option<String> {
        let url_decoded = self.decode_url();
        let unescaped = Escape::decode_all(url_decoded.as_deref().unwrap_or(&self.0));
        unescaped.or(url_decoded)
    }

    fn decode_url(&self) -> Option<String> {
        match urlencoding::decode_binary(self.0.as_bytes()) {
            // A `%` that encodes nothing, as in "100% cotton", is copied as it is.
            Cow::Owned(decoded) if decoded != self.0.as_bytes() => {
                Some(String::from_utf8_lossy(&decoded).into_owned())
            }
            Cow::Owned(_) | Cow::Borrowed(_) => None,
        }
    }
}

/// An HTML or JavaScript escape at the start of a text.
struct Escape<'a> {
    character: char,
    /// The text after the escape.
    rest: &'a str,
}

impl<'a> Escape<'a> {
    const ANY_LENGTH: RangeInclusive<usize> = 1..=usize::MAX;

    /// Decodes every escape in the text, or returns `None` if there was none.
    fn decode_all(text: &'a str) -> Option<String> {
        let mut decoded = String::new();
        let mut remaining = text;
        let mut search_from = 0;
        while let Some(found) = remaining.get(search_from..)?.find(['&', '\\']) {
            let (before, escape) = remaining.split_at_checked(search_from + found)?;
            match Self::parse(escape) {
                Some(Self { character, rest }) => {
                    decoded.push_str(before);
                    decoded.push(character);
                    remaining = rest;
                    search_from = 0;
                }
                None => search_from = before.len() + 1,
            }
        }
        if decoded.is_empty() {
            return None;
        }
        decoded.push_str(remaining);
        Some(decoded)
    }

    fn parse(text: &'a str) -> Option<Self> {
        match text.as_bytes() {
            [b'&', b'#', ..] => Self::parse_numeric_entity(text),
            [b'&', ..] => Self::parse_named_entity(text),
            [b'\\', ..] => Self::parse_js_escape(text),
            _ => None,
        }
    }

    /// `&#60;` or `&#x3c;`.
    fn parse_numeric_entity(text: &'a str) -> Option<Self> {
        let escape = match text.as_bytes() {
            [_, _, b'x' | b'X', ..] => Self::parse_code(text.get(3..)?, 16, Self::ANY_LENGTH)?,
            _ => Self::parse_code(text.get(2..)?, 10, Self::ANY_LENGTH)?,
        };
        Some(escape.without_semicolon())
    }

    fn parse_named_entity(text: &'a str) -> Option<Self> {
        for (entity, character) in consts::HTML_ENTITIES {
            match text.split_at_checked(entity.len()) {
                Some((name, rest)) if name.eq_ignore_ascii_case(entity) => {
                    return Some(Self { character, rest }.without_semicolon());
                }
                _ => {}
            }
        }
        None
    }

    /// `\u{3c}`, `\u003c`, `\x3c` or `\0`.
    fn parse_js_escape(text: &'a str) -> Option<Self> {
        match text.as_bytes() {
            [_, b'u' | b'U', b'{', ..] => {
                let escape = Self::parse_code(text.get(3..)?, 16, Self::ANY_LENGTH)?;
                Some(Self {
                    rest: escape.rest.strip_prefix('}')?,
                    ..escape
                })
            }
            [_, b'u' | b'U', ..] => Self::parse_code(text.get(2..)?, 16, 4..=4),
            [_, b'x' | b'X', ..] => Self::parse_code(text.get(2..)?, 16, 2..=2),
            // Not a null byte: `C:\01_orders` is a path.
            [_, b'0', b'0'..=b'9', ..] => None,
            [_, b'0', ..] => Some(Self {
                character: '\0',
                rest: text.get(2..)?,
            }),
            _ => None,
        }
    }

    /// Reads a character code with as many digits as `length` allows.
    fn parse_code(text: &'a str, radix: u32, length: RangeInclusive<usize>) -> Option<Self> {
        let mut digit_count = 0;
        for byte in text.bytes().take(*length.end()) {
            if !char::from(byte).is_digit(radix) {
                break;
            }
            digit_count += 1;
        }
        if digit_count < *length.start() {
            return None;
        }
        let (digits, rest) = text.split_at_checked(digit_count)?;
        let code = u32::from_str_radix(digits, radix).ok()?;
        Some(Self {
            character: char::from_u32(code)?,
            rest,
        })
    }

    fn without_semicolon(self) -> Self {
        Self {
            rest: self.rest.strip_prefix(';').unwrap_or(self.rest),
            ..self
        }
    }
}

/// What the checks need to know about a character.
pub(super) trait CharExt: Copy {
    /// Whether this is a control character other than tab and line breaks.
    fn is_unexpected_control(self) -> bool;
    /// Whether this reorders the text around it.
    fn is_bidi_control(self) -> bool;
    /// Whether this is not displayed, so that it can hide a word from a naive search.
    fn is_invisible(self) -> bool;
    /// Whether this is in one of the ranges.
    fn is_in(self, ranges: &[RangeInclusive<char>]) -> bool;
    /// The character that a reader would take this one for, or `None` if it is not displayed.
    fn undisguised(self) -> Option<char>;
    /// Whether a reader would take this for another character, or not see it.
    fn is_disguise(self) -> bool;
}

impl CharExt for char {
    fn is_unexpected_control(self) -> bool {
        self.is_control() && !consts::ALLOWED_CONTROL_CHARACTERS.contains(&self)
    }

    fn is_bidi_control(self) -> bool {
        self.is_in(&consts::BIDI_CONTROL_CHARACTERS)
    }

    fn is_invisible(self) -> bool {
        self.is_unexpected_control()
            || self.is_bidi_control()
            || self.is_in(&consts::INVISIBLE_CHARACTERS)
    }

    fn is_in(self, ranges: &[RangeInclusive<char>]) -> bool {
        for range in ranges {
            if range.contains(&self) {
                return true;
            }
        }
        false
    }

    fn undisguised(self) -> Option<char> {
        match self {
            ' '..='~' => Some(self),
            '\u{FE64}' => Some('<'),
            '\u{FE65}' => Some('>'),
            // Full-width forms sit at a fixed distance from their ASCII counterparts.
            '\u{FF01}'..='\u{FF5E}' => Self::from_u32(u32::from(self) - 0xFEE0),
            _ if self.is_invisible() => None,
            _ => Some(self),
        }
    }

    fn is_disguise(self) -> bool {
        self.undisguised() != Some(self)
    }
}
