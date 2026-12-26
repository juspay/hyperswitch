//! Applies the rules to a whole input: a single text, or every key and string in JSON.
//!
//! This runs on every free-form string of every request, so the work depends on the text. One
//! pass over its bytes decides how far to go (see [`Screening`]), and almost all text stops there.

use std::{borrow::Cow, collections::BTreeSet};

use serde_json::Value;

use super::{consts, encoding::ReadableText, rules::Rule};

/// The rules that an input breaks, and what has been seen of it so far.
#[derive(Default)]
pub(super) struct Inspection {
    broken_rules: BTreeSet<Rule>,
    entries: usize,
}

impl Inspection {
    /// The rules that a single text breaks.
    pub(super) fn of_text(text: &str) -> BTreeSet<Rule> {
        let mut inspection = Self::default();
        inspection.visit_text(text);
        inspection.broken_rules
    }

    /// The rules that the keys and strings of `value` break, at any depth.
    pub(super) fn of_json(value: &Value) -> BTreeSet<Rule> {
        let mut inspection = Self::default();
        inspection.visit_json(value, 0);
        inspection.broken_rules
    }

    /// Goes on after a limit is exceeded, because that limit may not be enforced. Recursion is
    /// bounded by the nesting that `serde_json` parses.
    fn visit_json(&mut self, value: &Value, depth: usize) {
        self.entries += 1;
        if depth > consts::MAX_JSON_DEPTH || self.entries > consts::MAX_JSON_ENTRIES {
            self.broken_rules.insert(Rule::Structure);
        }
        match value {
            Value::String(text) => self.visit_text(text),
            Value::Array(values) => {
                for value in values {
                    self.visit_json(value, depth + 1);
                }
            }
            Value::Object(fields) => {
                for (key, value) in fields {
                    self.visit_text(key);
                    self.visit_json(value, depth + 1);
                }
            }
            Value::Null | Value::Bool(_) | Value::Number(_) => {}
        }
    }

    fn visit_text(&mut self, text: &str) {
        match Screening::of(text) {
            Screening::Plain => {}
            Screening::Suspicious => self.apply(&Rule::MEANING_RULES, text),
            Screening::Disguised => self.visit_disguised_text(text),
        }
    }

    /// Checks the text once as it is, and once for each layer of encoding undone.
    fn visit_disguised_text(&mut self, text: &str) {
        self.apply(&Rule::CHARACTER_RULES, text);
        let mut readable = ReadableText::from(Cow::Borrowed(text));
        self.apply(&Rule::MEANING_RULES, readable.as_ref());

        for _ in 0..consts::MAX_DECODE_ROUNDS {
            let Some(decoded) = readable.decode() else {
                break;
            };
            // Of the control characters only a null byte counts here: "5%10%15%" is a list of
            // discounts, not `\u{10}`.
            if decoded.contains('\0') {
                self.broken_rules.insert(Rule::ControlCharacter);
            }
            self.apply(&[Rule::BidiCharacter], &decoded);
            readable = ReadableText::from(Cow::Owned(decoded));
            self.apply(&Rule::MEANING_RULES, readable.as_ref());
        }
    }

    fn apply(&mut self, rules: &[Rule], text: &str) {
        for rule in rules {
            if rule.is_broken_by(text) {
                self.broken_rules.insert(*rule);
            }
        }
    }
}

/// How closely a text has to be looked at, from least to most work.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Screening {
    /// No rule can match.
    Plain,
    /// Has a character that a rule looks for. The text can be checked as it is.
    Suspicious,
    /// May hide such a character behind an encoding, an invisible character or a look-alike.
    Disguised,
}

impl Screening {
    fn of(text: &str) -> Self {
        // A formula starts with a sign, which ordinary text often contains elsewhere.
        let first = if text.trim_start().starts_with(consts::FORMULA_STARTS) {
            Self::Suspicious
        } else {
            Self::Plain
        };
        text.bytes().map(Self::of_byte).fold(first, Self::max)
    }

    fn of_byte(byte: u8) -> Self {
        match byte {
            b'<' | b'{' | b'"' | b'\'' | b'`' | b':' => Self::Suspicious,
            b'%' | b'&' | b'\\' => Self::Disguised,
            b'\t' | b'\n' | b'\r' | b' '..=b'~' => Self::Plain,
            // Control characters and everything outside ASCII.
            _ => Self::Disguised,
        }
    }
}
