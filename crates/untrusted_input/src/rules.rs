//! What free-form text is checked for.
//!
//! Text is harmless until something reads it, so each rule looks at it the way one reader would:
//! a browser ([`Html`] and [`Link`]), a template engine ([`Template`]) or a spreadsheet
//! ([`Formula`]).

mod formula;
mod html;
mod link;
mod template;

use self::{formula::Formula, html::Html, link::Link, template::Template};
use super::encoding::CharExt;

/// Something that free-form input is refused or recorded for.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    strum::Display,
    strum::EnumIter,
    strum::EnumString,
)]
#[strum(serialize_all = "snake_case")]
pub enum Rule {
    /// JSON that is nested too deeply, or holds too many values.
    Structure,
    /// Control characters other than tab and line breaks.
    ControlCharacter,
    /// Characters that reorder the displayed text, so it reads differently from what is stored.
    BidiCharacter,
    /// Values that a browser runs when they are used as a link, such as `javascript:...`.
    ScriptUrl,
    /// HTML or XML tags, and event handlers that break out of an HTML attribute.
    Markup,
    /// Expressions that a template engine or a logger may evaluate, such as `${...}` or `{{...}}`.
    Template,
    /// Spreadsheet formulas that call a function or run a command, such as `=HYPERLINK(...)`, when
    /// the text is opened as a cell of an exported file.
    Formula,
}

impl Rule {
    /// The rules about single characters, which apply to text exactly as it was sent.
    pub(super) const CHARACTER_RULES: [Self; 2] = [Self::ControlCharacter, Self::BidiCharacter];
    /// The rules about what text means to a reader, which apply once it is readable.
    pub(super) const MEANING_RULES: [Self; 4] =
        [Self::ScriptUrl, Self::Markup, Self::Template, Self::Formula];

    /// What the rule looks for, for use in an error message.
    pub fn description(self) -> &'static str {
        match self {
            Self::Structure => "too many or too deeply nested values",
            Self::ControlCharacter => "control characters",
            Self::BidiCharacter => "text direction characters",
            Self::ScriptUrl => "a script URL",
            Self::Markup => "HTML or XML markup",
            Self::Template => "template expressions",
            Self::Formula => "a spreadsheet formula",
        }
    }

    pub(super) fn is_broken_by(self, text: &str) -> bool {
        match self {
            // This is about the shape of the whole input, not about a text in it.
            Self::Structure => false,
            Self::ControlCharacter => text.contains(char::is_unexpected_control),
            Self::BidiCharacter => text.contains(char::is_bidi_control),
            Self::ScriptUrl => Link::parse(text).is_some_and(Link::runs_script),
            Self::Markup => Html(text).has_markup(),
            Self::Template => Template(text).has_expression(),
            Self::Formula => Formula::parse(text).is_some_and(Formula::runs_code),
        }
    }
}
