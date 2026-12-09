//! deja: what a recording holds for the rows a query returns.
//!
//! The rows are typed: a model's fields say which columns are secret (`Secret`, `Email`) and
//! which are ciphertext (`Encryption`). So the stand-in for each is written here, at capture,
//! into both places a recording keeps a row: the result, and the row image replay seeds its
//! database from. A row image holds every column twice, as its value and as the bytes that came
//! over the wire, and both are replaced.
//!
//! Nothing is replaced on replay: a replayed process already runs on stand-ins.

use router_env::request_id::{
    db_binds,
    stand_in::{is_recording, plaintext::typed_into},
};
use serde::Serialize;

use super::generics::DejaQueryResult;
use crate::{errors, metrics, StorageResult};

/// PostgreSQL type OIDs whose binary form is not the bytes of the value's text.
const JSON: u64 = 114;
const JSONB: u64 = 3802;
/// The version byte that leads `jsonb` on the wire.
const JSONB_VERSION: u8 = 1;

/// The recorded output of a row-returning query: deja's own, with every secret in its rows and
/// row images replaced by its stand-in.
pub(super) fn recorded<R: DejaQueryResult>(
    axis: deja::db::StateAxis,
    table: &str,
    sql: &str,
    captured: &(StorageResult<R>, Option<Vec<deja::db::WireRow>>),
) -> deja::RecordedOutput {
    let (result, wire) = captured;
    let mut output = deja::db::recorded_output_with_wire::<R, errors::DatabaseError>(
        axis,
        table,
        sql,
        result,
        wire.as_deref(),
    );
    if let (Ok(rows), true) = (result, is_recording()) {
        if !stand_in(table, rows, &mut output) {
            withhold(table, &mut output);
        }
    }
    output
}

/// Replaces the secrets of `rows` in `output`. `false` when a stand-in has no place in the
/// result or in a row image, and `output` must then not be recorded as it is.
fn stand_in<R: Serialize>(table: &str, rows: &R, output: &mut deja::RecordedOutput) -> bool {
    let Ok(real) = serde_json::to_value(rows) else {
        return false;
    };
    let mut replaced = real.clone();
    // The pairs are learned: a secret hyperswitch generates (a fingerprint secret, a password
    // hash) is first recorded where it is made, by a seam that does not know it is a secret,
    // and the rewrite of that event needs its pair until the seam is typed.
    if !typed_into(rows, &mut replaced) {
        return false;
    }
    if replaced == real {
        return true;
    }
    // What the rows' type marked secret says which of this table's columns are, for its binds.
    db_binds::learn(table, secret_columns(&real, &replaced));
    match output.result.get_mut("value") {
        Some(value) => *value = replaced.clone(),
        None => return false,
    }
    match output.result_image.take() {
        Some(image) => {
            output.result_image = stand_in_images(image, &real, &replaced);
            output.result_image.is_some()
        }
        None => true,
    }
}

/// The columns the stand-in changed: the table's secret columns, each with what it holds.
fn secret_columns(
    real: &serde_json::Value,
    replaced: &serde_json::Value,
) -> Vec<(String, db_binds::Kind)> {
    fn rows(value: &serde_json::Value) -> Vec<&serde_json::Value> {
        match value {
            serde_json::Value::Array(rows) => rows.iter().collect(),
            row => vec![row],
        }
    }
    rows(real)
        .into_iter()
        .zip(rows(replaced))
        .filter_map(|(real, replaced)| Some((real.as_object()?, replaced)))
        .flat_map(|(real, replaced)| {
            real.iter()
                .filter(|(column, value)| replaced.get(column.as_str()) != Some(*value))
                .map(|(column, value)| {
                    // `Encryption` serializes as `{"inner": [bytes]}`.
                    let kind = match value.get("inner") {
                        Some(_) => db_binds::Kind::Ciphertext,
                        None => db_binds::Kind::Secret,
                    };
                    (column.clone(), kind)
                })
        })
        .collect()
}

/// Records that the query ran, and nothing of what it returned.
fn withhold(table: &str, output: &mut deja::RecordedOutput) {
    router_env::logger::warn!(table, "deja: rows withheld from the recording");
    metrics::DEJA_ROWS_WITHHELD.add(1, &[]);
    if let Some(value) = output.result.get_mut("value") {
        *value = serde_json::json!({ "withheld": true });
    }
    output.result_image = None;
}

