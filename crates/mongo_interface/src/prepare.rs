//! Brings a MongoDB database in line with a catalog, the way a migration job does for PostgreSQL.
//!
//! A PostgreSQL migration acts on every row at once: a new unique index is checked against all of
//! them, and a new NOT NULL column is filled in. MongoDB does neither on its own, so this step
//! does both and then records that it ran.
//!
//! A connection refuses a database with no such record. MongoDB creates a database on its first
//! write, and one that was never prepared has no unique indexes at all, so duplicates would be
//! accepted without any error.
//!
//! Order for a release that changes the schema: prepare with the new catalog, roll out the new
//! code, then prepare once more. The second run fills rows that the old code wrote in between.

use error_stack::{report, ResultExt};
use mongodb::{
    bson::{doc, Bson, Document},
    error::ErrorKind,
    options::IndexOptions,
    sync::{Collection, Database},
    IndexModel,
};

use crate::{
    catalog::{Catalog, ColumnDefault, Covers, Direction, Index, Table, UniqueKey},
    errors::{CustomResult, MongoInterfaceError},
    executor::{epoch_text, mongo_error, now_micros},
    types::{ColumnName, TableName},
};

/// Collection that holds the record of prepare runs.
const MARKER: &str = "__mongo_interface";
/// MongoDB's error codes for an index that exists under the same name or keys with other options.
const INDEX_CONFLICTS: [i32; 2] = [85, 86];

/// What a prepare run did.
#[derive(Debug, Clone, PartialEq)]
pub struct Prepared {
    /// The MongoDB database.
    pub database: String,
    /// Unique indexes that now exist.
    pub unique_indexes: usize,
    /// Indexes that existed with other options and were built again, as `table.index`.
    pub replaced_indexes: Vec<String>,
    /// Indexes that are not unique and now exist.
    pub other_indexes: usize,
    /// PostgreSQL indexes that are not unique and were not built, as `table.index: reason`.
    pub skipped_indexes: Vec<String>,
    /// Tables in which rows were given a value for a column they lacked, with the row count.
    pub filled: Vec<(TableName, u64)>,
}

/// The unique index that stands in for one primary or unique key.
///
/// PostgreSQL lets any number of rows hold NULL in a unique column. NULL is stored as an absent
/// field, so the index covers only rows where the key's nullable fields exist. A column in which
/// the key treats NULL as a value is left out of that condition: MongoDB then indexes the absent
/// field as one value, and two such rows collide.
///
/// `only_where` limits the index to rows where a column has one value, for a PostgreSQL index such
/// as `UNIQUE (id) WHERE status = 'active'`.
fn index_for(table: &Table, key: &UniqueKey, only_where: Option<(&ColumnName, &str)>) -> (String, IndexModel) {
    let keys: Document = key.columns().iter().map(|column| (column.to_string(), Bson::Int32(1))).collect();
    let mut present: Document = key
        .columns()
        .iter()
        .filter(|column| table.column(column.as_str()).is_some_and(|found| found.is_nullable()))
        .filter(|column| !key.null_is_a_value(column))
        .map(|column| (column.to_string(), Bson::Document(doc! { "$exists": true })))
        .collect();
    let mut name = format!("unique_{}", key.columns().iter().map(ColumnName::as_str).collect::<Vec<_>>().join("_"));
    if let Some((column, value)) = only_where {
        // The explicit form of an equality: Amazon DocumentDB documents only this one.
        present.insert(column.as_str(), doc! { "$eq": value });
        name = format!("{name}_where_{column}");
    }
    let mut options = IndexOptions::default();
    options.unique = Some(true);
    options.name = Some(name.clone());
    if !present.is_empty() {
        options.partial_filter_expression = Some(present);
    }
    (name, IndexModel::builder().keys(keys).options(options).build())
}

/// Create every unique index of the catalog. Returns how many there are and which were replaced.
fn ensure_indexes(database: &Database, catalog: &Catalog) -> CustomResult<(usize, Vec<String>), MongoInterfaceError> {
    let mut total = 0_usize;
    let mut replaced = Vec::new();
    for table in catalog.tables() {
        let collection: Collection<Document> = database.collection(table.name().as_str());
        let every_key = table
            .unique_keys()
            .iter()
            .map(|key| (key, None))
            .chain(table.limited_unique_keys().iter().map(|limited| (limited.key(), Some(limited.only_where()))));
        for (key, only_where) in every_key {
            let (name, index) = index_for(table, key, only_where);
            let in_table = || format!("unique index `{name}` of `{}`", table.name());
            match collection.create_index(index.clone()).run() {
                Ok(_) => {}
                // The key's rule changed. While the index is being rebuilt the rule is not
                // enforced, so this belongs in a maintenance step, not in a running service.
                Err(error) if matches!(error.kind.as_ref(), ErrorKind::Command(command) if INDEX_CONFLICTS.contains(&command.code)) => {
                    collection.drop_index(name.as_str()).run().map_err(mongo_error).attach_printable_lazy(in_table)?;
                    collection.create_index(index).run().map_err(mongo_error).attach_printable_lazy(in_table)?;
                    replaced.push(format!("{}.{name}", table.name()));
                }
                // Rows that already break the rule surface here as a duplicate.
                Err(error) => return Err(mongo_error(error)).attach_printable_lazy(in_table),
            }
            total = total.saturating_add(1);
        }
    }
    Ok((total, replaced))
}

