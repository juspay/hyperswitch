//! deja: stand-ins for the binds of a database query, by the type of the column each is bound to.
//!
//! A query's binds are collected from the statement, where nothing says which are secret. Two
//! things do say it, and both are types:
//!
//! - the model type of the rows a query returns, whose fields mark the secret columns of its
//!   table (`diesel_models::query::deja_rows` reports them here as it captures the rows);
//! - the type of the query itself, which names the Rust type bound to each column it filters on
//!   (`Eq<users::columns::email, Bound<Text, pii::Email>>`).
//!
//! The statement says which column each bind belongs to. A bind of a secret column is replaced
//! by the same stand-in its value has in the rows.

use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, RwLock},
};

use super::RecordedRequestStandIn;
use crate::stand_in_values;

/// What a secret column holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A secret value: text, a number, or JSON.
    Secret,
    /// Ciphertext (`common_utils::encryption::Encryption`).
    Ciphertext,
}

/// The secret columns of each table, as the types have said so far.
static SECRET_COLUMNS: LazyLock<RwLock<HashMap<String, HashMap<String, Kind>>>> =
    LazyLock::new(Default::default);

/// Rust types that mark a bound value secret, as they appear in a query's type.
const SECRET_TYPES: [(&str, Kind); 4] = [
    ("::encryption::Encryption", Kind::Ciphertext),
    ("::Secret<", Kind::Secret),
    ("::StrongSecret<", Kind::Secret),
    ("::pii::Email", Kind::Secret),
];

/// Records that `columns` of `table` are secret, as the type of its rows says.
pub fn learn(table: &str, columns: impl IntoIterator<Item = (String, Kind)>) {
    let mut columns = columns.into_iter().peekable();
    if columns.peek().is_none() {
        return;
    }
    if let Ok(mut secret) = SECRET_COLUMNS.write() {
        secret.entry(table.to_owned()).or_default().extend(columns);
    }
}

fn secret_columns(table: &str) -> HashMap<String, Kind> {
    SECRET_COLUMNS
        .read()
        .ok()
        .and_then(|secret| secret.get(table).cloned())
        .unwrap_or_default()
}

/// Replaces the binds of secret columns in a database event's args, and returns the binds it
/// replaced. A bind whose column is not known to be secret is left for the caller.
pub(super) fn stand_in(args: &mut serde_json::Value) -> HashSet<String> {
    let mut replaced = HashSet::new();
    let (Some(table), Some(sql)) = (
        args.get("table").and_then(serde_json::Value::as_str),
        args.get("sql").and_then(serde_json::Value::as_str),
    ) else {
        return replaced;
    };
    if let Some(query) = args
        .pointer("/inputs/predicate/type")
        .and_then(serde_json::Value::as_str)
    {
        learn(table, filtered_secret_columns(query));
    }
    let secret = secret_columns(table);
    let columns = bind_columns(sql);
    let Some(binds) = args
        .pointer_mut("/inputs/binds")
        .and_then(serde_json::Value::as_object_mut)
    else {
        return replaced;
    };
    for (bind, column) in columns {
        let (Some(&kind), Some(value)) = (secret.get(&column), binds.get_mut(&bind)) else {
            continue;
        };
        if let Some(stand_in) = column_stand_in(value, kind) {
            *value = stand_in;
        }
        replaced.insert(bind);
    }
    replaced
}

/// The stand-in for a secret column's value as a bind spells it. `None` for a null.
fn column_stand_in(value: &serde_json::Value, kind: Kind) -> Option<serde_json::Value> {
    if value.is_null() {
        return None;
    }
    let mask = match kind {
        Kind::Ciphertext => stand_in_values::CIPHERTEXT_MASK_PREFIX,
        Kind::Secret => "***",
    };
    // `bytea` is bound as `\x…` hex.
    if let Some(bytes) = value
        .as_str()
        .and_then(|text| text.strip_prefix("\\x"))
        .and_then(decode_hex)
    {
        let stand_in = stand_in_values::secret_bytes(&bytes, Some(mask));
        return Some(format!("\\x{}", encode_hex(&stand_in)).into());
    }
    // The same rule the rows are replaced by: the value against its mask.
    let (stand_in, _, _) = RecordedRequestStandIn::from_diff(
        value,
        &serde_json::Value::String(mask.to_owned()),
        stand_in_values::is_kept_real,
    );
    let mut replaced = value.clone();
    stand_in.write_into(&mut replaced).then_some(replaced)
}

