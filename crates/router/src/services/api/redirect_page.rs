//! Values written into the redirect pages, encoded for the place they are written to.

use std::fmt;

use common_utils::types;
use maud::Render;

use super::generic_link_response::escape_inline_script_data;
use crate::logger;

/// A value written into an inline script as a quoted JavaScript string.
pub(super) struct ScriptString<'a>(pub(super) &'a str);

impl fmt::Display for ScriptString<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let literal = serde_json::Value::from(self.0).to_string();
        f.write_str(&escape_inline_script_data(&literal))
    }
}

/// The URL a form is submitted to. A URL that a browser could run as a script is not rendered.
pub(super) struct FormAction<'a>(pub(super) &'a str);

impl FormAction<'_> {
    const REFUSED: &'static str = "about:invalid";
}

impl Render for FormAction<'_> {
    fn render_to(&self, buffer: &mut String) {
        match self.0.parse::<types::Url>() {
            Ok(_) => self.0.render_to(buffer),
            Err(error) => {
                logger::error!(?error, "Refusing to redirect to an invalid connector URL");
                Self::REFUSED.render_to(buffer)
            }
        }
    }
}
