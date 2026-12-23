//! deja: what a recording holds for the rows a query returns.
//!
//! The rows are typed, so their secrets are found by type (`router_env::deja_stand_in`) and
//! replaced before anything is derived from them. A recording keeps a row twice: as its value,
//! and as the bytes that came over the wire, which replay seeds its database from. The bytes
//! have no type, so for each column whose value was replaced they are written again from the
//! stand-in. When that cannot be done for a column, the rows are recorded without their bytes.
//!
//! Nothing is replaced on replay: a replayed process already runs on stand-ins.

use deja::db::{StateAxis, WireRow};
use router_env::deja_stand_in;
use serde_json::Value;

use super::generics::DejaQueryResult;
use crate::StorageResult;

/// PostgreSQL type OIDs whose binary form this module writes.
mod oid {
    pub const BYTEA: u32 = 17;
    pub const INT8: u32 = 20;
    pub const INT2: u32 = 21;
    pub const INT4: u32 = 23;
    pub const TEXT: u32 = 25;
    pub const JSON: u32 = 114;
    pub const BPCHAR: u32 = 1042;
    pub const VARCHAR: u32 = 1043;
    pub const JSONB: u32 = 3802;
}

/// Rows already given their stand-ins, handed to deja in place of the typed rows.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
struct StoodIn(Value);

/// The recorded output of a row-returning query: deja's own, built from rows whose secrets are
/// replaced by their stand-ins.
pub(super) fn recorded<R: DejaQueryResult>(
    axis: StateAxis,
    table: &str,
    sql: &str,
    captured: &(StorageResult<R>, Option<Vec<WireRow>>),
) -> deja::RecordedOutput {
    let (result, wire) = captured;
    let (Ok(rows), true) = (result, deja_stand_in::is_recording()) else {
        return deja::db::recorded_output_with_wire(axis, table, sql, result, wire.as_deref());
    };
    let real = deja::canonical::to_value_or_null(rows);
    let stood_in = deja_stand_in::capture(rows);
    let wire = wire
        .as_deref()
        .and_then(|wire| stand_in_wire(&real, &stood_in, wire));
    let rows: StorageResult<StoodIn> = Ok(StoodIn(stood_in));
    let mut output = deja::db::recorded_output_with_wire(axis, table, sql, &rows, wire.as_deref());
    if let Some(type_name) = output.result.get_mut("type_name") {
        *type_name = Value::String(std::any::type_name::<R>().to_owned());
    }
    output
}

/// One row, or each row of a list.
fn each_row(rows: &Value) -> Vec<&Value> {
    match rows {
        Value::Array(rows) => rows.iter().collect(),
        row => vec![row],
    }
}

/// `wire` with the bytes of every replaced column written again from its stand-in. `None` when
/// the rows do not line up with their bytes or a stand-in has no wire form.
fn stand_in_wire(real: &Value, stood_in: &Value, wire: &[WireRow]) -> Option<Vec<WireRow>> {
    let (real, stood_in) = (each_row(real), each_row(stood_in));
    if real.len() != stood_in.len() || real.len() > wire.len() {
        return None;
    }
    let mut wire = wire.to_vec();
    for ((real, stood_in), wire) in real.into_iter().zip(stood_in).zip(wire.iter_mut()) {
        let (Some(real), Some(stood_in)) = (real.as_object(), stood_in.as_object()) else {
            // Not a row of named columns: a replaced value cannot be paired with its bytes.
            if real == stood_in {
                continue;
            }
            return None;
        };
        for (name, value) in stood_in {
            if real.get(name) == Some(value) {
                continue;
            }
            let mut columns = wire
                .columns
                .iter_mut()
                .filter(|column| &column.name == name);
            let (Some(column), None) = (columns.next(), columns.next()) else {
                return None;
            };
            column.bytes = match value {
                Value::Null => None,
                value => Some(wire_bytes(value, column.type_oid)?),
            };
        }
    }
    Some(wire)
}