/// The secret columns a query filters on, from its type: each `…::columns::NAME` followed by
/// the `Bound<SqlType, RustType>` it is compared with.
fn filtered_secret_columns(query: &str) -> Vec<(String, Kind)> {
    const COLUMN: &str = "::columns::";
    const BOUND: &str = "::Bound<";
    let mut secret = Vec::new();
    let mut rest = query;
    while let Some(at) = rest.find(COLUMN) {
        rest = rest.get(at + COLUMN.len()..).unwrap_or_default();
        let name: String = rest
            .chars()
            .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
            .collect();
        // The value bound to this column, when one is before the next column.
        let next_column = rest.find(COLUMN).unwrap_or(rest.len());
        let Some(bound) = rest.find(BOUND).filter(|bound| *bound < next_column) else {
            continue;
        };
        let bound_types = rest
            .get(bound + BOUND.len()..next_column)
            .unwrap_or_default();
        let kind = SECRET_TYPES
            .iter()
            .find(|(marker, _)| bound_types.contains(marker))
            .map(|(_, kind)| *kind);
        if let Some(kind) = kind.filter(|_| !name.is_empty()) {
            secret.push((name, kind));
        }
    }
    secret
}

/// Each bind of a statement with the column it belongs to: `("$3", "email")`. A bind whose
/// column the statement does not plainly name is left out.
fn bind_columns(sql: &str) -> Vec<(String, String)> {
    match sql.strip_prefix("INSERT INTO ") {
        Some(insert) => inserted_columns(insert).unwrap_or_default(),
        None => compared_columns(sql),
    }
}

/// `"t" ("a", "b") VALUES ($1, DEFAULT)`: columns and values pair up by position. `None` for
/// anything else, such as several rows.
fn inserted_columns(insert: &str) -> Option<Vec<(String, String)>> {
    let (_, rest) = insert.split_once(" (")?;
    let (columns, rest) = rest.split_once(") VALUES (")?;
    let (values, rest) = rest.split_once(')')?;
    if rest.trim_start().starts_with(',') {
        return None;
    }
    let columns: Vec<&str> = columns
        .split(", ")
        .map(|column| column.trim_matches('"'))
        .collect();
    let values: Vec<&str> = values.split(", ").map(str::trim).collect();
    (columns.len() == values.len()).then(|| {
        columns
            .into_iter()
            .zip(values)
            .filter(|(_, value)| value.starts_with('$'))
            .map(|(column, bind)| (bind.to_owned(), column.to_owned()))
            .collect()
    })
}

/// `"t"."a" = $1`, `"a" IN ($2, $3)`, `"a" = ANY($4)`: each bind with the quoted name before
/// its comparison.
fn compared_columns(sql: &str) -> Vec<(String, String)> {
    const COMPARISONS: [&str; 10] = [
        "<>", "!=", "<=", ">=", "=", "<", ">", " ILIKE", " LIKE", " IN",
    ];
    let mut columns = Vec::new();
    for (at, _) in sql.match_indices('$') {
        let digits: String = sql
            .get(at + 1..)
            .unwrap_or_default()
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        if digits.is_empty() {
            continue;
        }
        let mut before = sql.get(..at).unwrap_or_default().trim_end();
        // Earlier binds of the same list (`$4, ` before `$5`), then the list's opening.
        while let Some(list) = before.strip_suffix(',').map(str::trim_end) {
            let earlier = list.trim_end_matches(|ch: char| ch.is_ascii_digit());
            match earlier
                .strip_suffix('$')
                .filter(|_| earlier.len() < list.len())
            {
                Some(list) => before = list.trim_end(),
                None => break,
            }
        }
        if let Some(opened) = before.strip_suffix('(') {
            before = opened.trim_end();
            before = before.strip_suffix("ANY").map_or(before, str::trim_end);
        }
        let Some(compared) = COMPARISONS
            .iter()
            .find_map(|comparison| before.strip_suffix(comparison))
        else {
            continue;
        };
        let Some(name) = compared
            .trim_end()
            .strip_suffix('"')
            .and_then(|quoted| quoted.rsplit_once('"'))
            .map(|(_, name)| name)
        else {
            continue;
        };
        columns.push((format!("${digits}"), name.to_owned()));
    }
    columns
}

fn decode_hex(hex: &str) -> Option<Vec<u8>> {
    if hex.is_empty() || !hex.len().is_multiple_of(2) || !hex.is_ascii() {
        return None;
    }
    (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(hex.get(at..at + 2)?, 16).ok())
        .collect()
}

