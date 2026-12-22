use std::borrow::Cow;

use crate::consts;

/// Text that a spreadsheet reads as a formula when it is the content of a cell.
pub(super) struct Formula<'a>(Cow<'a, str>);

impl<'a> Formula<'a> {
    pub(super) fn parse(cell: &'a str) -> Option<Self> {
        let cell = cell.trim_start();
        if !cell.starts_with(consts::FORMULA_STARTS)
            || cell.starts_with("=>")
            || cell.starts_with("==")
        {
            return None;
        }
        // Little ordinary text starts with `=`, so `= HYPERLINK (` is not given the benefit of the
        // doubt that `- item (blue)` is.
        let formula = if cell.starts_with('=') {
            Cow::Owned(cell.split_whitespace().collect())
        } else {
            Cow::Borrowed(cell)
        };
        Some(Self(formula))
    }

    /// Phone numbers, negative amounts, `@names` and lists written with dashes start like a
    /// formula, so this asks for something that only a formula does.
    pub(super) fn runs_code(self) -> bool {
        self.calls_function() || self.links_to_program()
    }

    /// Whether the name of a function stands directly between an operator and a `(`, as in
    /// `+SUM(`. In `- 2 item(s)` the name follows a space instead.
    fn calls_function(&self) -> bool {
        let mut formula = self.0.as_ref();
        while let Some((before, rest)) = formula.split_once('(') {
            let name = before
                .rsplit(consts::FORMULA_OPERATORS)
                .next()
                .unwrap_or_default();
            if Self::is_function_name(name) {
                return true;
            }
            formula = rest;
        }
        false
    }

    fn is_function_name(name: &str) -> bool {
        matches!(name.as_bytes(), [b'a'..=b'z' | b'A'..=b'Z' | b'_', _, ..])
            && name.chars().all(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '.' | '_')
            })
    }

    /// Whether this reads a cell from another program, as in `=cmd|'/C calc'!A0`. The spreadsheet
    /// starts that program to do so.
    fn links_to_program(&self) -> bool {
        let Some((mut link, _cell)) = self.0.rsplit_once('!') else {
            return false;
        };
        while let Some((program, rest)) = link.split_once('|') {
            if program.ends_with('\'') || program.ends_with(char::is_alphanumeric) {
                return true;
            }
            link = rest;
        }
        false
    }
}
