use std::borrow::Cow;

use crate::consts;

/// Text as a browser reads it when it is the target of a link.
pub(super) struct Link<'a> {
    scheme: Scheme,
    /// Everything after the `:`.
    target: &'a str,
}

/// The schemes that can run a script.
#[derive(strum::EnumString)]
#[strum(serialize_all = "lowercase", ascii_case_insensitive)]
enum Scheme {
    Javascript,
    Vbscript,
    Data,
}

/// The content of `data:` links that can hold a script. A browser reads the XML ones as a
/// document, in which an XHTML `<script>` element runs.
#[derive(strum::EnumString)]
#[strum(ascii_case_insensitive)]
enum ScriptableContent {
    #[strum(serialize = "text/html")]
    Html,
    #[strum(serialize = "text/xml", serialize = "application/xml")]
    Xml,
    #[strum(serialize = "application/xhtml+xml")]
    Xhtml,
    #[strum(serialize = "image/svg+xml")]
    Svg,
}

impl<'a> Link<'a> {
    /// Returns `None` for text that is not a link, or has a scheme that cannot run a script.
    pub(super) fn parse(text: &'a str) -> Option<Self> {
        let (scheme, target) = text.split_once(':')?;
        let scheme = Self::without_ignored(scheme.trim_start()).parse().ok()?;
        Some(Self { scheme, target })
    }

    /// Free-form text is not always a link, so this only counts what a browser would run:
    /// "JavaScript: The Good Parts" and "data: 12 items" are ordinary text.
    pub(super) fn runs_script(self) -> bool {
        match self.scheme {
            Scheme::Javascript | Scheme::Vbscript => self.target.contains(['(', '=', '`', '[']),
            Scheme::Data => {
                let content_type = self.target.split([',', ';']).next().unwrap_or_default();
                Self::without_ignored(content_type.trim())
                    .parse::<ScriptableContent>()
                    .is_ok()
            }
        }
    }

    fn without_ignored(text: &str) -> Cow<'_, str> {
        if text.contains(consts::LINK_IGNORED_CHARACTERS) {
            Cow::Owned(text.replace(consts::LINK_IGNORED_CHARACTERS, ""))
        } else {
            Cow::Borrowed(text)
        }
    }
}
