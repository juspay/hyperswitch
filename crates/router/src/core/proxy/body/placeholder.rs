//! `{{$field}}` and `{{$field | modifier}}` placeholder parsing and vault field lookup, shared by
//! every body format.

use common_utils::{date_time, errors::CustomResult, fp_utils::when};
use error_stack::{report, ResultExt};
use serde_json::Value;

use super::ProxyBodyError;

/// A function applied to a vault value before it is written, as `{{$field | modifier}}`.
#[derive(Clone, Debug)]
pub enum Modifier<'a> {
    /// The value's length in UTF-8 bytes, such as the field lengths a connector needs next to an
    /// encrypted block.
    ByteLength,
    /// A 2- or 4-digit year as 4 digits; 2 digits are taken as the current century.
    ExpYear4,
    /// The value's entry in a `map(from:to,...)` table, so a connector can receive its own code
    /// for a vault value it never sees, such as Fiserv's `SECURE_ECOM` for the ECI `05`. A value
    /// the table does not have is written as having no value, leaving the connector its default.
    Map(Vec<(&'a str, &'a str)>),
}

impl<'a> Modifier<'a> {
    /// Parse a modifier: `byte_length`, `exp_year_4` or `map(from:to,...)`.
    fn parse(spec: &'a str) -> CustomResult<Self, ProxyBodyError> {
        match spec.split_once('(') {
            Some((name, arguments)) if name.trim() == "map" => arguments
                .strip_suffix(')')
                .ok_or(ProxyBodyError::InvalidPlaceholder)
                .attach_printable("The map modifier is not closed with `)`")
                .and_then(parse_map_table)
                .map(Self::Map),
            Some(_) => Err(report!(ProxyBodyError::InvalidPlaceholder))
                .attach_printable("Only the map modifier takes arguments"),
            None => match spec {
                "byte_length" => Ok(Self::ByteLength),
                "exp_year_4" => Ok(Self::ExpYear4),
                _ => Err(report!(ProxyBodyError::InvalidPlaceholder))
                    .attach_printable("Unknown modifier"),
            },
        }
    }

    /// The modified value; `None` when the value is not valid input for the modifier.
    fn apply(&self, value: &str) -> Option<String> {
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
            Self::Map(table) => table
                .iter()
                .find(|(from, _)| *from == value)
                .map(|(_, to)| (*to).to_owned()),
        }
    }
}

/// The `from:to` entries of a `map` table; keys are unique and both sides are non-empty
/// letters, digits or `_`, so a table cannot hold placeholder or body syntax.
fn parse_map_table(table: &str) -> CustomResult<Vec<(&str, &str)>, ProxyBodyError> {
    let is_token = |token: &str| {
        !token.is_empty() && token.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    let entries = table
        .split(',')
        .map(|entry| {
            entry
                .split_once(':')
                .map(|(from, to)| (from.trim(), to.trim()))
                .filter(|&(from, to)| is_token(from) && is_token(to))
                .ok_or(ProxyBodyError::InvalidPlaceholder)
                .attach_printable("A map entry is not `from:to` of letters, digits or `_`")
        })
        .collect::<CustomResult<Vec<_>, ProxyBodyError>>()?;
    let has_duplicate_key = entries.iter().enumerate().any(|(index, (from, _))| {
        entries
            .iter()
            .skip(index + 1)
            .any(|(other, _)| other == from)
    });
    when(has_duplicate_key, || {
        Err(report!(ProxyBodyError::InvalidPlaceholder))
            .attach_printable("A map key appears more than once")
    })?;
    Ok(entries)
}

/// A parsed placeholder: the vault field and an optional modifier.
#[derive(Debug)]
pub struct Placeholder<'a> {
    /// The vault field name
    pub field: &'a str,
    /// The modifier applied to the field's value
    pub modifier: Option<Modifier<'a>>,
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
    match (text, placeholder.modifier.as_ref()) {
        (Some(text), Some(modifier)) => match (modifier.apply(&text), modifier) {
            (Some(modified), _) => Ok(Some(modified)),
            // An unexpected value must not fail the payment; the connector decides without it.
            (None, Modifier::Map(_)) => {
                router_env::logger::warn!(
                    field,
                    "Vault value is not in the placeholder's map table; writing it as no value"
                );
                Ok(None)
            }
            (None, _) => Err(report!(ProxyBodyError::InvalidModifierInput(
                field.to_owned()
            )))
            .attach_printable_lazy(|| format!("The {modifier:?} modifier rejected the value")),
        },
        (text, _) => Ok(text),
    }
}

