//! What the translator has to know about each table that the SQL text does not say.
//!
//! PostgreSQL fills in column defaults, rejects missing NOT NULL values and enforces unique keys.
//! MongoDB does none of that on its own, so this layer does it, from a catalog exported once from
//! the existing schema.
//!
//! The catalog file is read into this module's types exactly once, at startup. Every name, key
//! and default expression is checked then. A catalog that loads cannot fail later: an unreadable
//! default stops the process from starting instead of failing an insert in production.

use std::collections::HashMap;

use error_stack::{report, ResultExt};
use mongodb::bson::Bson;
use serde::Deserialize;

use crate::{
    errors::{CustomResult, MongoInterfaceError},
    types::{ColumnName, IndexName, NonEmpty, TableName},
};

/// What a column is given when an insert does not set it.
#[derive(Debug, Clone, PartialEq)]
pub enum ColumnDefault {
    /// No default: the column is NULL.
    None,
    /// `now()`: the time of the insert.
    Now,
    /// `EXTRACT(epoch FROM now())::text`: the time of the insert as seconds, in text.
    EpochText,
    /// `nextval(...)`: the next number of the column's sequence.
    Sequence,
    /// A fixed value.
    Constant(Bson),
}

impl ColumnDefault {
    /// Read a default expression as PostgreSQL prints it, for a column of the given type name.
    fn parse(expression: &str, type_name: &str) -> Option<Self> {
        let trimmed = expression.trim();
        let lower = trimmed.to_ascii_lowercase();
        // PostgreSQL wraps some expressions as `(now())::timestamp without time zone`.
        let unwrapped = lower.trim_start_matches('(');
        if lower.starts_with("null") {
            return Some(Self::None);
        }
        if lower.starts_with("nextval(") {
            return Some(Self::Sequence);
        }
        if unwrapped.starts_with("extract(epoch from now())") {
            return Some(Self::EpochText);
        }
        if unwrapped.starts_with("now()") || unwrapped.starts_with("current_timestamp") {
            return Some(Self::Now);
        }
        if lower == "true" || lower == "false" {
            return Some(Self::Constant(Bson::Boolean(lower == "true")));
        }
        if let Ok(number) = trimmed.parse::<i64>() {
            return Some(Self::Constant(Bson::Int64(number)));
        }
        // `'literal'::type`
        let (literal, _cast) = trimmed.strip_prefix('\'')?.rsplit_once('\'')?;
        let literal = literal.replace("''", "'");
        Some(Self::Constant(if matches!(type_name, "json" | "jsonb") {
            Bson::try_from(serde_json::from_str::<serde_json::Value>(&literal).ok()?).ok()?
        } else if type_name.starts_with('_') {
            Bson::Array(
                literal
                    .trim_start_matches('{')
                    .trim_end_matches('}')
                    .split(',')
                    .filter(|item| !item.is_empty())
                    .map(|item| Bson::String(item.trim_matches('"').to_string()))
                    .collect(),
            )
        } else {
            Bson::String(literal)
        }))
    }
}

/// One column of a table.
#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    name: ColumnName,
    not_null: bool,
    default: ColumnDefault,
}

impl Column {
    /// Column name.
    pub fn name(&self) -> &ColumnName {
        &self.name
    }

    /// Whether the column may hold NULL.
    pub fn is_nullable(&self) -> bool {
        !self.not_null
    }

    /// What the column gets when an insert does not set it.
    pub fn default(&self) -> &ColumnDefault {
        &self.default
    }
}

/// The columns of a primary key or unique index. Every column exists in the table.
///
/// PostgreSQL lets any number of rows hold NULL in a unique column. Some of its indexes say
/// otherwise for chosen columns, and those columns are listed here:
/// - `COALESCE(column, '0')` as an index column makes two NULLs equal;
/// - a second index limited to `WHERE column IS NULL` makes rows equal that agree on the other
///   columns and both hold NULL.
#[derive(Debug, Clone, PartialEq)]
pub struct UniqueKey {
    columns: NonEmpty<ColumnName>,
    null_is_a_value: Vec<ColumnName>,
}

impl UniqueKey {
    /// The key's columns.
    pub fn columns(&self) -> &NonEmpty<ColumnName> {
        &self.columns
    }

    /// Whether two rows that both hold NULL in this column are equal as far as this key goes.
    pub fn null_is_a_value(&self, column: &ColumnName) -> bool {
        self.null_is_a_value.contains(column)
    }
}

