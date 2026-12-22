//! Fixed limits, and lists of characters that the rules and the decoding look for.

use std::ops::RangeInclusive;

/// How deeply objects and arrays may sit inside each other before JSON breaks the `structure` rule.
/// The size of a request is limited separately, but not its shape.
pub(crate) const MAX_JSON_DEPTH: usize = 10;

/// How many keys and values JSON may hold in total before it breaks the `structure` rule.
pub(crate) const MAX_JSON_ENTRIES: usize = 1_000;

/// Layers of encoding undone before giving up, so `%253Cscript` is still recognised.
pub(crate) const MAX_DECODE_ROUNDS: usize = 3;

/// Control characters that ordinary text contains.
pub(crate) const ALLOWED_CONTROL_CHARACTERS: [char; 3] = ['\t', '\n', '\r'];

/// Characters that reorder the text around them.
pub(crate) const BIDI_CONTROL_CHARACTERS: [RangeInclusive<char>; 2] =
    ['\u{202A}'..='\u{202E}', '\u{2066}'..='\u{2069}'];

/// Characters that are not displayed, besides control and bidi characters. Names in several scripts
/// and emoji need some of these, so on their own they break no rule.
pub(crate) const INVISIBLE_CHARACTERS: [RangeInclusive<char>; 7] = [
    '\u{00AD}'..='\u{00AD}',
    '\u{180E}'..='\u{180E}',
    '\u{FEFF}'..='\u{FEFF}',
    '\u{200B}'..='\u{200F}',
    '\u{2060}'..='\u{2064}',
    '\u{FE00}'..='\u{FE0F}',
    '\u{E0000}'..='\u{E007F}',
];

/// The HTML entities for characters that the rules look for. Browsers accept the ones listed
/// without a semicolon either way.
pub(crate) const HTML_ENTITIES: [(&str, char); 11] = [
    ("&lt", '<'),
    ("&gt", '>'),
    ("&amp", '&'),
    ("&quot", '"'),
    ("&apos", '\''),
    ("&colon;", ':'),
    ("&tab;", '\t'),
    ("&newline;", '\n'),
    ("&lcub;", '{'),
    ("&lbrace;", '{'),
    ("&dollar;", '$'),
];

/// A spreadsheet cell that starts with one of these holds a formula.
pub(crate) const FORMULA_STARTS: [char; 4] = ['=', '+', '-', '@'];

/// What the name of a function in a formula directly follows.
pub(crate) const FORMULA_OPERATORS: [char; 14] = [
    '=', '+', '-', '@', '*', '/', '^', '&', '<', '>', '(', ',', ';', '{',
];

/// What ends the name of an HTML tag. Ending at another `<` as well keeps the search short in
/// `<a<a<a...`.
pub(crate) const TAG_NAME_ENDS: [char; 8] = [' ', '\t', '\n', '\r', '\x0C', '/', '>', '<'];

/// Characters that browsers drop anywhere in a link.
pub(crate) const LINK_IGNORED_CHARACTERS: [char; 3] = ['\t', '\n', '\r'];
