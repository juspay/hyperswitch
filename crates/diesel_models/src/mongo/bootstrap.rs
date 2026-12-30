//! Brings a MongoDB database to the runtime schema, the way migrations bring Postgres to it:
//! one collection per table with a validator enforcing column types, NOT NULL, lengths and enum
//! labels, the unique and plain indexes of the table, and defaults backfilled into columns added
//! since the last run. Safe to run on every start: a database already brought to this binary's
//! schema is left alone.
//!
//! On a sharded cluster the payment collections are also sharded on a hashed `payment_id`, so a
//! payment's intent and attempts sit on one shard and its writes reach only that shard, and
//! `reverse_lookup` on a hashed `lookup_id`, so each lookup row is read and written on one shard,
//! and `process_tracker` on a hashed `id`, so task writes spread over every shard.

use std::collections::{HashMap, HashSet};

use bson::{doc, Bson, Document};
use futures::TryStreamExt;
use mongodb::{options::IndexOptions, Database, IndexModel};

use super::{
    exec::SEQUENCES,
    labels,
    schema::{self, ColumnSchema, IndexSchema, RuntimeSchema, TableSchema},
};

/// The collection recording which schema version a database is at.
pub const SCHEMA_MARKER: &str = "_hs_schema";

/// Change when this file changes what it builds (validators, indexes, backfills) for the same
/// schema, so databases set up by an older binary are set up again.
const BOOTSTRAP_REVISION: u32 = 7;

/// Collections sharded on a hashed key, the second of each pair, when the database is on a
/// sharded cluster. Every other collection stays unsharded, on the database's primary shard.
/// Only collections whose unique keys stay as strict with the shard key in front belong here
/// (see [`led_by`]): `refund` does not, since a merchant may send the same `refund_id` for two
/// payments. `reverse_lookup`'s and `process_tracker`'s only unique key is their shard key.
/// `dispute` and `incremental_authorization` are read by `payment_id` on every payment retrieve
/// and sync; unsharded, each sat on one shard that every flow waited on. Their unique keys not
/// already holding `payment_id` hold an id the router generates at random (`dp_…`, `auth_…`),
/// which with `payment_id` in front stays unique in practice, though MongoDB then checks it per
/// payment only; no code relies on the database rejecting a repeat of one.
/// A collection sharded by hand must be listed too, with the same key: setup drops every index
/// it does not build, and MongoDB lets it drop a shard key's index.
const SHARDED: &[(&str, &str)] = &[
    ("dispute", "payment_id"),
    ("incremental_authorization", "payment_id"),
    ("payment_attempt", "payment_id"),
    ("payment_intent", "payment_id"),
    ("process_tracker", "id"),
    ("reverse_lookup", "lookup_id"),
];

/// Indexes MongoDB needs that the Postgres schema has no counterpart for: (collection, name,
/// columns). `process_tracker`'s: the producer looks tasks up by status and schedule time every
/// few seconds, and without it reads the whole collection, every task ever scheduled.
/// `incremental_authorization`'s: every payment retrieve and sync lists a payment's
/// authorizations, and the only index with `processor_merchant_id` in front then reads every
/// authorization of the merchant. `dispute_dispute_id` and
/// `incremental_authorization_authorization_id_merchant_id`: sharding puts `payment_id` in front
/// of their primary keys, which then no longer serve a lookup by the dispute or authorization id
/// alone, as the legacy `merchant_id` lookups and updates make.
const MONGO_ONLY_INDEXES: &[(&str, &str, &[&str])] = &[
    ("dispute", "dispute_dispute_id", &["dispute_id"]),
    (
        "incremental_authorization",
        "incremental_authorization_authorization_id_merchant_id",
        &["authorization_id", "merchant_id"],
    ),
    (
        "incremental_authorization",
        "incremental_authorization_processor_merchant_id_payment_id",
        &["processor_merchant_id", "payment_id", "created_at"],
    ),
    (
        "process_tracker",
        "process_tracker_status_version_schedule_time",
        &["status", "version", "schedule_time"],
    ),
];

