//! `{{$field}}` and `{{$field | modifier}}` placeholder parsing and vault field lookup, shared by
//! every body format.

use common_utils::{date_time, errors::CustomResult, fp_utils::when};
use error_stack::{report, ResultExt};
use serde_json::Value;

use super::ProxyBodyError;

/// A function applied to a vault value before it is written, as `{{$field | modifier}}`.
#[derive(Clone, Copy, Debug, strum::EnumString)]
#[strum(serialize_all = "snake_case")]
pub enum Modifier {
    /// The value's length in UTF-8 bytes, such as the field lengths a connector needs next to an
    /// encrypted block.
    ByteLength,
    /// A 2- or 4-digit year as 4 digits; 2 digits are taken as the current century.
    #[strum(serialize = "exp_year_4")]
    ExpYear4,
}

impl Modifier {
    /// The modified value; `None` when the value is not valid input for the modifier.
    fn apply(self, value: &str) -> Option<String> {
        match self {
            Self::ByteLength => Some(value.len().to_string()),
            Self::ExpYear4 => {
                let digits = value.bytes().all(|byte| byte.is_ascii_digit());
                match value.len() {
                    2 if digits => Some(format!("{}{value}", date_time::now().year() / 100)),
                    4 if digits => Some(value.to_owned()),
                    _ => None,
                }
            }
        }
    }
}

/// A parsed placeholder: the vault field and an optional modifier.
#[derive(Debug)]
pub struct Placeholder<'a> {
    /// The vault field name
    pub field: &'a str,
    /// The modifier applied to the field's value
    pub modifier: Option<Modifier>,
}

/// Depth-first lookup of a vault field by name, through nested objects and arrays.
pub fn find_field<'a>(vault: &'a Value, field: &str) -> Option<&'a Value> {
    match vault {
        Value::Object(map) => map
            .get(field)
            .or_else(|| map.values().find_map(|v| find_field(v, field))),
        Value::Array(values) => values.iter().find_map(|v| find_field(v, field)),
        _ => None,
    }
}

/// The value of a placeholder embedded in text, after its modifier; `None` when the field is
/// stored without a value.
fn scalar(
    vault: &Value,
    placeholder: &Placeholder<'_>,
) -> CustomResult<Option<String>, ProxyBodyError> {
    let field = placeholder.field;
    let text = match find_field(vault, field) {
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(Value::Number(n)) => Ok(Some(n.to_string())),
        Some(Value::Bool(b)) => Ok(Some(b.to_string())),
        Some(Value::Null) => Ok(None),
        _ => Err(report!(ProxyBodyError::InvalidField(field.to_owned())))
            .attach_printable("The field is not in the vault record, or is an array or object"),
    }?;
    match (text, placeholder.modifier) {
        (Some(text), Some(modifier)) => modifier
            .apply(&text)
            .ok_or_else(|| ProxyBodyError::InvalidModifierInput(field.to_owned()))
            .attach_printable_lazy(|| format!("The {modifier:?} modifier rejected the value"))
            .map(Some),
        (text, _) => Ok(text),
    }
}

/// The value of a placeholder that is a whole JSON value, keeping its JSON type.
pub(super) fn value(vault: &Value, field: &str) -> CustomResult<Value, ProxyBodyError> {
    find_field(vault, field)
        .cloned()
        .ok_or_else(|| ProxyBodyError::InvalidField(field.to_owned()))
        .attach_printable("The vault record does not have this field")
}

/// Parse a `{{$field}}` or `{{$field | modifier}}` placeholder at the start of `input`.
///
/// Returns the placeholder and the number of bytes consumed, `None` when `input` does not
/// start with a placeholder, and an error for a malformed one such as `{{$}}` or one with an
/// unknown modifier.
pub fn parse_placeholder(
    input: &str,
) -> CustomResult<Option<(Placeholder<'_>, usize)>, ProxyBodyError> {
    input
        .strip_prefix("{{")
        .filter(|rest| rest.trim_start().starts_with('$'))
        .map(|rest| -> CustomResult<_, ProxyBodyError> {
            let end = rest
                .find("}}")
                .ok_or(ProxyBodyError::InvalidPlaceholder)
                .attach_printable("The placeholder is not closed with `}}`")?;
            let inner = &rest[..end];
            let (field, modifier) = inner
                .split_once('|')
                .map_or((inner, None), |(field, modifier)| {
                    (field, Some(modifier.trim()))
                });
            let field = field
                .trim()
                .strip_prefix('$')
                .ok_or(ProxyBodyError::InvalidPlaceholder)
                .attach_printable("The field name does not start with `$`")?;
            when(
                field.is_empty() || !field.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'),
                || {
                    Err(report!(ProxyBodyError::InvalidPlaceholder))
                        .attach_printable("The field name is empty or has an unsupported character")
                },
            )?;
            let modifier = modifier
                .map(|name| {
                    name.parse::<Modifier>()
                        .change_context(ProxyBodyError::InvalidPlaceholder)
                        .attach_printable_lazy(|| format!("Unknown modifier on field {field}"))
                })
                .transpose()?;
            Ok((Placeholder { field, modifier }, end + 4))
        })
        .transpose()
}

/// Replace every placeholder in `template` with its scalar vault value, escaped for
/// the surrounding format.
pub(super) fn substitute(
    template: &str,
    vault: &Value,
    escape: impl Fn(&str) -> String,
) -> CustomResult<String, ProxyBodyError> {
    let mut output = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        output.push_str(&rest[..start]);
        rest = &rest[start..];
        match parse_placeholder(rest)? {
            Some((placeholder, consumed)) => {
                // A field stored without a value, such as an optional cardholder name, is skipped:
                // the connector decides whether it is required.
                if let Some(text) = scalar(vault, &placeholder)? {
                    output.push_str(&escape(&text));
                }
                rest = &rest[consumed..];
            }
            // Not a placeholder: keep the `{{` as text.
            None => {
                output.push_str("{{");
                rest = &rest[2..];
            }
        }
    }
    output.push_str(rest);
    Ok(output)
}

/// Check the syntax of every placeholder in `template`.
pub(super) fn validate_placeholders(template: &str) -> CustomResult<(), ProxyBodyError> {
    template
        .match_indices("{{")
        .try_for_each(|(start, _)| parse_placeholder(&template[start..]).map(|_| ()))
}

/// Whether `template` contains at least one placeholder.
pub(super) fn has_reference(template: &str) -> CustomResult<bool, ProxyBodyError> {
    // The first valid or malformed placeholder decides; other `{{` text is skipped.
    template
        .match_indices("{{")
        .find_map(|(start, _)| parse_placeholder(&template[start..]).transpose())
        .transpose()
        .map(|placeholder| placeholder.is_some())
}