/// A unique index that holds only the rows where one column has one value, such as
/// `UNIQUE (id) WHERE status = 'active'`. Rows outside it may repeat the key.
///
/// It is kept apart from [`UniqueKey`]: a condition on its columns does not name one row, and it
/// cannot back an upsert's conflict target.
#[derive(Debug, Clone, PartialEq)]
pub struct LimitedUniqueKey {
    key: UniqueKey,
    column: ColumnName,
    value: String,
}

impl LimitedUniqueKey {
    /// The columns that are unique among the rows it holds.
    pub fn key(&self) -> &UniqueKey {
        &self.key
    }

    /// The column and the value a row must have in it to be held.
    pub fn only_where(&self) -> (&ColumnName, &str) {
        (&self.column, &self.value)
    }
}

/// Reads the `WHERE` clause `column = 'constant'`, as in `((status)::text = 'active'::text)`.
fn equals_constant(predicate: &str) -> Option<(ColumnName, String)> {
    let inner = predicate.trim().trim_start_matches('(').trim_end_matches(')');
    let (left, right) = inner.split_once(" = ")?;
    let column = left.split("::").next()?.trim().trim_start_matches('(').trim_end_matches(')');
    let (literal, _cast) = right.trim().strip_prefix('\'')?.rsplit_once('\'')?;
    Some((ColumnName::new(column.trim()).ok()?, literal.replace("''", "'")))
}

/// One column of a unique index, as PostgreSQL prints it.
#[derive(Debug, Clone, PartialEq)]
struct KeyPart {
    column: ColumnName,
    null_is_a_value: bool,
}

impl KeyPart {
    /// Reads `column` or `COALESCE(column, 'constant'::type)`. Any other expression is refused: a
    /// unique rule that is silently dropped lets duplicates in.
    fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if let Ok(column) = ColumnName::new(text) {
            return Some(Self {
                column,
                null_is_a_value: false,
            });
        }
        let inner = text
            .get(..9)
            .filter(|prefix| prefix.eq_ignore_ascii_case("coalesce("))
            .and_then(|_| text.get(9..)?.strip_suffix(')'))?;
        let (column, fallback) = inner.split_once(',')?;
        // The fallback stands in for NULL, so it has to be a constant.
        fallback.trim().starts_with('\'').then_some(())?;
        Some(Self {
            column: ColumnName::new(column.trim()).ok()?,
            null_is_a_value: true,
        })
    }
}

/// Reads the `WHERE` clause `(column IS NULL)` of a partial unique index.
fn null_only_column(predicate: &str) -> Option<ColumnName> {
    let inner = predicate.trim().trim_start_matches('(').trim_end_matches(')').trim();
    let column = inner.get(..inner.len().checked_sub(8)?)?;
    inner
        .get(column.len()..)
        .filter(|rest| rest.eq_ignore_ascii_case(" is null"))
        .and_then(|_| ColumnName::new(column.trim()).ok())
}

/// An index that is not unique. It changes how fast a read is, never what it returns.
#[derive(Debug, Clone, PartialEq)]
pub struct Index {
    name: IndexName,
    keys: NonEmpty<(ColumnName, Direction)>,
    covers: Covers,
}

/// The sort direction of one index column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// Smallest first.
    Ascending,
    /// Largest first.
    Descending,
}

/// Which rows an index holds.
#[derive(Debug, Clone, PartialEq)]
pub enum Covers {
    /// Every row.
    AllRows,
    /// Rows where this column is not NULL (`WHERE column IS NOT NULL`).
    RowsWith(ColumnName),
    /// Every row, although PostgreSQL's index holds only some: its `WHERE` clause has no
    /// counterpart here. The index is larger than PostgreSQL's and serves the same reads.
    AllRowsInsteadOf(String),
}

impl Index {
    /// The index's name in PostgreSQL, used here too.
    pub fn name(&self) -> &IndexName {
        &self.name
    }

    /// The columns, in order, each with its direction.
    pub fn keys(&self) -> &NonEmpty<(ColumnName, Direction)> {
        &self.keys
    }

    /// Which rows it holds.
    pub fn covers(&self) -> &Covers {
        &self.covers
    }
}

/// An index of PostgreSQL that is left out, and why. Only a non-unique index can end up here: a
/// unique index that cannot be kept stops the catalog from loading.
#[derive(Debug, Clone, PartialEq)]
pub struct SkippedIndex {
    /// The index's name in PostgreSQL.
    pub name: String,
    /// Why it has no counterpart.
    pub reason: String,
}