/// `value` in the binary form PostgreSQL sends for a column of type `type_oid`.
fn wire_bytes(value: &Value, type_oid: Option<u32>) -> Option<Vec<u8>> {
    match (type_oid?, value) {
        (oid::TEXT | oid::VARCHAR | oid::BPCHAR, Value::String(text)) => {
            Some(text.clone().into_bytes())
        }
        (oid::BYTEA, Value::Array(bytes)) => bytes
            .iter()
            .map(|byte| byte.as_u64().and_then(|byte| u8::try_from(byte).ok()))
            .collect(),
        (oid::BYTEA, Value::String(text)) => Some(text.clone().into_bytes()),
        (oid::JSON, value) => serde_json::to_vec(value).ok(),
        // `jsonb` leads with a version byte.
        (oid::JSONB, value) => {
            let mut bytes = vec![1];
            serde_json::to_writer(&mut bytes, value).ok()?;
            Some(bytes)
        }
        (oid::INT2, Value::Number(number)) => {
            Some(i16::try_from(number.as_i64()?).ok()?.to_be_bytes().to_vec())
        }
        (oid::INT4, Value::Number(number)) => {
            Some(i32::try_from(number.as_i64()?).ok()?.to_be_bytes().to_vec())
        }
        (oid::INT8, Value::Number(number)) => Some(number.as_i64()?.to_be_bytes().to_vec()),
        _ => None,
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use deja::db::WireColumn;

    use super::*;

    fn column(name: &str, bytes: &[u8], type_oid: u32) -> WireColumn {
        WireColumn {
            name: name.to_owned(),
            bytes: Some(bytes.to_vec()),
            type_oid: Some(type_oid),
        }
    }

    #[test]
    fn the_bytes_of_a_replaced_column_are_written_from_its_stand_in() {
        let real =
            serde_json::json!({ "id": "cus_1", "name": [74, 97], "meta": { "a": "x" }, "age": 41 });
        let stood_in =
            serde_json::json!({ "id": "cus_1", "name": [81, 98], "meta": { "a": "q" }, "age": 77 });
        let wire = vec![WireRow {
            columns: vec![
                column("id", b"cus_1", oid::VARCHAR),
                column("name", b"Ja", oid::BYTEA),
                column("meta", b"\x01{\"a\":\"x\"}", oid::JSONB),
                column("age", &41_i32.to_be_bytes(), oid::INT4),
            ],
        }];
        let replaced = stand_in_wire(&real, &stood_in, &wire).expect("lines up");
        let bytes = |name: &str| {
            replaced[0]
                .columns
                .iter()
                .find(|column| column.name == name)
                .and_then(|column| column.bytes.clone())
                .unwrap()
        };
        assert_eq!(bytes("id"), b"cus_1");
        assert_eq!(bytes("name"), b"Qb");
        assert_eq!(bytes("meta"), b"\x01{\"a\":\"q\"}");
        assert_eq!(bytes("age"), 77_i32.to_be_bytes());
    }

    #[test]
    fn rows_that_do_not_line_up_are_recorded_without_their_bytes() {
        let real = serde_json::json!([{ "name": "Jane" }, { "name": "John" }]);
        let stood_in = serde_json::json!([{ "name": "Qwfp" }, { "name": "Zxcv" }]);
        let one_row = vec![WireRow {
            columns: vec![column("name", b"Jane", oid::TEXT)],
        }];
        assert!(stand_in_wire(&real, &stood_in, &one_row).is_none());
        // A stand-in with no wire form for its column's type.
        let odd = vec![
            WireRow {
                columns: vec![column("name", b"Jane", 1700)],
            },
            WireRow {
                columns: vec![column("name", b"John", 1700)],
            },
        ];
        assert!(stand_in_wire(&real, &stood_in, &odd).is_none());
    }
}
