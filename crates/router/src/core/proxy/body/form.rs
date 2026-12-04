//! Form-urlencoded bodies: the fields arrive as a JSON object, placeholders are resolved as in
//! JSON, and each field is sent as one `key=value` pair.

use serde_json::{Map, Value};

use super::{json, ProxyBodyError};

/// The form-urlencoded bytes with placeholders replaced by vault values.
pub(super) fn render(
    fields: &Map<String, Value>,
    vault: &Value,
) -> Result<Vec<u8>, ProxyBodyError> {
    let pairs = fields
        .iter()
        .map(|(key, item)| json::resolve(item, vault).map(|item| (key, field_value(item))))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs)
        .finish()
        .into_bytes())
}

/// The text of one field: strings as they are, null as empty, numbers and booleans as their
/// literal, and arrays or objects as JSON text.
fn field_value(item: Value) -> String {
    match item {
        Value::String(text) => text,
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use serde_json::json;

    use super::*;

    fn fields(body: Value) -> Map<String, Value> {
        serde_json::from_value(body).unwrap()
    }

    fn rendered(body: Value, vault: Value) -> String {
        String::from_utf8(render(&fields(body), &vault).unwrap()).unwrap()
    }

    #[test]
    fn resolves_placeholders_and_encodes_fields() {
        // Keys in sorted order, so the result does not depend on serde_json's key order.
        let body = json!({
            "card[exp_month]": "{{$card_exp_month}}",
            "card[number]": "{{$card_number}}",
            "description": "order #1 & more",
        });
        let vault = json!({ "data": { "card_number": "4242 4242", "card_exp_month": 3 } });
        assert_eq!(
            rendered(body, vault),
            "card%5Bexp_month%5D=3&card%5Bnumber%5D=4242+4242&description=order+%231+%26+more"
        );
    }

    #[test]
    fn writes_non_string_values_as_text() {
        let body = json!({ "a": null, "b": true, "c": 1.5, "d": [1, 2], "e": { "f": "g" } });
        assert_eq!(
            rendered(body, json!({})),
            "a=&b=true&c=1.5&d=%5B1%2C2%5D&e=%7B%22f%22%3A%22g%22%7D"
        );
    }

    #[test]
    fn rejects_unknown_vault_field() {
        assert!(matches!(
            render(&fields(json!({ "a": "{{$missing}}" })), &json!({})),
            Err(ProxyBodyError::InvalidField(field)) if field == "missing"
        ));
    }
}