fn encode_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::*;

    fn columns(sql: &str) -> Vec<(String, String)> {
        bind_columns(sql)
    }

    fn pair(bind: &str, column: &str) -> (String, String) {
        (bind.to_owned(), column.to_owned())
    }

    #[test]
    fn an_insert_pairs_columns_and_binds_by_position() {
        let sql = r#"INSERT INTO "users" ("user_id", "email", "totp_secret", "name") VALUES ($1, $2, DEFAULT, $3)"#;
        assert_eq!(
            columns(sql),
            [
                pair("$1", "user_id"),
                pair("$2", "email"),
                pair("$3", "name")
            ]
        );
        // Several rows are not paired at all.
        let rows = r#"INSERT INTO "users" ("user_id") VALUES ($1), ($2)"#;
        assert!(columns(rows).is_empty());
    }

    #[test]
    fn a_filter_and_an_update_name_the_column_before_each_bind() {
        let sql = r#"UPDATE "payment_attempt" SET "net_amount" = $1, "customer_acceptance" = $2 WHERE (("payment_attempt"."attempt_id" = $3) AND ("payment_attempt"."status" IN ($4, $5)))"#;
        assert_eq!(
            columns(sql),
            [
                pair("$1", "net_amount"),
                pair("$2", "customer_acceptance"),
                pair("$3", "attempt_id"),
                pair("$4", "status"),
                pair("$5", "status"),
            ]
        );
        let any = r#"SELECT 1 FROM "users" WHERE "users"."email" = ANY($1) AND "users"."created_at" >= $2 LIMIT $3"#;
        assert_eq!(
            columns(any),
            [pair("$1", "email"), pair("$2", "created_at")]
        );
    }

    #[test]
    fn a_query_type_names_the_secret_columns_it_filters_on() {
        let query = "Grouped<And<Grouped<Eq<diesel_models::schema::users::columns::email, \
            diesel::expression::bound::Bound<diesel::sql_types::Text, common_utils::pii::Email>>>, \
            Grouped<Eq<diesel_models::schema::users::columns::is_active, \
            diesel::expression::bound::Bound<diesel::sql_types::Nullable<diesel::sql_types::Bool>, bool>>>, \
            Grouped<Eq<diesel_models::schema::users::columns::name, \
            diesel::expression::bound::Bound<diesel::sql_types::Text, \
            hyperswitch_masking::secret::Secret<alloc::string::String>>>>>>";
        assert_eq!(
            filtered_secret_columns(query),
            [
                ("email".to_owned(), Kind::Secret),
                ("name".to_owned(), Kind::Secret)
            ]
        );
    }

    #[test]
    fn binds_of_secret_columns_get_the_stand_ins_their_rows_get() {
        learn(
            "binds_test_users",
            [
                ("name".to_owned(), Kind::Secret),
                ("key".to_owned(), Kind::Ciphertext),
            ],
        );
        let sealed: Vec<u8> = (0..40).collect();
        let mut args = serde_json::json!({
            "table": "binds_test_users",
            "sql": r#"INSERT INTO "binds_test_users" ("id", "email", "name", "key", "note") VALUES ($1, $2, $3, $4, $5)"#,
            "inputs": {
                "binds": {
                    "$1": "user_1", "$2": "jane.carter@example.com", "$3": "Jane Carter",
                    "$4": format!("\\x{}", encode_hex(&sealed)), "$5": null
                },
                "predicate": { "type": "Eq<schema::binds_test_users::columns::email, \
                    diesel::expression::bound::Bound<diesel::sql_types::Text, common_utils::pii::Email>>" }
            }
        });
        let replaced = stand_in(&mut args);
        assert_eq!(
            replaced,
            HashSet::from(["$2".to_owned(), "$3".to_owned(), "$4".to_owned()])
        );

        let binds = &args["inputs"]["binds"];
        assert_eq!(binds["$1"], "user_1");
        assert_eq!(
            binds["$2"],
            stand_in_values::text("jane.carter@example.com")
        );
        assert_eq!(binds["$3"], stand_in_values::text("Jane Carter"));
        let stand_in_key = stand_in_values::ciphertext(&sealed);
        assert_eq!(binds["$4"], format!("\\x{}", encode_hex(&stand_in_key)));
        assert!(binds["$5"].is_null());
    }
}