/// What a database was last set up from: the runtime schema and this file's revision. Hashed
/// with the standard library's hasher, which a toolchain update may change: that only costs one
/// more setup.
fn fingerprint(sharded: bool) -> String {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    (BOOTSTRAP_REVISION, schema::SCHEMA_JSON, sharded).hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

#[derive(Debug, thiserror::Error)]
pub enum BootstrapError {
    #[error("runtime schema: {0}")]
    Schema(String),
    #[error("database is at schema version {database}, newer than this binary's {binary}")]
    NewerDatabase { database: String, binary: String },
    #[error("MongoDB: {0}")]
    Mongo(#[from] mongodb::error::Error),
}

pub async fn bootstrap(database: &Database) -> Result<(), BootstrapError> {
    let schema = schema::runtime_schema().map_err(BootstrapError::Schema)?;
    let marker = database.collection::<Document>(SCHEMA_MARKER);
    let recorded = marker.find_one(doc! { "_id": "runtime" }).await?;
    let current = recorded
        .as_ref()
        .and_then(|document| document.get_str("version").ok().map(str::to_owned));
    if let Some(version) = current.filter(|version| *version > schema.version) {
        return Err(BootstrapError::NewerDatabase {
            database: version,
            binary: schema.version.clone(),
        });
    }
    // Every router pod runs this on start, and the backfills below scan whole collections: on
    // a database already set up from this schema, starting would take longer than the pod's
    // health checks allow. The marker is written only once setup has finished, so an
    // interrupted setup runs again.
    let sharded = is_sharded_cluster(database).await?;
    if sharded {
        super::mark_sharded(database.name());
    }
    let fingerprint = fingerprint(sharded);
    if recorded.as_ref().is_some_and(|document| {
        document.get_str("version").ok() == Some(schema.version.as_str())
            && document.get_str("fingerprint").ok() == Some(fingerprint.as_str())
    }) {
        return Ok(());
    }

    let existing: HashSet<String> = database
        .list_collection_names()
        .await?
        .into_iter()
        .collect();
    let mut tables: Vec<_> = schema.tables.iter().collect();
    tables.sort_by_key(|(name, _)| name.as_str());
    for (name, table) in tables {
        let validator = validator(schema, table).map_err(BootstrapError::Schema)?;
        if existing.contains(name) {
            backfill_defaults(database, name, table).await?;
            database
                .run_command(doc! {
                    "collMod": name,
                    "validator": validator,
                    "validationLevel": "strict",
                    "validationAction": "error",
                })
                .await?;
        } else {
            database
                .create_collection(name)
                .validator(validator)
                .validation_level(mongodb::options::ValidationLevel::Strict)
                .validation_action(mongodb::options::ValidationAction::Error)
                .await?;
        }
        let shard_key = SHARDED
            .iter()
            .find(|(collection, _)| sharded && *collection == name.as_str())
            .map(|(_, key)| *key);
        sync_indexes(database, name, table, shard_key).await?;
        if let Some(key) = shard_key {
            shard_collection(database, name, key).await?;
        }
    }
    if !existing.contains(SEQUENCES) {
        database.create_collection(SEQUENCES).await?;
    }

    marker
        .update_one(
            doc! { "_id": "runtime" },
            doc! { "$set": { "version": &schema.version, "fingerprint": &fingerprint } },
        )
        .upsert(true)
        .await?;
    Ok(())
}

/// The `$jsonSchema` of a table: Postgres's column checks, and no other fields.
pub fn validator(schema: &RuntimeSchema, table: &TableSchema) -> Result<Document, String> {
    let mut properties = doc! { "_id": {} };
    for column in &table.columns {
        properties.insert(column.name.clone(), column_rule(schema, column)?);
    }
    let required: Vec<&str> = table
        .columns
        .iter()
        .map(|column| column.name.as_str())
        .collect();
    Ok(doc! {
        "$jsonSchema": {
            "bsonType": "object",
            "required": required,
            "properties": properties,
            "additionalProperties": false,
        }
    })
}

fn column_rule(schema: &RuntimeSchema, column: &ColumnSchema) -> Result<Document, String> {
    let mut rule = Document::new();
    let Some(types) = column.bson_types() else {
        // json and jsonb hold any value; SQL NULL and JSON null are both stored as null.
        return Ok(rule);
    };
    let mut types: Vec<&str> = types.to_vec();
    if column.nullable {
        types.push("null");
    }
    rule.insert("bsonType", types);
    if let Some(max_length) = column.max_length {
        rule.insert("maxLength", i64::from(max_length));
    }
    if let Some((minimum, maximum)) = schema::integer_range(&column.column_type) {
        rule.insert("minimum", minimum);
        rule.insert("maximum", maximum);
    }
    if column.column_type == "enum" {
        let mut labels = stored_labels(schema, column)?;
        if column.nullable {
            labels.push(Bson::Null);
        }
        rule.insert("enum", labels);
    }
    if column.column_type == "array" {
        if let Some(element) = column.element.as_deref() {
            let mut items = Document::new();
            if element == "enum" {
                let mut labels = stored_labels(schema, column)?;
                labels.push(Bson::Null);
                items.insert("enum", labels);
            } else if let Some(element_types) = scalar_types(element) {
                let mut element_types = element_types.to_vec();
                element_types.push("null");
                items.insert("bsonType", element_types);
            }
            if !items.is_empty() {
                rule.insert("items", items);
            }
        }
    }
    Ok(rule)
}

fn scalar_types(column_type: &str) -> Option<&'static [&'static str]> {
    ColumnSchema {
        name: String::new(),
        column_type: column_type.to_owned(),
        element: None,
        enum_type: None,
        nullable: false,
        max_length: None,
        default: None,
    }
    .bson_types()
}

/// The stored labels of an enum column. A Postgres label the Rust enum no longer has cannot be
/// written by this binary, and is left out.
fn stored_labels(schema: &RuntimeSchema, column: &ColumnSchema) -> Result<Vec<Bson>, String> {
    let enum_type = column
        .enum_type
        .as_deref()
        .ok_or_else(|| format!("enum column `{}` names no enum type", column.name))?;
    let labels = schema
        .enums
        .get(enum_type)
        .ok_or_else(|| format!("enum type `{enum_type}` is not in the runtime schema"))?;
    Ok(labels
        .iter()
        .filter_map(|label| labels::stored_label(enum_type, label).ok())
        .map(Bson::String)
        .collect())
}

/// Sets the default of a NOT NULL column on documents written before the column existed, as
/// `ALTER TABLE … ADD COLUMN … DEFAULT` does.
async fn backfill_defaults(
    database: &Database,
    name: &str,
    table: &TableSchema,
) -> Result<(), BootstrapError> {
    let collection = database.collection::<Document>(name);
    for column in table.columns.iter().filter(|column| !column.nullable) {
        let value = match &column.default {
            Some(schema::ColumnDefault::Literal { value }) => match &column.enum_type {
                Some(enum_type) => Bson::String(
                    value
                        .as_str()
                        .ok_or_else(|| BootstrapError::Schema(format!("{value} is not text")))
                        .and_then(|label| {
                            labels::stored_label(enum_type, label).map_err(BootstrapError::Schema)
                        })?,
                ),
                None => schema::literal_default(column, value).map_err(BootstrapError::Schema)?,
            },
            Some(schema::ColumnDefault::Now) => {
                super::MongoExact::to_bson(&common_utils::date_time::now())
                    .map_err(BootstrapError::Schema)?
            }
            _ => continue,
        };
        collection
            .update_many(
                doc! { column.name.as_str(): { "$exists": false } },
                doc! { "$set": { column.name.as_str(): value } },
            )
            .await?;
    }
    Ok(())
}

/// The MongoDB index for a Postgres index, under the same name.
pub fn index_model(table: &TableSchema, index: &IndexSchema, unique: bool) -> IndexModel {
    let columns: Vec<&ColumnSchema> = index
        .columns
        .iter()
        .filter_map(|element| column_of(table, element))
        .collect();
    let keys: Document = columns
        .iter()
        .map(|column| (column.name.clone(), Bson::Int32(1)))
        .collect();
    let mut options = IndexOptions::default();
    options.name = Some(index.name.clone());
    if unique {
        options.unique = Some(true);
        let mut partial = Document::new();
        if !index.expression {
            // Postgres treats NULLs as distinct, so a row with a NULL key column never conflicts.
            // `COALESCE(col, '0')` indexes exist to make NULLs collide, which a plain MongoDB
            // unique index already does.
            for column in columns.iter().filter(|column| column.nullable) {
                if let Some(lowest) = column.bson_types().and_then(lowest_value) {
                    partial.insert(column.name.clone(), doc! { "$gte": lowest });
                }
            }
        }
        if let Some(predicate) = &index.predicate {
            if let Some(column) = is_null_predicate(predicate) {
                partial.insert(column, Bson::Null);
            }
        }
        if !partial.is_empty() {
            options.partial_filter_expression = Some(partial);
        }
    }
    IndexModel::builder().keys(keys).options(options).build()
}

/// The lowest value of a column's one BSON type. `{ col: { $gte: lowest } }` matches every value
/// of that type and no null, as `$type` would; Amazon DocumentDB allows no `$type` in a partial
/// index filter.
fn lowest_value(types: &[&str]) -> Option<Bson> {
    match types {
        ["string"] => Some(Bson::String(String::new())),
        ["long"] => Some(Bson::Int64(i64::MIN)),
        ["bool"] => Some(Bson::Boolean(false)),
        _ => None,
    }
}

/// The column an index element reads: the element itself, or the column inside an expression
/// such as `COALESCE(org_id, '0'::character varying)` or `lower(email)`.
fn column_of<'a>(table: &'a TableSchema, element: &str) -> Option<&'a ColumnSchema> {
    table.column(element).or_else(|| {
        element
            .split(|character: char| !(character.is_alphanumeric() || character == '_'))
            .find_map(|word| table.column(word))
    })
}