/// The row images with each column that differs between `real` and `replaced` written from
/// `replaced`. `None` when the images do not line up with the rows, or a column's wire bytes
/// cannot be written.
fn stand_in_images(
    image: serde_json::Value,
    real: &serde_json::Value,
    replaced: &serde_json::Value,
) -> Option<serde_json::Value> {
    fn rows(value: &serde_json::Value) -> Vec<&serde_json::Value> {
        match value {
            serde_json::Value::Array(rows) => rows.iter().collect(),
            row => vec![row],
        }
    }
    let (real, replaced) = (rows(real), rows(replaced));
    let (mut images, is_one) = match image {
        serde_json::Value::Array(images) => (images, false),
        image => (vec![image], true),
    };
    if images.len() != real.len() {
        return None;
    }
    for (image, (real, replaced)) in images.iter_mut().zip(real.into_iter().zip(replaced)) {
        for column in image.get_mut("columns")?.as_array_mut()? {
            let name = column.get("name")?.as_str()?;
            let (Some(value), true) = (replaced.get(name), real.get(name) != replaced.get(name))
            else {
                continue;
            };
            let wire = match column.get("wire") {
                Some(wire) if !wire.is_null() => {
                    let type_oid = column.get("type_oid").and_then(serde_json::Value::as_u64);
                    Some(hex(&wire_bytes(value, type_oid)?))
                }
                _ => None,
            };
            let column = column.as_object_mut()?;
            column.insert("value".to_owned(), value.clone());
            if let Some(wire) = wire {
                column.insert("wire".to_owned(), wire.into());
            }
        }
    }
    match (is_one, images.pop()) {
        (true, image) => image,
        (false, last) => {
            images.extend(last);
            Some(serde_json::Value::Array(images))
        }
    }
}

/// A column's value as PostgreSQL's binary protocol carries it: text as its bytes, `bytea` as
/// its bytes, JSON as its text (after a version byte for `jsonb`). `None` for any other type.
fn wire_bytes(value: &serde_json::Value, type_oid: Option<u64>) -> Option<Vec<u8>> {
    match (type_oid, value) {
        (Some(JSONB), value) => {
            let mut bytes = vec![JSONB_VERSION];
            bytes.extend(serde_json::to_vec(value).ok()?);
            Some(bytes)
        }
        (Some(JSON), value) => serde_json::to_vec(value).ok(),
        (_, serde_json::Value::String(text)) => Some(text.as_bytes().to_vec()),
        // `Encryption` serializes as `{"inner": [bytes]}`, plain bytes as `[bytes]`.
        (_, value) => byte_array(value.get("inner").unwrap_or(value)),
    }
}