/// Create the indexes that are not unique. Returns how many exist and which were left out.
///
/// These never change an answer, so a failure to build one is reported and not fatal. An index
/// over exactly the columns of a unique key is left out: MongoDB keeps one index per column list,
/// and the unique one must stay.
fn ensure_other_indexes(database: &Database, catalog: &Catalog) -> CustomResult<(usize, Vec<String>), MongoInterfaceError> {
    let mut total = 0_usize;
    let mut skipped = Vec::new();
    for table in catalog.tables() {
        let collection: Collection<Document> = database.collection(table.name().as_str());
        for index in table.skipped_indexes() {
            skipped.push(format!("{}.{}: {}", table.name(), index.name, index.reason));
        }
        for index in table.indexes() {
            let same_as_unique_key = table.unique_keys().iter().any(|key| {
                key.columns().iter().count() == index.keys().iter().count()
                    && key.columns().iter().zip(index.keys().iter()).all(|(column, (own, direction))| column == own && *direction == Direction::Ascending)
            });
            if same_as_unique_key {
                skipped.push(format!("{}.{}: the unique index over the same columns serves it", table.name(), index.name()));
                continue;
            }
            match collection.create_index(index_model(index)).run() {
                Ok(_) => total = total.saturating_add(1),
                Err(error) => skipped.push(format!("{}.{}: {}", table.name(), index.name(), mongo_error(error).current_context())),
            }
        }
    }
    skipped.sort();
    Ok((total, skipped))
}

fn index_model(index: &Index) -> IndexModel {
    let keys: Document = index
        .keys()
        .iter()
        .map(|(column, direction)| (column.to_string(), Bson::Int32(if *direction == Direction::Descending { -1 } else { 1 })))
        .collect();
    let mut options = IndexOptions::default();
    options.name = Some(index.name().to_string());
    if let Covers::RowsWith(column) = index.covers() {
        options.partial_filter_expression = Some(doc! { column.as_str(): { "$exists": true } });
    }
    IndexModel::builder().keys(keys).options(options).build()
}

/// Give rows a value for the columns they lack. Returns the number of rows changed.
///
/// A NOT NULL column can only be absent in a row written before the column existed, so those are
/// always filled. A nullable column is absent both in such rows and in rows that hold NULL, and
/// the two cannot be told apart: it is filled only when named in `nullable`, which is right once,
/// when the column is added.
///
/// `now()` gives every row the time of this run, as PostgreSQL gives every row the time of the
/// `ALTER TABLE`.
fn fill_absent(database: &Database, table: &Table, nullable: &[&ColumnName], now: i64) -> CustomResult<u64, MongoInterfaceError> {
    let collection: Collection<Document> = database.collection(table.name().as_str());
    let mut fills = Vec::new();
    for column in table.columns().filter(|column| !column.is_nullable() || nullable.contains(&column.name())) {
        let value = match column.default() {
            ColumnDefault::None => continue,
            ColumnDefault::Constant(value) => value.clone(),
            ColumnDefault::Now => Bson::Int64(now),
            ColumnDefault::EpochText => Bson::String(epoch_text(now)),
            ColumnDefault::Sequence => {
                let lacking = collection
                    .find_one(doc! { column.name().as_str(): { "$exists": false } })
                    .run()
                    .map_err(mongo_error)?;
                if lacking.is_some() {
                    return Err(report!(MongoInterfaceError::unsupported(format!(
                        "numbering existing rows of `{}` for the new auto-increment column `{}`",
                        table.name(),
                        column.name()
                    ))));
                }
                continue;
            }
        };
        fills.push((column.name().as_str(), value));
    }
    if fills.is_empty() {
        return Ok(0);
    }
    // A stored null is a value (JSON null), so only a field that is truly missing is filled:
    // `$exists: false` matches a missing field and not a null one.
    let lacks = |field: &str| doc! { field: { "$exists": false } };
    let describe = || format!("filling absent columns of `{}`", table.name());
    // Most tables lack nothing, so one count settles them without a write per column.
    let any_lacking = doc! { "$or": fills.iter().map(|(field, _)| lacks(field)).collect::<Vec<_>>() };
    let rows = collection
        .count_documents(any_lacking)
        .run()
        .map_err(mongo_error)
        .attach_printable_lazy(describe)?;
    if rows == 0 {
        return Ok(0);
    }
    // One plain update per column. A single update that computes every column from the row
    // would need the pipeline form, which Amazon DocumentDB 5.0 rejects.
    for (field, value) in fills {
        collection
            .update_many(lacks(field), doc! { "$set": { field: value } })
            .run()
            .map_err(mongo_error)
            .attach_printable_lazy(describe)?;
    }
    Ok(rows)
}

