//! The runtime schema: every table, column, key and index as the Postgres migrations define them,
//! read from the catalog by `scripts/mongo/gen_runtime_schema.sh`. MongoDB enforces the same
//! rules from it: the collection validator checks column types, nullability, lengths and enum
//! labels, unique indexes keep keys unique, and inserts fill column defaults.

use std::{collections::HashMap, sync::OnceLock};

use bson::{spec::BinarySubtype, Binary, Bson, Document};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct RuntimeSchema {
    /// The newest migration the schema was read after. Diesel orders versions as text.
    pub version: String,
    pub tables: HashMap<String, TableSchema>,
    /// Labels of each Postgres enum type.
    pub enums: HashMap<String, Vec<String>>,
}

#[derive(Debug, Deserialize)]
pub struct TableSchema {
    pub columns: Vec<ColumnSchema>,
    pub primary_key: Vec<String>,
    #[serde(default)]
    pub unique: Vec<IndexSchema>,
    #[serde(default)]
    pub indexes: Vec<IndexSchema>,
}

#[derive(Debug, Deserialize)]
pub struct ColumnSchema {
    pub name: String,
    /// `varchar`, `text`, `bool`, `int2`, `int4`, `int8`, `timestamp`, `json`, `jsonb`, `bytea`,
    /// `enum` or `array`.
    #[serde(rename = "type")]
    pub column_type: String,
    /// The element type of an `array`.
    pub element: Option<String>,
    /// The Postgres enum type of an `enum`, or of an `array` of enums.
    #[serde(rename = "enum")]
    pub enum_type: Option<String>,
    pub nullable: bool,
    pub max_length: Option<u32>,
    pub default: Option<ColumnDefault>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ColumnDefault {
    /// `nextval('<name>')`.
    Sequence { name: String },
    /// `now()` or `CURRENT_TIMESTAMP`.
    Now,
    /// Seconds since 1970 with microseconds, as text.
    EpochSecondsText,
    /// A constant, as Postgres evaluates it.
    Literal { value: serde_json::Value },
}

#[derive(Debug, Clone, Deserialize)]
pub struct IndexSchema {
    pub name: String,
    /// Column names, or the SQL text of an expression element.
    pub columns: Vec<String>,
    /// The `WHERE` clause of a partial index.
    pub predicate: Option<String>,
    #[serde(default)]
    pub expression: bool,
}

#[cfg(feature = "v1")]
pub(super) const SCHEMA_JSON: &str = include_str!("schema_v1.json");
#[cfg(all(feature = "v2", not(feature = "v1")))]
pub(super) const SCHEMA_JSON: &str = include_str!("schema_v2.json");
#[cfg(not(any(feature = "v1", feature = "v2")))]
pub(super) const SCHEMA_JSON: &str = include_str!("schema_v1.json");

/// The schema this binary was built with.
pub fn runtime_schema() -> Result<&'static RuntimeSchema, String> {
    static SCHEMA: OnceLock<Result<RuntimeSchema, String>> = OnceLock::new();
    SCHEMA
        .get_or_init(|| serde_json::from_str(SCHEMA_JSON).map_err(|error| error.to_string()))
        .as_ref()
        .map_err(Clone::clone)
}

impl RuntimeSchema {
    pub fn table(&self, name: &str) -> Result<&TableSchema, String> {
        self.tables
            .get(name)
            .ok_or_else(|| format!("table `{name}` is not in the runtime schema"))
    }
}

impl TableSchema {
    pub fn column(&self, name: &str) -> Option<&ColumnSchema> {
        self.columns.iter().find(|column| column.name == name)
    }
}

impl ColumnSchema {
    /// The BSON types a non-null value of this column is stored as. JSON columns take any value.
    pub fn bson_types(&self) -> Option<&'static [&'static str]> {
        scalar_bson_types(&self.column_type)
    }
}