fn byte_array(value: &serde_json::Value) -> Option<Vec<u8>> {
    value
        .as_array()?
        .iter()
        .map(|item| item.as_u64().and_then(|byte| u8::try_from(byte).ok()))
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use common_utils::{encryption::Encryption, pii};
    use hyperswitch_masking::Secret;

    use super::*;

    #[derive(Serialize)]
    struct Row {
        id: String,
        email: pii::Email,
        name: Option<Secret<String>>,
        key: Encryption,
        status: String,
    }

    fn row(id: &str) -> Row {
        Row {
            id: id.to_owned(),
            email: "jane.carter@example.com".parse().unwrap(),
            name: Some(Secret::new("Jane Carter".to_owned())),
            key: Encryption::new(Secret::new((0..40).collect::<Vec<u8>>())),
            status: "active".to_owned(),
        }
    }

    /// The output deja builds for `rows`: the result, and one image per row with each column's
    /// value and wire bytes.
    fn output_of<R: Serialize>(rows: &R) -> deja::RecordedOutput {
        let value = serde_json::to_value(rows).unwrap();
        let image = |row: &serde_json::Value| {
            let columns: Vec<serde_json::Value> = row
                .as_object()
                .unwrap()
                .iter()
                .map(|(name, value)| {
                    let type_oid = if name == "key" { 17 } else { 1043 };
                    // A null column has no wire bytes.
                    let wire = wire_bytes(value, Some(type_oid)).map(|bytes| hex(&bytes));
                    serde_json::json!({
                        "name": name, "type_oid": type_oid, "value": value, "wire": wire,
                    })
                })
                .collect();
            serde_json::json!({ "deja_image": "db_row", "table": "users", "columns": columns })
        };
        let images = match &value {
            serde_json::Value::Array(rows) => rows.iter().map(image).collect(),
            row => image(row),
        };
        let mut output = deja::RecordedOutput::new(
            serde_json::json!({ "version": 1, "result": "Ok", "value": value }),
            false,
        );
        output.result_image = Some(images);
        output
    }

    fn column<'a>(image: &'a serde_json::Value, name: &str) -> &'a serde_json::Value {
        image["columns"]
            .as_array()
            .unwrap()
            .iter()
            .find(|column| column["name"] == name)
            .unwrap()
    }

    #[test]
    fn a_row_has_its_secrets_replaced_in_the_result_and_in_its_image() {
        let real = row("user_1");
        let mut output = output_of(&real);
        assert!(stand_in("users", &real, &mut output));

        let recorded = output.result["value"].clone();
        assert_eq!(recorded["id"], "user_1");
        assert_eq!(recorded["status"], "active");
        assert_ne!(recorded["email"], "jane.carter@example.com");
        assert_ne!(recorded["name"], "Jane Carter");
        let sealed: Vec<u8> = (0..40).collect();
        let stand_in_key = router_env::stand_in_values::ciphertext(&sealed);
        assert_eq!(recorded["key"]["inner"], serde_json::json!(stand_in_key));

        // The image holds the same stand-ins, as the value and as the wire bytes.
        let image = output.result_image.unwrap();
        for name in ["email", "name"] {
            let text = recorded[name].as_str().unwrap();
            assert_eq!(column(&image, name)["value"], text);
            assert_eq!(column(&image, name)["wire"], hex(text.as_bytes()));
        }
        assert_eq!(column(&image, "key")["wire"], hex(&stand_in_key));
        assert_eq!(column(&image, "id")["wire"], hex(b"user_1"));
        assert!(!image.to_string().contains(&hex(b"jane.carter@example.com")));
    }

    #[test]
    fn a_row_says_which_columns_of_its_table_are_secret() {
        let real = serde_json::to_value(row("user_1")).unwrap();
        let mut replaced = real.clone();
        assert!(typed_into(&row("user_1"), &mut replaced));
        let mut columns = secret_columns(&real, &replaced);
        columns.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(
            columns,
            [
                ("email".to_owned(), db_binds::Kind::Secret),
                ("key".to_owned(), db_binds::Kind::Ciphertext),
                ("name".to_owned(), db_binds::Kind::Secret),
            ]
        );
    }

    #[test]
    fn rows_keep_their_order_and_a_null_secret_stays_null() {
        let mut second = row("user_2");
        second.name = None;
        let real = vec![row("user_1"), second];
        let mut output = output_of(&real);
        assert!(stand_in("users", &real, &mut output));

        let images = output.result_image.unwrap();
        assert_eq!(column(&images[0], "id")["value"], "user_1");
        assert_eq!(column(&images[1], "id")["value"], "user_2");
        assert!(column(&images[1], "name")["value"].is_null());
        assert!(column(&images[1], "name")["wire"].is_null());
        assert_eq!(
            output.result["value"][0]["email"],
            output.result["value"][1]["email"]
        );
    }

    #[test]
    fn images_that_do_not_line_up_with_the_rows_are_not_recorded() {
        let real = vec![row("user_1"), row("user_2")];
        let mut output = output_of(&real);
        output
            .result_image
            .as_mut()
            .unwrap()
            .as_array_mut()
            .unwrap()
            .pop();
        assert!(!stand_in("users", &real, &mut output));

        withhold("users", &mut output);
        assert!(output.result_image.is_none());
        assert_eq!(
            output.result["value"],
            serde_json::json!({ "withheld": true })
        );
    }

    #[test]
    fn json_columns_are_written_in_their_wire_form() {
        let value = serde_json::json!({ "name": "Qmzu" });
        assert_eq!(
            wire_bytes(&value, Some(JSON)).unwrap(),
            br#"{"name":"Qmzu"}"#
        );
        assert_eq!(wire_bytes(&value, Some(JSONB)).unwrap()[0], JSONB_VERSION);
        assert!(wire_bytes(&serde_json::json!(42), Some(23)).is_none());
    }
}
