use crate::consts;

/// Text as a browser reads it when it ends up in a page.
pub(super) struct Html<'a>(pub(super) &'a str);

impl Html<'_> {
    pub(super) fn has_markup(&self) -> bool {
        let last_closer = self.0.rfind(['=', '>']);
        self.0
            .match_indices(['<', '"', '\'', '`'])
            .any(|(index, opener)| {
                let rest = self.0.get(index + opener.len()..).unwrap_or_default();
                if opener == "<" {
                    let is_closed_later = last_closer > Some(index);
                    Tag(rest).is_rendered(is_closed_later)
                } else {
                    Attribute(rest).is_event_handler()
                }
            })
    }
}

/// The text after a `<`.
struct Tag<'a>(&'a str);

impl Tag<'_> {
    /// Whether a browser takes this for a tag. `<3`, `a < b` and `Jo <jo@example.com>` are text.
    fn is_rendered(&self, is_closed_later: bool) -> bool {
        match self.0.as_bytes() {
            [b'/' | b'!' | b'?', next, ..] => {
                next.is_ascii_alphabetic() || matches!(next, b'-' | b'[')
            }
            [first, ..] if first.is_ascii_alphabetic() => self.opens_element(is_closed_later),
            _ => false,
        }
    }

    fn opens_element(&self, is_closed_later: bool) -> bool {
        let name_end = self.0.find(consts::TAG_NAME_ENDS).unwrap_or(self.0.len());
        let (name, rest) = self.0.split_at(name_end);
        name.parse::<ActiveElement>().is_ok()
            || match rest.chars().next() {
                Some('>') => !name.contains('@'),
                // The tag may be closed by text that a page adds after this value.
                Some(_) => is_closed_later,
                None => false,
            }
    }
}

/// Elements that run or load something, or change the page around them, even if their tag is never
/// closed.
#[derive(strum::EnumString)]
#[strum(serialize_all = "lowercase", ascii_case_insensitive)]
enum ActiveElement {
    Base,
    Embed,
    Iframe,
    Img,
    Link,
    Meta,
    Object,
    Script,
    Style,
    Svg,
}

/// The text after a quote, which may have ended the value of an attribute.
struct Attribute<'a>(&'a str);

impl Attribute<'_> {
    /// Whether this adds an event handler to the tag that the quote belongs to, as in `" onerror=`.
    fn is_event_handler(&self) -> bool {
        let attribute = self
            .0
            .trim_start_matches(|character: char| character.is_whitespace() || character == '/');
        let after_name = attribute.trim_start_matches(char::is_alphabetic);
        matches!(
            attribute.strip_suffix(after_name).map(str::as_bytes),
            Some([b'o' | b'O', b'n' | b'N', _, _, _, ..])
        ) && after_name.trim_start().starts_with('=')
    }
}