/// Create the catalog's unique indexes in a database, fill the columns its rows lack, and record
/// that the database is ready for this catalog.
///
/// `nullable` names nullable columns, as (table, column), to fill with their default as well. See
/// [`fill_absent`] for why that is not automatic.
pub fn prepare(
    database: &Database,
    catalog: &Catalog,
    nullable: &[(TableName, ColumnName)],
) -> CustomResult<Prepared, MongoInterfaceError> {
    for (table, column) in nullable {
        catalog.table(table.as_str())?.column(column.as_str()).ok_or_else(|| {
            report!(MongoInterfaceError::UnknownColumn {
                table: table.to_string(),
                column: column.to_string(),
            })
        })?;
    }
    let (unique_indexes, replaced_indexes) = ensure_indexes(database, catalog)?;
    let (other_indexes, skipped_indexes) = ensure_other_indexes(database, catalog)?;
    let now = now_micros();
    let mut filled = Vec::new();
    for table in catalog.tables() {
        let named = nullable
            .iter()
            .filter(|(of, _)| of == table.name())
            .map(|(_, column)| column)
            .collect::<Vec<_>>();
        let rows = fill_absent(database, table, &named, now)?;
        if rows > 0 {
            filled.push((table.name().clone(), rows));
        }
    }
    filled.sort();
    database
        .collection::<Document>(MARKER)
        .update_one(
            doc! { "_id": "prepared" },
            doc! { "$addToSet": { "catalogs": catalog.fingerprint() }, "$set": { "prepared_at": now } },
        )
        .upsert(true)
        .run()
        .map_err(mongo_error)?;
    Ok(Prepared {
        database: database.name().to_string(),
        unique_indexes,
        replaced_indexes,
        other_indexes,
        skipped_indexes,
        filled,
    })
}

/// Whether [`prepare`] has run on this database for this catalog.
///
/// Earlier catalogs stay on record, so servers still running the previous release keep
/// connecting while a new one rolls out.
pub(crate) fn is_prepared(database: &Database, catalog: &Catalog) -> CustomResult<bool, MongoInterfaceError> {
    database
        .collection::<Document>(MARKER)
        .find_one(doc! { "_id": "prepared", "catalogs": catalog.fingerprint() })
        .run()
        .map(|record| record.is_some())
        .map_err(mongo_error)
}

/// Stores a row in `configs` unless one with this key is already there. Returns whether it wrote.
///
/// The application expects some configuration rows before it first starts. A PostgreSQL
/// deployment has them already; a new MongoDB database is empty, so they are put in here, once.
/// A row that exists is left alone, whatever its value, so a later change through the
/// application is never undone.
pub fn seed_config(database: &Database, key: &str, value: &str) -> CustomResult<bool, MongoInterfaceError> {
    let configs = database.collection::<Document>("configs");
    if configs.find_one(doc! { "key": key }).run().map_err(mongo_error)?.is_some() {
        return Ok(false);
    }
    // The same counter the connection draws `configs.id` from, so later rows do not repeat it.
    let id = database
        .collection::<Document>(crate::executor::SEQUENCES)
        .find_one_and_update(doc! { "_id": "configs.id" }, doc! { "$inc": { "value": 1_i64 } })
        .upsert(true)
        .return_document(mongodb::options::ReturnDocument::After)
        .run()
        .map_err(mongo_error)?
        .and_then(|counter| counter.get("value").cloned())
        .ok_or_else(|| report!(MongoInterfaceError::CommandFailed).attach_printable("sequence returned no value"))?;
    // Another process may be seeding the same row; whichever is first wins and both succeed.
    let written = configs
        .update_one(doc! { "key": key }, doc! { "$setOnInsert": { "id": id, "config": value } })
        .upsert(true)
        .run()
        .map_err(mongo_error)?;
    Ok(written.upserted_id.is_some())
}