/// One table.
#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    name: TableName,
    columns: NonEmpty<Column>,
    unique_keys: Vec<UniqueKey>,
    limited_unique_keys: Vec<LimitedUniqueKey>,
    indexes: Vec<Index>,
    skipped_indexes: Vec<SkippedIndex>,
}

impl Table {
    /// Table name.
    pub fn name(&self) -> &TableName {
        &self.name
    }

    /// Columns in declaration order.
    pub fn columns(&self) -> impl Iterator<Item = &Column> {
        self.columns.iter()
    }

    /// Look a column up by name.
    pub fn column(&self, name: &str) -> Option<&Column> {
        self.columns.iter().find(|column| column.name.as_str() == name)
    }

    /// The primary key, if any, followed by every other unique key.
    pub fn unique_keys(&self) -> &[UniqueKey] {
        &self.unique_keys
    }

    /// Unique indexes that hold only some rows.
    pub fn limited_unique_keys(&self) -> &[LimitedUniqueKey] {
        &self.limited_unique_keys
    }

    /// The indexes that are not unique.
    pub fn indexes(&self) -> &[Index] {
        &self.indexes
    }

    /// PostgreSQL indexes that are not unique and have no counterpart here.
    pub fn skipped_indexes(&self) -> &[SkippedIndex] {
        &self.skipped_indexes
    }
}

#[derive(Deserialize)]
struct RawColumn {
    name: ColumnName,
    #[serde(rename = "type")]
    type_name: String,
    #[serde(default)]
    not_null: bool,
    #[serde(default)]
    default: Option<String>,
}

/// A unique index in the catalog file: either its columns, or its columns and `WHERE` clause as
/// PostgreSQL prints them.
#[derive(Deserialize)]
#[serde(untagged)]
enum RawKey {
    Columns(Vec<String>),
    Index {
        columns: Vec<String>,
        #[serde(default, rename = "where")]
        predicate: Option<String>,
    },
}

/// An index that is not unique, as PostgreSQL prints it.
#[derive(Deserialize)]
struct RawIndex {
    name: String,
    columns: Vec<String>,
    #[serde(default)]
    descending: Vec<bool>,
    #[serde(default, rename = "where")]
    predicate: Option<String>,
}

#[derive(Deserialize)]
struct RawTable {
    columns: Vec<RawColumn>,
    #[serde(default)]
    primary_key: Vec<String>,
    #[serde(default)]
    unique: Vec<RawKey>,
    #[serde(default)]
    indexes: Vec<RawIndex>,
}

/// Reads the `WHERE` clause `(column IS NOT NULL)` of a partial index.
fn present_only_column(predicate: &str) -> Option<ColumnName> {
    let inner = predicate.trim().trim_start_matches('(').trim_end_matches(')').trim();
    let column = inner.get(..inner.len().checked_sub(12)?)?;
    inner
        .get(column.len()..)
        .filter(|rest| rest.eq_ignore_ascii_case(" is not null"))
        .and_then(|_| ColumnName::new(column.trim()).ok())
}

impl Index {
    /// Read one non-unique index. An index that cannot be built is reported, not refused: leaving
    /// it out makes some reads slower and no answer wrong.
    fn parse(raw: RawIndex, has_column: impl Fn(&ColumnName) -> bool) -> Result<Self, SkippedIndex> {
        let skipped = |reason: String| SkippedIndex {
            name: raw.name.clone(),
            reason,
        };
        let name = IndexName::new(raw.name.clone()).map_err(|_| skipped("its name is not a plain identifier".to_string()))?;
        let mut keys = Vec::new();
        for (position, part) in raw.columns.iter().enumerate() {
            let column = ColumnName::new(part.trim())
                .ok()
                .filter(|column| has_column(column))
                .ok_or_else(|| skipped(format!("`{part}` is an expression, not a column")))?;
            let direction = match raw.descending.get(position) {
                Some(true) => Direction::Descending,
                Some(false) | None => Direction::Ascending,
            };
            keys.push((column, direction));
        }
        let keys = NonEmpty::new(keys).ok_or_else(|| skipped("it has no columns".to_string()))?;
        let covers = match raw.predicate.as_deref() {
            None => Covers::AllRows,
            Some(predicate) => match present_only_column(predicate).filter(|column| has_column(column)) {
                Some(column) => Covers::RowsWith(column),
                None => Covers::AllRowsInsteadOf(predicate.to_string()),
            },
        };
        Ok(Self { name, keys, covers })
    }
}

