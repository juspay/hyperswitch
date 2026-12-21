//! MongoDB filters with the meaning the same predicate has in SQL. A comparison with NULL is never
//! true in SQL, so `col = NULL`, `col IN (NULL)` and `col <> ALL(…, NULL, …)` match no row, and
//! `col <> x` does not match a NULL `col`.

use bson::{doc, Bson, Document};
use serde::Serialize;
use time::PrimitiveDateTime;

use super::MongoExact;

/// Marks a column whose values go through serde, like the document codec does.
#[derive(Debug, Clone, Copy)]
pub struct Ser;

/// Marks a `timestamp` column, stored as Int64 microseconds.
#[derive(Debug, Clone, Copy)]
pub struct Ts;

/// A value compared with a column of kind `K`, encoded the way the codec stores that column.
pub trait MongoValue<K> {
    fn to_mongo(&self) -> Result<Bson, String>;
}

impl<V: Serialize> MongoValue<Ser> for V {
    fn to_mongo(&self) -> Result<Bson, String> {
        let json = serde_json::to_value(self).map_err(|error| error.to_string())?;
        bson::to_bson(&json).map_err(|error| error.to_string())
    }
}

impl MongoValue<Ts> for PrimitiveDateTime {
    fn to_mongo(&self) -> Result<Bson, String> {
        MongoExact::to_bson(self)
    }
}

impl MongoValue<Ts> for Option<PrimitiveDateTime> {
    fn to_mongo(&self) -> Result<Bson, String> {
        MongoExact::to_bson(self)
    }
}

impl<V: MongoValue<Ts>> MongoValue<Ts> for &V {
    fn to_mongo(&self) -> Result<Bson, String> {
        (*self).to_mongo()
    }
}

/// A list compared with a column of kind `K` through `IN` or `<> ALL`.
pub trait MongoList<K> {
    fn to_mongo_list(&self) -> Result<Vec<Bson>, String>;
}

impl<K, V: MongoValue<K>> MongoList<K> for Vec<V> {
    fn to_mongo_list(&self) -> Result<Vec<Bson>, String> {
        self.iter().map(MongoValue::to_mongo).collect()
    }
}

impl<K, V: MongoValue<K>> MongoList<K> for &Vec<V> {
    fn to_mongo_list(&self) -> Result<Vec<Bson>, String> {
        self.iter().map(MongoValue::to_mongo).collect()
    }
}

impl<K, V: MongoValue<K>> MongoList<K> for std::collections::HashSet<V> {
    fn to_mongo_list(&self) -> Result<Vec<Bson>, String> {
        self.iter().map(MongoValue::to_mongo).collect()
    }
}

impl<K, V: MongoValue<K>> MongoList<K> for &[V] {
    fn to_mongo_list(&self) -> Result<Vec<Bson>, String> {
        self.iter().map(MongoValue::to_mongo).collect()
    }
}

/// A filter that no document matches.
pub fn nothing() -> Document {
    doc! { "$expr": { "$literal": false } }
}

pub type Filter = Result<Document, String>;

/// `col = value`.
pub fn eq(column: &str, value: Result<Bson, String>) -> Filter {
    Ok(match value? {
        Bson::Null => nothing(),
        value => doc! { column: { "$eq": value } },
    })
}

/// `left = right` for two columns. Never true when either is NULL, as in SQL: `$gt` null holds
/// for any value but NULL and a missing field.
pub fn columns_equal(left: &str, right: &str) -> Filter {
    let (left, right) = (format!("${left}"), format!("${right}"));
    Ok(doc! { "$expr": { "$and": [
        { "$gt": [&left, Bson::Null] },
        { "$eq": [&left, &right] },
    ] } })
}

/// `col IS NOT DISTINCT FROM value`: NULL equals NULL.
pub fn not_distinct(column: &str, value: Result<Bson, String>) -> Filter {
    Ok(doc! { column: { "$eq": value? } })
}

/// `col IS NULL`. A column left out of a document reads as NULL.
pub fn is_null(column: &str) -> Filter {
    Ok(doc! { column: { "$eq": Bson::Null } })
}