fn scalar_bson_types(column_type: &str) -> Option<&'static [&'static str]> {
    match column_type {
        "varchar" | "text" | "enum" => Some(&["string"]),
        "bool" => Some(&["bool"]),
        // Every integer is written as Int64 and range-checked by the validator.
        "int2" | "int4" | "int8" | "timestamp" => Some(&["long"]),
        "bytea" => Some(&["binData"]),
        "array" => Some(&["array"]),
        _ => None,
    }
}

/// The range of an integer column.
pub fn integer_range(column_type: &str) -> Option<(i64, i64)> {
    match column_type {
        "int2" => Some((i16::MIN.into(), i16::MAX.into())),
        "int4" => Some((i32::MIN.into(), i32::MAX.into())),
        _ => None,
    }
}

/// Puts a document encoded by `MongoDocument` into its stored form: `bytea` columns, which serde
/// writes as arrays of integers, become BSON binary, and integers in arrays become Int64.
pub fn to_stored(table: &TableSchema, document: &mut Document) -> Result<(), String> {
    for (name, value) in document.iter_mut() {
        let Some(column) = table.column(name) else {
            return Err(format!("column `{name}` is not in the runtime schema"));
        };
        if column.column_type == "bytea" {
            *value = bytes_to_binary(name, std::mem::take(value))?;
        }
    }
    Ok(())
}

/// Puts a stored document back into the form `MongoDocument` decodes.
pub fn from_stored(document: &mut Document) {
    for (_, value) in document.iter_mut() {
        if let Bson::Binary(binary) = value {
            let bytes = std::mem::take(&mut binary.bytes);
            *value = Bson::Array(
                bytes
                    .into_iter()
                    .map(|byte| Bson::Int64(byte.into()))
                    .collect(),
            );
        }
    }
}

fn bytes_to_binary(column: &str, value: Bson) -> Result<Bson, String> {
    match value {
        Bson::Array(items) => items
            .into_iter()
            .map(|item| match item {
                Bson::Int32(byte) => u8::try_from(byte).ok(),
                Bson::Int64(byte) => u8::try_from(byte).ok(),
                _ => None,
            })
            .collect::<Option<Vec<u8>>>()
            .map(|bytes| {
                Bson::Binary(Binary {
                    subtype: BinarySubtype::Generic,
                    bytes,
                })
            })
            .ok_or_else(|| format!("column `{column}` holds a non-byte array")),
        Bson::Binary(binary) => Ok(Bson::Binary(binary)),
        Bson::Null => Ok(Bson::Null),
        other => Err(format!("column `{column}` expects bytes, found {other:?}")),
    }
}

/// The stored value of a literal default.
pub fn literal_default(column: &ColumnSchema, value: &serde_json::Value) -> Result<Bson, String> {
    let bson = bson::to_bson(value).map_err(|error| error.to_string())?;
    Ok(match (column.column_type.as_str(), bson) {
        ("int2" | "int4" | "int8", Bson::Int32(number)) => Bson::Int64(number.into()),
        ("bytea", bson) => bytes_to_binary(&column.name, bson)?,
        (_, bson) => bson,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn schema_parses_and_covers_payments() {
        let schema = runtime_schema().unwrap();
        let intent = schema.table("payment_intent").unwrap();
        assert!(!intent.primary_key.is_empty());
        assert!(intent.column("created_at").is_some());
        for table in schema.tables.values() {
            for column in &table.columns {
                if let Some(enum_type) = &column.enum_type {
                    assert!(schema.enums.contains_key(enum_type), "{enum_type}");
                }
            }
        }
    }

    #[test]
    fn bytes_round_trip_as_binary() {
        let schema = runtime_schema().unwrap();
        let table = schema.table("payment_methods").unwrap();
        let column = table
            .columns
            .iter()
            .find(|column| column.column_type == "bytea")
            .unwrap();
        let mut document = bson::doc! { column.name.as_str(): [1_i64, 255_i64] };
        to_stored(table, &mut document).unwrap();
        assert!(matches!(document.get(&column.name), Some(Bson::Binary(_))));
        from_stored(&mut document);
        assert_eq!(
            document.get(&column.name),
            Some(&Bson::Array(vec![Bson::Int64(1), Bson::Int64(255)]))
        );
    }
}