impl Table {
    fn parse(name: TableName, raw: RawTable) -> CustomResult<Self, MongoInterfaceError> {
        let invalid = |reason: String| report!(MongoInterfaceError::InvalidCatalog { reason });
        let columns = raw
            .columns
            .into_iter()
            .map(|column| {
                let default = match &column.default {
                    None => ColumnDefault::None,
                    Some(expression) => ColumnDefault::parse(expression, &column.type_name).ok_or_else(|| {
                        invalid(format!("default `{expression}` of `{name}.{}` is not understood", column.name))
                    })?,
                };
                Ok(Column {
                    name: column.name,
                    not_null: column.not_null,
                    default,
                })
            })
            .collect::<CustomResult<Vec<_>, _>>()?;
        let columns = NonEmpty::new(columns).ok_or_else(|| invalid(format!("table `{name}` has no columns")))?;
        let known = |column: &ColumnName| match columns.iter().any(|known| known.name == *column) {
            true => Ok(()),
            false => Err(invalid(format!("key column `{column}` is not a column of `{name}`"))),
        };
        let mut unique_keys = Vec::new();
        let mut limited_unique_keys = Vec::new();
        // Indexes limited to rows where one column is NULL: (that column, the index's columns).
        let mut null_only = Vec::new();
        let indexes = std::iter::once((raw.primary_key, None)).chain(raw.unique.into_iter().map(|key| match key {
            RawKey::Columns(columns) => (columns, None),
            RawKey::Index { columns, predicate } => (columns, predicate),
        }));
        for (parts, predicate) in indexes {
            let parts = parts
                .iter()
                .map(|part| {
                    KeyPart::parse(part)
                        .ok_or_else(|| invalid(format!("unique index column `{part}` of `{name}` is not understood")))
                })
                .collect::<CustomResult<Vec<_>, _>>()?;
            parts.iter().try_for_each(|part| known(&part.column))?;
            let null_is_a_value = parts
                .iter()
                .filter(|part| part.null_is_a_value)
                .map(|part| part.column.clone())
                .collect::<Vec<_>>();
            let Some(key_columns) = NonEmpty::new(parts.into_iter().map(|part| part.column).collect()) else {
                continue;
            };
            match predicate {
                None => unique_keys.push(UniqueKey {
                    columns: key_columns,
                    null_is_a_value,
                }),
                Some(predicate) => {
                    let key = UniqueKey {
                        columns: key_columns,
                        null_is_a_value,
                    };
                    if let Some(column) = null_only_column(&predicate) {
                        known(&column)?;
                        null_only.push((column, key.columns));
                    } else if present_only_column(&predicate).is_some_and(|column| key.columns.iter().any(|own| *own == column)) {
                        // "Unique among rows where a key column is not NULL" is what a unique
                        // key means anyway: rows with NULL in it never collide.
                        unique_keys.push(key);
                    } else if let Some((column, value)) = equals_constant(&predicate) {
                        known(&column)?;
                        limited_unique_keys.push(LimitedUniqueKey { key, column, value });
                    } else {
                        return Err(invalid(format!("unique index of `{name}` limited to `{predicate}` is not understood")));
                    }
                }
            }
        }
        // "Unique over (a, b) where c IS NULL" together with "unique over (a, b, c)" is one rule:
        // unique over (a, b, c) with NULL in c counting as a value. On its own it has no
        // equivalent here, so it is refused.
        for (column, key_columns) in null_only {
            let same_columns = |key: &UniqueKey| {
                key.columns.iter().count() == key_columns.iter().count() + 1
                    && key.columns.iter().all(|other| *other == column || key_columns.iter().any(|own| own == other))
            };
            let full = unique_keys.iter_mut().find(|key| same_columns(key)).ok_or_else(|| {
                invalid(format!(
                    "unique index of `{name}` limited to rows where `{column}` is NULL needs a unique index over the same columns and `{column}`"
                ))
            })?;
            full.null_is_a_value.push(column);
        }
        let mut indexes = Vec::new();
        let mut skipped_indexes = Vec::new();
        for raw in raw.indexes {
            match Index::parse(raw, |column| columns.iter().any(|known| known.name == *column)) {
                Ok(index) => indexes.push(index),
                Err(skipped) => skipped_indexes.push(skipped),
            }
        }
        Ok(Self {
            name,
            columns,
            unique_keys,
            limited_unique_keys,
            indexes,
            skipped_indexes,
        })
    }
}