/// `(col IS NULL)` gives `col`.
fn is_null_predicate(predicate: &str) -> Option<String> {
    predicate
        .trim_matches(|character| character == '(' || character == ')')
        .strip_suffix(" IS NULL")
        .map(str::to_owned)
}

/// Whether the database is reached through `mongos`, the router of a sharded cluster.
async fn is_sharded_cluster(database: &Database) -> Result<bool, BootstrapError> {
    let hello = database.run_command(doc! { "hello": 1 }).await?;
    Ok(hello.get_str("msg").ok() == Some("isdbgrid"))
}

/// Shard a collection on a hashed key. Sharding it again with the same key changes nothing.
///
/// A user without the `enableSharding` action leaves sharding to an administrator: the
/// collection stays unsharded and works as on a replica set until someone shards it, which the
/// hashed index created beforehand allows at any time, with data in it.
async fn shard_collection(
    database: &Database,
    name: &str,
    key: &str,
) -> Result<(), BootstrapError> {
    const UNAUTHORIZED: i32 = 13;
    let namespace = format!("{}.{name}", database.name());
    let result = database
        .client()
        .database("admin")
        .run_command(doc! { "shardCollection": &namespace, "key": { key: "hashed" } })
        .await;
    match result {
        Err(error)
            if matches!(error.kind.as_ref(), mongodb::error::ErrorKind::Command(command)
                if command.code == UNAUTHORIZED) =>
        {
            router_env::logger::warn!(
                "Not allowed to shard {namespace}. Unless an administrator already has, run: \
                 sh.shardCollection(\"{namespace}\", {{ {key}: \"hashed\" }})"
            );
            Ok(())
        }
        result => result.map(drop).map_err(Into::into),
    }
}