/// `col IS NOT NULL`.
pub fn is_not_null(column: &str) -> Filter {
    Ok(doc! { column: { "$ne": Bson::Null } })
}

/// `col = ANY(values)`. NULLs in the list match nothing.
pub fn eq_any(column: &str, values: Result<Vec<Bson>, String>) -> Filter {
    let values: Vec<Bson> = values?
        .into_iter()
        .filter(|value| *value != Bson::Null)
        .collect();
    Ok(doc! { column: { "$in": values } })
}

/// `col <> ALL(values)`. A NULL column or a NULL in the list makes it never true.
pub fn ne_all(column: &str, values: Result<Vec<Bson>, String>) -> Filter {
    let values = values?;
    if values.contains(&Bson::Null) {
        return Ok(nothing());
    }
    Ok(doc! { column: { "$nin": values, "$ne": Bson::Null } })
}

/// `col <op> value` for `$gt`, `$gte`, `$lt` and `$lte`. MongoDB compares only values of the same
/// type, so a NULL column never matches, as in SQL.
pub fn compare(column: &str, operator: &str, value: Result<Bson, String>) -> Filter {
    Ok(match value? {
        Bson::Null => nothing(),
        value => doc! { column: { operator: value } },
    })
}

/// `col BETWEEN low AND high`.
pub fn between(column: &str, low: Result<Bson, String>, high: Result<Bson, String>) -> Filter {
    match (low?, high?) {
        (Bson::Null, _) | (_, Bson::Null) => Ok(nothing()),
        (low, high) => Ok(doc! { column: { "$gte": low, "$lte": high } }),
    }
}

/// `col LIKE pattern`, with `\` as the escape character as in Postgres.
pub fn like(column: &str, pattern: Result<Bson, String>) -> Filter {
    let pattern = match pattern? {
        Bson::String(pattern) => pattern,
        Bson::Null => return Ok(nothing()),
        other => return Err(format!("LIKE pattern must be text, found {other:?}")),
    };
    Ok(doc! { column: { "$regex": like_to_regex(&pattern), "$options": "s" } })
}

fn like_to_regex(pattern: &str) -> String {
    let mut regex = String::from("^");
    let mut chars = pattern.chars();
    while let Some(character) = chars.next() {
        match character {
            '%' => regex.push_str(".*"),
            '_' => regex.push('.'),
            '\\' => {
                if let Some(escaped) = chars.next() {
                    regex.push_str(&regex_escape(escaped));
                }
            }
            other => regex.push_str(&regex_escape(other)),
        }
    }
    regex.push('$');
    regex
}

fn regex_escape(character: char) -> String {
    if "\\^$.|?*+()[]{}/".contains(character) {
        format!("\\{character}")
    } else {
        character.to_string()
    }
}

pub fn and(left: Filter, right: Filter) -> Filter {
    Ok(doc! { "$and": [left?, right?] })
}

pub fn or(left: Filter, right: Filter) -> Filter {
    Ok(doc! { "$or": [left?, right?] })
}

/// One `ORDER BY` key.
#[derive(Debug, Clone)]
pub struct SortKey {
    pub column: &'static str,
    pub descending: bool,
    /// Postgres sorts NULLs last ascending and first descending; MongoDB sorts them lowest.
    pub nullable: bool,
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn like_matches_postgres() {
        assert_eq!(like_to_regex("test_%"), "^test..*$");
        assert_eq!(like_to_regex(r"pay\_1.%"), r"^pay_1\..*$");
    }

    #[test]
    fn null_comparisons_match_nothing() {
        assert_eq!(eq("a", Ok(Bson::Null)).unwrap(), nothing());
        assert_eq!(
            ne_all("a", Ok(vec![Bson::Int64(1), Bson::Null])).unwrap(),
            nothing()
        );
        assert_eq!(
            eq_any("a", Ok(vec![Bson::Int64(1), Bson::Null])).unwrap(),
            doc! { "a": { "$in": [1_i64] } }
        );
    }
}