/// Every table the translator serves.
#[derive(Debug, Clone, Default)]
pub struct Catalog {
    tables: HashMap<TableName, Table>,
    fingerprint: String,
}

/// FNV-1a over the catalog text. It only has to tell catalogs apart, and it must give the same
/// answer in every build, which the standard library's hasher does not promise.
fn fingerprint_of(text: &str) -> String {
    let hash = text
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3));
    format!("{hash:016x}")
}

impl Catalog {
    /// Read and check a catalog from its JSON form.
    pub fn from_json(json: &str) -> CustomResult<Self, MongoInterfaceError> {
        let raw: HashMap<TableName, RawTable> =
            serde_json::from_str(json).map_err(|error| {
                report!(MongoInterfaceError::InvalidCatalog {
                    reason: error.to_string()
                })
            })?;
        let tables = raw
            .into_iter()
            .map(|(name, table)| Ok((name.clone(), Table::parse(name, table)?)))
            .collect::<CustomResult<_, MongoInterfaceError>>()?;
        Ok(Self {
            tables,
            fingerprint: fingerprint_of(json),
        })
    }

    /// Identifies this catalog. A database records the catalogs it was prepared for under this.
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    /// Read and check a catalog from a JSON file.
    pub fn from_file(path: &str) -> CustomResult<Self, MongoInterfaceError> {
        let json = std::fs::read_to_string(path).change_context(MongoInterfaceError::InvalidCatalog {
            reason: format!("cannot read {path}"),
        })?;
        Self::from_json(&json)
    }

    /// Look a table up by the name used in a statement.
    pub fn table(&self, name: &str) -> CustomResult<&Table, MongoInterfaceError> {
        self.tables
            .iter()
            .find_map(|(known, table)| (known.as_str() == name).then_some(table))
            .ok_or_else(|| report!(MongoInterfaceError::UnknownTable { table: name.to_string() }))
    }

    /// All tables.
    pub fn tables(&self) -> impl Iterator<Item = &Table> {
        self.tables.values()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]
    use super::*;

    #[test]
    fn every_default_form_in_the_schema_is_read() {
        for (expression, type_name, expected) in [
            ("NULL::character varying", "varchar", ColumnDefault::None),
            ("false", "bool", ColumnDefault::Constant(Bson::Boolean(false))),
            ("(now())::timestamp without time zone", "timestamp", ColumnDefault::Now),
            ("now()", "timestamp", ColumnDefault::Now),
            ("'pending'::\"IntentStatus\"", "IntentStatus", ColumnDefault::Constant(Bson::String("pending".into()))),
            ("nextval('refund_id_seq'::regclass)", "int4", ColumnDefault::Sequence),
            ("'{}'::jsonb", "jsonb", ColumnDefault::Constant(Bson::Document(Default::default()))),
            ("1", "int4", ColumnDefault::Constant(Bson::Int64(1))),
            ("'{}'::text[]", "_text", ColumnDefault::Constant(Bson::Array(vec![]))),
            ("(EXTRACT(epoch FROM now()))::text", "text", ColumnDefault::EpochText),
        ] {
            assert_eq!(ColumnDefault::parse(expression, type_name), Some(expected), "{expression}");
        }
        assert_eq!(ColumnDefault::parse("gen_random_uuid()", "uuid"), None);
    }

    #[test]
    fn a_bad_catalog_is_rejected_when_loaded() {
        let unknown_default = r#"{"t": {"columns": [{"name": "a", "type": "uuid", "default": "gen_random_uuid()"}]}}"#;
        assert!(Catalog::from_json(unknown_default).is_err());
        let key_on_missing_column = r#"{"t": {"columns": [{"name": "a", "type": "text"}], "primary_key": ["b"]}}"#;
        assert!(Catalog::from_json(key_on_missing_column).is_err());
        let bad_name = r#"{"t": {"columns": [{"name": "a.b", "type": "text"}]}}"#;
        assert!(Catalog::from_json(bad_name).is_err());
    }

    fn table(unique: &str) -> CustomResult<Table, MongoInterfaceError> {
        let json = format!(
            r#"{{"t": {{"columns": [{{"name": "a", "type": "text", "not_null": true}}, {{"name": "b", "type": "text"}}, {{"name": "c", "type": "text"}}], "unique": {unique}}}}}"#
        );
        Catalog::from_json(&json).map(|catalog| catalog.table("t").unwrap().clone())
    }