/// A sharded collection enforces a unique index only if the shard key leads it, since each shard
/// checks only its own documents. With the key in front, uniqueness holds per payment only. For
/// the [`SHARDED`] collections that is the same rule: `payment_intent`'s key already holds
/// `payment_id`, and an `attempt_id` is `{payment_id}_{n}`, so it never repeats across payments.
fn led_by(index: &IndexSchema, key: &str) -> IndexSchema {
    let mut index = index.clone();
    index.columns.retain(|column| column != key);
    index.columns.insert(0, key.to_owned());
    index
}

async fn sync_indexes(
    database: &Database,
    name: &str,
    table: &TableSchema,
    shard_key: Option<&str>,
) -> Result<(), BootstrapError> {
    let collection = database.collection::<Document>(name);
    let primary = (!table.primary_key.is_empty()).then(|| IndexSchema {
        name: format!("{name}_pkey"),
        columns: table.primary_key.clone(),
        predicate: None,
        expression: false,
    });
    let models = primary
        .iter()
        .chain(&table.unique)
        .map(|index| match shard_key {
            Some(key) => index_model(table, &led_by(index, key), true),
            None => index_model(table, index, true),
        })
        .chain(shard_key.map(|key| {
            let mut options = IndexOptions::default();
            // shardCollection's own name for it, so a collection sharded by hand keeps its index.
            options.name = Some(format!("{key}_hashed"));
            IndexModel::builder()
                .keys(doc! { key: "hashed" })
                .options(options)
                .build()
        }))
        .chain(
            table
                .indexes
                .iter()
                .map(|index| index_model(table, index, false)),
        )
        .chain(
            MONGO_ONLY_INDEXES
                .iter()
                .filter(|(collection, _, _)| *collection == name)
                .map(|(_, index_name, columns)| {
                    let mut options = IndexOptions::default();
                    options.name = Some((*index_name).to_owned());
                    IndexModel::builder()
                        .keys(
                            columns
                                .iter()
                                .map(|column| (column.to_string(), Bson::Int32(1)))
                                .collect::<Document>(),
                        )
                        .options(options)
                        .build()
                }),
        );
    // MongoDB keeps one index per key pattern and filter, where Postgres may have several (a
    // primary key and a unique constraint on the same columns). The first, strongest one stays.
    let mut wanted: HashMap<String, IndexModel> = HashMap::new();
    let mut patterns = HashSet::new();
    for model in models {
        let filter = model
            .options
            .as_ref()
            .and_then(|options| options.partial_filter_expression.clone());
        if patterns.insert(format!("{:?}{filter:?}", model.keys)) {
            let index_name = model
                .options
                .as_ref()
                .and_then(|options| options.name.clone())
                .unwrap_or_default();
            wanted.insert(index_name, model);
        }
    }

    let existing: Vec<IndexModel> = collection.list_indexes().await?.try_collect().await?;
    for index in existing {
        let Some(index_name) = index
            .options
            .as_ref()
            .and_then(|options| options.name.clone())
        else {
            continue;
        };
        if index_name == "_id_" {
            continue;
        }
        let keep = wanted
            .get(&index_name)
            .is_some_and(|model| same_index(model, &index));
        if keep {
            wanted.remove(&index_name);
        } else {
            collection.drop_index(index_name).await?;
        }
    }
    if !wanted.is_empty() {
        collection.create_indexes(wanted.into_values()).await?;
    }
    Ok(())
}