/// The value of a placeholder that is a whole JSON value: the vault value with its JSON type,
/// or the modified text. A field stored without a value is `null` with or without a modifier.
pub(super) fn value(
    vault: &Value,
    placeholder: &Placeholder<'_>,
) -> CustomResult<Value, ProxyBodyError> {
    match placeholder.modifier {
        None => find_field(vault, placeholder.field)
            .cloned()
            .ok_or_else(|| ProxyBodyError::InvalidField(placeholder.field.to_owned()))
            .attach_printable("The vault record does not have this field"),
        Some(_) => {
            scalar(vault, placeholder).map(|text| text.map_or(Value::Null, Value::String))
        }
    }
}

/// Parse a `{{$field}}` or `{{$field | modifier}}` placeholder at the start of `input`.
/// The placeholder ends at the first `}}`, which a `map` table cannot contain.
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
                .map(|spec| {
                    Modifier::parse(spec)
                        .attach_printable_lazy(|| format!("Invalid modifier on field {field}"))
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

#[cfg(test)]
mod tests {
    const ECI_MAP: &str =
        "{{$eci_indicator | map(05:SECURE_ECOM,02:SECURE_ECOM,07:CHANNEL_ENCRYPTED)}}";

    fn vault(eci_indicator: serde_json::Value) -> serde_json::Value {
        serde_json::json!({ "wallet": { "eci_indicator": eci_indicator, "year": "2027" } })
    }

    #[test]
    fn map_writes_the_table_entry_for_the_vault_value() {
        let rendered = super::substitute(
            &format!("<eci>{ECI_MAP}</eci>"),
            &vault(serde_json::json!("05")),
            str::to_owned,
        )
        .ok();
        assert_eq!(rendered.as_deref(), Some("<eci>SECURE_ECOM</eci>"));
    }

    #[test]
    fn map_writes_a_value_missing_from_the_table_as_no_value() {
        let rendered = super::substitute(
            &format!("<eci>{ECI_MAP}</eci>"),
            &vault(serde_json::json!("99")),
            str::to_owned,
        )
        .ok();
        assert_eq!(rendered.as_deref(), Some("<eci></eci>"));
    }

    #[test]
    fn modifiers_without_a_map_still_reject_invalid_values() {
        let err = super::substitute(
            "{{$year | exp_year_4}}",
            &serde_json::json!({ "year": "203" }),
            str::to_owned,
        )
        .err();
        assert!(matches!(
            err.as_ref().map(|err| err.current_context()),
            Some(super::ProxyBodyError::InvalidModifierInput(field)) if field == "year"
        ));
    }

    #[test]
    fn whole_value_map_is_the_mapped_text_or_null_without_a_value() {
        let placeholder = super::parse_placeholder(ECI_MAP)
            .ok()
            .flatten()
            .map(|(placeholder, _)| placeholder);
        let resolve = |eci_indicator| {
            placeholder
                .as_ref()
                .and_then(|placeholder| super::value(&vault(eci_indicator), placeholder).ok())
        };
        assert_eq!(
            resolve(serde_json::json!("07")),
            Some(serde_json::json!("CHANNEL_ENCRYPTED"))
        );
        assert_eq!(
            resolve(serde_json::Value::Null),
            Some(serde_json::Value::Null)
        );
        assert_eq!(
            resolve(serde_json::json!("99")),
            Some(serde_json::Value::Null)
        );
    }

    #[test]
    fn malformed_modifiers_are_rejected() {
        let templates = [
            "{{$eci | map()}}",
            "{{$eci | map(05)}}",
            "{{$eci | map(:SECURE_ECOM)}}",
            "{{$eci | map(05:SECURE_ECOM}}",
            "{{$eci | map(05:SECURE_ECOM,05:NON_AUTH_ECOM)}}",
            "{{$eci | map(05:SECURE-ECOM)}}",
            "{{$eci | lookup(05:SECURE_ECOM)}}",
            "{{$eci | byte_length(05:SECURE_ECOM)}}",
            "{{$eci | unknown}}",
        ];
        templates.iter().for_each(|template| {
            let err = super::parse_placeholder(template).err();
            assert!(
                matches!(
                    err.as_ref().map(|err| err.current_context()),
                    Some(super::ProxyBodyError::InvalidPlaceholder)
                ),
                "{template} was not rejected as a malformed placeholder"
            );
        });
    }

    #[test]
    fn modifiers_without_arguments_still_apply() {
        let rendered = super::substitute(
            "{{$eci_indicator | byte_length}}/{{$year | exp_year_4}}",
            &vault(serde_json::json!("05")),
            str::to_owned,
        )
        .ok();
        assert_eq!(rendered.as_deref(), Some("2/2027"));
    }
}