    #[test]
    fn coalesce_in_a_unique_index_makes_null_a_value() {
        let table = table(r#"[{"columns": ["a", "COALESCE(b, '0'::character varying)"], "where": null}, ["a", "c"]]"#).unwrap();
        let [first, second] = table.unique_keys() else { panic!("two keys") };
        let column = |name: &str| ColumnName::new(name).unwrap();
        assert_eq!(first.columns().iter().map(ColumnName::as_str).collect::<Vec<_>>(), ["a", "b"]);
        assert!(first.null_is_a_value(&column("b")) && !first.null_is_a_value(&column("a")));
        assert!(!second.null_is_a_value(&column("c")));
    }

    #[test]
    fn a_null_only_unique_index_folds_into_the_full_key() {
        let table = table(r#"[["a", "b", "c"], {"columns": ["a", "c"], "where": "(b IS NULL)"}]"#).unwrap();
        let [key] = table.unique_keys() else { panic!("one key") };
        let column = |name: &str| ColumnName::new(name).unwrap();
        assert!(key.null_is_a_value(&column("b")) && !key.null_is_a_value(&column("c")));
    }

    #[test]
    fn a_unique_index_over_some_rows_is_kept_apart() {
        let table = table(r#"[{"columns": ["a"], "where": "((b)::text = 'active'::text)"}, {"columns": ["a", "c"], "where": "(c IS NOT NULL)"}]"#).unwrap();
        // Limited to rows where a key column is not NULL: an ordinary unique key.
        let [plain] = table.unique_keys() else { panic!("one plain key") };
        assert_eq!(plain.columns().iter().map(ColumnName::as_str).collect::<Vec<_>>(), ["a", "c"]);
        // Limited to rows where another column has a value: not a key that names one row.
        let [limited] = table.limited_unique_keys() else { panic!("one limited key") };
        assert_eq!(limited.key().columns().iter().map(ColumnName::as_str).collect::<Vec<_>>(), ["a"]);
        assert_eq!(limited.only_where().0.as_str(), "b");
        assert_eq!(limited.only_where().1, "active");
    }

    #[test]
    fn a_unique_rule_that_cannot_be_kept_is_rejected() {
        // No full key to fold the NULL-only index into.
        assert!(table(r#"[{"columns": ["a", "c"], "where": "(b IS NULL)"}]"#).is_err());
        assert!(table(r#"[{"columns": ["a"], "where": "(b > 'x'::text)"}]"#).is_err());
        assert!(table(r#"[["lower(a)"]]"#).is_err());
        assert!(table(r#"[["COALESCE(b, c)"]]"#).is_err());
    }

    #[test]
    fn other_indexes_are_read_or_reported() {
        let json = r#"{"t": {"columns": [{"name": "a", "type": "text", "not_null": true}, {"name": "b", "type": "text"}, {"name": "c", "type": "text"}], "indexes": [
            {"name": "t_a_b", "columns": ["a", "b"], "descending": [false, true], "where": null},
            {"name": "t_b_present", "columns": ["b"], "descending": [false], "where": "(b IS NOT NULL)"},
            {"name": "t_a_where_equal", "columns": ["a"], "descending": [false], "where": "((b)::text = (c)::text)"},
            {"name": "t_expression", "columns": ["a", "(b::text = c::text)"], "descending": [false, false], "where": null}]}}"#;
        let catalog = Catalog::from_json(json).unwrap();
        let table = catalog.table("t").unwrap();
        let [plain, present, widened] = table.indexes() else { panic!("three indexes") };
        let column = |name: &str| ColumnName::new(name).unwrap();
        assert_eq!(plain.keys().iter().cloned().collect::<Vec<_>>(), [(column("a"), Direction::Ascending), (column("b"), Direction::Descending)]);
        assert_eq!(*plain.covers(), Covers::AllRows);
        assert_eq!(*present.covers(), Covers::RowsWith(column("b")));
        assert!(matches!(widened.covers(), Covers::AllRowsInsteadOf(_)));
        let [skipped] = table.skipped_indexes() else { panic!("one skipped index") };
        assert_eq!(skipped.name, "t_expression");
    }

    #[test]
    fn the_fingerprint_follows_the_catalog_text() {
        let one = Catalog::from_json(r#"{"t": {"columns": [{"name": "a", "type": "text"}]}}"#).unwrap();
        let other = Catalog::from_json(r#"{"t": {"columns": [{"name": "b", "type": "text"}]}}"#).unwrap();
        assert_eq!(one.fingerprint().len(), 16);
        assert_ne!(one.fingerprint(), other.fingerprint());
    }
}