fn same_index(wanted: &IndexModel, existing: &IndexModel) -> bool {
    let options = |model: &IndexModel| {
        model.options.as_ref().map(|options| {
            (
                options.unique.unwrap_or(false),
                options.partial_filter_expression.clone(),
            )
        })
    };
    // In order: `Document` equality ignores it, and an index on the same columns in another order
    // (a unique key the shard key must lead) is another index.
    wanted.keys.iter().eq(existing.keys.iter()) && options(wanted) == options(existing)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn mongo_only_indexes_name_real_columns() {
        let schema = schema::runtime_schema().unwrap();
        for (collection, _, columns) in MONGO_ONLY_INDEXES {
            let table = &schema.tables[*collection];
            for column in *columns {
                assert!(
                    table.columns.iter().any(|c| c.name == *column),
                    "{collection}.{column}"
                );
            }
        }
    }

    #[test]
    fn every_table_has_a_validator() {
        let schema = schema::runtime_schema().unwrap();
        for table in schema.tables.values() {
            validator(schema, table).unwrap();
        }
    }

    #[test]
    fn unique_indexes_follow_postgres_null_rules() {
        let schema = schema::runtime_schema().unwrap();
        for table in schema.tables.values() {
            for index in &table.unique {
                let model = index_model(table, index, true);
                assert_eq!(
                    model.keys.len(),
                    index.columns.len(),
                    "every element of {} maps to a column",
                    index.name
                );
                if !index.expression {
                    let nullable = index
                        .columns
                        .iter()
                        .filter(|name| table.column(name).is_some_and(|column| column.nullable))
                        .count();
                    let filtered = model
                        .options
                        .and_then(|options| options.partial_filter_expression)
                        .map_or(0, |filter| {
                            filter
                                .values()
                                .filter(|value| value.as_document().is_some())
                                .count()
                        });
                    assert_eq!(
                        filtered, nullable,
                        "{} skips rows with a NULL key",
                        index.name
                    );
                }
            }
        }
    }
    #[test]
    fn sharded_unique_keys_lead_with_the_shard_key() {
        let schema = schema::runtime_schema().unwrap();
        for (name, key) in SHARDED {
            let table = schema.table(name).unwrap();
            assert!(table.column(key).is_some_and(|column| !column.nullable));
            let primary = IndexSchema {
                name: format!("{name}_pkey"),
                columns: table.primary_key.clone(),
                predicate: None,
                expression: false,
            };
            for index in std::iter::once(&primary).chain(&table.unique) {
                let led = led_by(index, key);
                assert_eq!(led.columns.first().map(String::as_str), Some(*key));
                assert_eq!(
                    led.columns.len(),
                    index.columns.len() + usize::from(!index.columns.iter().any(|c| c == key)),
                    "{} keeps its own columns",
                    index.name
                );
            }
        }
    }
}
