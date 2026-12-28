//! The generic query helpers on MongoDB. Each function returns what its diesel counterpart in
//! `query::generics` returns for the same input, errors included, and is tracked by the same
//! metrics and events.

use bson::{doc, Bson, Document, RawDocumentBuf};
use common_utils::date_time;
use error_stack::{report, Report, ResultExt};
use futures::TryStreamExt;
use mongodb::{
    error::{
        ErrorKind, InsertManyError, WriteFailure, TRANSIENT_TRANSACTION_ERROR,
        UNKNOWN_TRANSACTION_COMMIT_RESULT,
    },
    options::ReturnDocument,
    ClientSession, Collection,
};

use super::{
    filter::{Filter, MongoValue, Ser, SortKey},
    schema::{self, ColumnDefault, TableSchema},
    MongoConnection, MongoDocument, MongoExact,
};
use crate::{
    errors::DatabaseError, query::generics::db_metrics::DatabaseOperation,
    DatabaseConnectionWithContext, StorageResult,
};

/// Tables whose `updated_at` a Postgres trigger (`diesel_manage_updated_at`) sets on update.
const UPDATED_AT_TRIGGER_TABLES: &[&str] = &["users"];

/// The collection holding the next value of each Postgres sequence.
pub const SEQUENCES: &str = "_hs_sequences";

/// How often a multi-document write is retried after a transient transaction error, which is
/// what MongoDB reports where Postgres would have waited for a row lock.
const TRANSACTION_ATTEMPTS: usize = 5;

/// Runs `$action`, in the connection's transaction when one is open.
macro_rules! in_session {
    ($mongo:expr, $action:expr) => {{
        let mut session = $mongo.session.lock().await;
        match session.as_mut() {
            Some(session) => $action.session(&mut *session).await,
            None => $action.await,
        }
    }};
}

fn map_error(error: mongodb::error::Error) -> Report<DatabaseError> {
    let duplicate = match error.kind.as_ref() {
        ErrorKind::Write(WriteFailure::WriteError(write_error)) => write_error.code == 11000,
        ErrorKind::Command(command_error) => command_error.code == 11000,
        _ => false,
    };
    let context = if duplicate {
        DatabaseError::UniqueViolation
    } else {
        DatabaseError::Others
    };
    report!(error).change_context(context)
}

fn others(message: impl std::fmt::Display) -> Report<DatabaseError> {
    report!(DatabaseError::Others).attach_printable(message.to_string())
}

fn table_schema(table: &str) -> StorageResult<&'static TableSchema> {
    schema::runtime_schema()
        .and_then(|schema| schema.table(table))
        .map_err(others)
}

/// Rows are read as raw BSON: the driver's `Document` deserializer would read a stored object
/// such as `{"$date": "…"}` in merchant metadata as extended JSON and change it.
fn collection(mongo: &MongoConnection, table: &str) -> Collection<RawDocumentBuf> {
    mongo.database.collection(table)
}

fn decode<R: MongoDocument>(raw: RawDocumentBuf) -> StorageResult<R> {
    decode_document(raw.to_document().map_err(others)?)
}

pub(crate) fn decode_document<R: MongoDocument>(mut document: Document) -> StorageResult<R> {
    schema::from_stored(&mut document);
    R::from_document(document).map_err(others)
}

fn raw(document: &Document) -> StorageResult<RawDocumentBuf> {
    RawDocumentBuf::from_document(document).map_err(others)
}

/// The `_id` of a row read as raw BSON.
fn id_of(document: &RawDocumentBuf) -> Option<Bson> {
    document
        .get("_id")
        .ok()
        .flatten()
        .and_then(|value| Bson::try_from(value.to_raw_bson()).ok())
}

fn statement(table: &str, operation: &str, filter: &Document) -> String {
    format!("{table}.{operation}({filter})")
}

/// The `$set` of an update: the changeset in stored form, plus `updated_at` where Postgres sets
/// it by trigger. `None` when there is nothing to set.
fn update_document(
    table: &'static str,
    changeset: Result<Document, String>,
) -> StorageResult<Option<Document>> {
    let schema = table_schema(table)?;
    let mut changeset = changeset.map_err(others)?;
    if changeset.is_empty() {
        return Ok(None);
    }
    schema::to_stored(schema, &mut changeset).map_err(others)?;
    if UPDATED_AT_TRIGGER_TABLES.contains(&table) && !changeset.contains_key("updated_at") {
        changeset.insert("updated_at", now()?);
    }
    Ok(Some(doc! { "$set": changeset }))
}

fn now() -> StorageResult<Bson> {
    MongoExact::to_bson(&date_time::now()).map_err(others)
}

/// The filter matching the row whose primary key is `id`, a value or a tuple of values.
fn primary_key_filter<Pk: MongoValue<Ser>>(table: &str, id: &Pk) -> StorageResult<Document> {
    let key = &table_schema(table)?.primary_key;
    let value = id.to_mongo().map_err(others)?;
    let values = match (key.len(), value) {
        (0, _) => return Err(others(format!("table `{table}` has no primary key"))),
        (1, value) => vec![value],
        (_, Bson::Array(values)) if values.len() == key.len() => values,
        (_, value) => {
            return Err(others(format!(
                "primary key of `{table}` has {} columns, got {value}",
                key.len()
            )))
        }
    };
    Ok(key
        .iter()
        .zip(values)
        .map(|(column, value)| (column.clone(), value))
        .collect())
}

/// Fills what Postgres fills on `INSERT`: diesel sends `DEFAULT` for a `None` field, and every
/// column the struct leaves out takes its default too.
async fn apply_defaults(
    mongo: &MongoConnection,
    schema: &TableSchema,
    document: &mut Document,
) -> StorageResult<()> {
    for column in &schema.columns {
        if !matches!(document.get(&column.name), None | Some(Bson::Null)) {
            continue;
        }
        let value = match &column.default {
            None => Bson::Null,
            Some(ColumnDefault::Now) => now()?,
            Some(ColumnDefault::EpochSecondsText) => {
                let now = date_time::now().assume_utc();
                Bson::String(format!("{}.{:06}", now.unix_timestamp(), now.microsecond()))
            }
            Some(ColumnDefault::Sequence { name }) => next_sequence(mongo, name).await?,
            Some(ColumnDefault::Literal { value }) => match &column.enum_type {
                Some(enum_type) => match value {
                    serde_json::Value::String(label) => {
                        Bson::String(super::labels::stored_label(enum_type, label).map_err(others)?)
                    }
                    other => return Err(others(format!("enum default {other} is not text"))),
                },
                None => schema::literal_default(column, value).map_err(others)?,
            },
        };
        document.insert(column.name.clone(), value);
    }
    Ok(())
}

/// `nextval`: sequences are not rolled back, so this runs outside any transaction, as in Postgres.
async fn next_sequence(mongo: &MongoConnection, name: &str) -> StorageResult<Bson> {
    let next = mongo
        .database
        .collection::<Document>(SEQUENCES)
        .find_one_and_update(doc! { "_id": name }, doc! { "$inc": { "value": 1_i64 } })
        .upsert(true)
        .return_document(ReturnDocument::After)
        .await
        .map_err(map_error)?
        .ok_or_else(|| others(format!("sequence `{name}` returned nothing")))?;
    next.get("value")
        .cloned()
        .ok_or_else(|| others(format!("sequence `{name}` has no value")))
}

/// `INSERT … RETURNING *`, of one row or a batch, returning the first row as diesel's
/// `get_result` does. A batch is inserted atomically, as one statement is in Postgres.
pub(crate) async fn insert<R: MongoDocument>(
    conn: &DatabaseConnectionWithContext<'_>,
    mongo: &MongoConnection,
    table: &'static str,
    documents: Result<Vec<Document>, String>,
) -> StorageResult<R> {
    let schema = table_schema(table)?;
    let mut documents = documents.map_err(others)?;
    for document in &mut documents {
        schema::to_stored(schema, document).map_err(others)?;
        apply_defaults(mongo, schema, document).await?;
    }
    let first = documents
        .first()
        .cloned()
        .ok_or_else(|| others("nothing to insert"))?;
    let statement = statement(table, "insert", &first);
    let documents = documents
        .iter()
        .map(raw)
        .collect::<StorageResult<Vec<_>>>()?;
    conn.track_database_call_on(table, DatabaseOperation::Insert, &statement, async {
        if let [document] = documents.as_slice() {
            return in_session!(mongo, collection(mongo, table).insert_one(document))
                .map(drop)
                .map_err(map_error);
        }
        let collection = collection(mongo, table);
        atomically(mongo, |session| {
            let collection = collection.clone();
            let documents = documents.clone();
            Box::pin(async move {
                collection
                    .insert_many(documents)
                    .session(session)
                    .await
                    .map(drop)
            })
        })
        .await
    })
    .await
    .attach_printable_lazy(|| format!("Error while inserting into {table}"))?;
    decode_document(first)
}

/// `ping`, a round trip to the server that reads no collection.
pub(crate) async fn ping(
    conn: &DatabaseConnectionWithContext<'_>,
    mongo: &MongoConnection,
) -> StorageResult<()> {
    conn.track_database_call_on("_ping", DatabaseOperation::FindOne, "ping", async {
        mongo
            .database
            .run_command(doc! { "ping": 1 })
            .await
            .map(drop)
            .map_err(map_error)
    })
    .await
}

/// `INSERT … ON CONFLICT DO NOTHING` of a batch: rows a unique index refuses are skipped, and the
/// result is how many rows went in.
// shortcut: not atomic and outside any open transaction, because MongoDB aborts a transaction on
// a duplicate key; another error can leave part of the batch inserted where Postgres inserts
// none. Rerunning is safe, as duplicates are skipped. Upgrade if a caller needs it atomic.
pub(crate) async fn insert_ignoring_duplicates(
    conn: &DatabaseConnectionWithContext<'_>,
    mongo: &MongoConnection,
    table: &'static str,
    documents: Result<Vec<Document>, String>,
) -> StorageResult<usize> {
    let schema = table_schema(table)?;
    let mut documents = documents.map_err(others)?;
    for document in &mut documents {
        schema::to_stored(schema, document).map_err(others)?;
        apply_defaults(mongo, schema, document).await?;
    }
    let Some(first) = documents.first() else {
        return Ok(0);
    };
    let statement = statement(table, "insert", first);
    let total = documents.len();
    let documents = documents
        .iter()
        .map(raw)
        .collect::<StorageResult<Vec<_>>>()?;
    conn.track_database_call_on(table, DatabaseOperation::Insert, &statement, async {
        match collection(mongo, table)
            .insert_many(documents)
            .ordered(false)
            .await
        {
            Ok(result) => Ok(result.inserted_ids.len()),
            Err(error) => match error.kind.as_ref() {
                ErrorKind::InsertMany(InsertManyError {
                    write_errors: Some(write_errors),
                    write_concern_error: None,
                    ..
                }) if write_errors.iter().all(|error| error.code == 11000) => {
                    Ok(total - write_errors.len())
                }
                _ => Err(map_error(error)),
            },
        }
    })
    .await
    .attach_printable_lazy(|| format!("Error while inserting into {table}"))
}

pub(crate) async fn find_one<R: MongoDocument>(
    conn: &DatabaseConnectionWithContext<'_>,
    mongo: &MongoConnection,
    table: &'static str,
    filter: Filter,
) -> StorageResult<R> {
    let filter = filter.map_err(others)?;
    let statement = statement(table, "find_one", &filter);
    let found = conn
        .track_database_call_on(table, DatabaseOperation::FindOne, &statement, async {
            in_session!(mongo, collection(mongo, table).find_one(filter.clone()))
                .map_err(map_error)?
                .ok_or_else(|| report!(DatabaseError::NotFound))
        })
        .await
        .attach_printable("Error finding record by predicate")?;
    decode(found)
}

pub(crate) async fn find_by_id<Pk: MongoValue<Ser>, R: MongoDocument>(
    conn: &DatabaseConnectionWithContext<'_>,
    mongo: &MongoConnection,
    table: &'static str,
    id: &Pk,
) -> StorageResult<R> {
    let filter = primary_key_filter(table, id)?;
    find_one(conn, mongo, table, Ok(filter))
        .await
        .attach_printable("Error finding record by primary key")
}

/// Reads every document of a cursor, in the connection's transaction when one is open.
async fn find_all(
    mongo: &MongoConnection,
    table: &str,
    filter: Document,
    sort: Option<Document>,
    skip: Option<u64>,
    limit: Option<i64>,
    projection: Document,
) -> Result<Vec<RawDocumentBuf>, mongodb::error::Error> {
    let mut options = mongodb::options::FindOptions::default();
    options.projection = Some(projection);
    options.sort = sort;
    options.skip = skip;
    options.limit = limit;
    let collection = collection(mongo, table);
    let find = || {
        collection
            .find(filter.clone())
            .with_options(options.clone())
    };
    let mut session = mongo.session.lock().await;
    match session.as_mut() {
        Some(session) => {
            let mut cursor = find().session(&mut *session).await?;
            cursor.stream(session).try_collect().await
        }
        None => find().await?.try_collect().await,
    }
}

/// Runs an aggregation, in the connection's transaction when one is open.
async fn aggregate(
    mongo: &MongoConnection,
    table: &str,
    pipeline: Vec<Document>,
) -> Result<Vec<RawDocumentBuf>, mongodb::error::Error> {
    let mut session = mongo.session.lock().await;
    match session.as_mut() {
        Some(session) => {
            let mut cursor = collection(mongo, table)
                .aggregate(pipeline)
                .with_type::<RawDocumentBuf>()
                .session(&mut *session)
                .await?;
            cursor.stream(session).try_collect().await
        }
        None => {
            collection(mongo, table)
                .aggregate(pipeline)
                .with_type::<RawDocumentBuf>()
                .await?
                .try_collect()
                .await
        }
    }
}

const NULL_RANK: &str = "__hs_null_rank";

pub(crate) async fn filter<R: MongoDocument>(
    conn: &DatabaseConnectionWithContext<'_>,
    mongo: &MongoConnection,
    table: &'static str,
    filter: Filter,
    limit: Option<i64>,
    offset: Option<i64>,
    order: Option<Result<Vec<SortKey>, String>>,
) -> StorageResult<Vec<R>> {
    let filter = filter.map_err(others)?;
    let order = order.transpose().map_err(others)?.unwrap_or_default();
    let skip = offset
        .map(u64::try_from)
        .transpose()
        .map_err(|_| others("OFFSET must not be negative"))?;
    if limit.is_some_and(|limit| limit < 0) {
        return Err(others("LIMIT must not be negative"));
    }
    // LIMIT 0 returns no rows; MongoDB reads 0 as no limit.
    if limit == Some(0) {
        return Ok(Vec::new());
    }
    let statement = statement(table, "find", &filter);
    let documents = conn
        .track_database_call_on(table, DatabaseOperation::Filter, &statement, async {
            if order.iter().any(|key| key.nullable) {
                aggregate(
                    mongo,
                    table,
                    sorted_pipeline(filter.clone(), &order, skip, limit, R::projection()),
                )
                .await
            } else {
                let sort = (!order.is_empty()).then(|| {
                    order
                        .iter()
                        .map(|key| (key.column.to_owned(), Bson::Int32(direction(key))))
                        .collect::<Document>()
                });
                find_all(
                    mongo,
                    table,
                    filter.clone(),
                    sort,
                    skip,
                    limit,
                    R::projection(),
                )
                .await
            }
            .map_err(map_error)
        })
        .await
        .attach_printable("Error filtering records by predicate")?;
    documents.into_iter().map(decode).collect()
}

fn direction(key: &SortKey) -> i32 {
    if key.descending {
        -1
    } else {
        1
    }
}

/// Sorts NULLs where Postgres does: last ascending, first descending.
fn sorted_pipeline(
    filter: Document,
    order: &[SortKey],
    skip: Option<u64>,
    limit: Option<i64>,
    projection: Document,
) -> Vec<Document> {
    let mut pipeline = vec![doc! { "$match": filter }];
    pipeline.extend(sort_stages(order));
    if let Some(skip) = skip {
        pipeline.push(doc! { "$skip": i64::try_from(skip).unwrap_or(i64::MAX) });
    }
    if let Some(limit) = limit {
        pipeline.push(doc! { "$limit": limit });
    }
    // An inclusion projection also leaves out the rank fields added by `sort_stages`.
    pipeline.push(doc! { "$project": projection });
    pipeline
}

/// `INNER JOIN from ON from.foreign = local`, keeping the joined rows that match `filter`, each
/// joined row under `as`. An equality `$lookup` then a `$match`, because Amazon DocumentDB before
/// 8.0.2 runs no correlated `$lookup` pipeline.
pub(crate) fn inner_join(
    from: &str,
    local: &str,
    foreign: &str,
    as_field: &str,
    filter: Document,
) -> Vec<Document> {
    let mut stages = vec![
        doc! { "$lookup": { "from": from, "localField": local, "foreignField": foreign, "as": as_field } },
        doc! { "$unwind": format!("${as_field}") },
    ];
    if !filter.is_empty() {
        stages.push(doc! { "$match": on_joined(as_field, filter) });
    }
    stages
}

/// `filter`, written for a table's documents, applied to the document under `field`: each column
/// name `col` becomes `field.col`, and each `$col` in an `$expr` becomes `$field.col`.
fn on_joined(field: &str, filter: Document) -> Document {
    filter
        .into_iter()
        .map(|(key, value)| {
            if key == "$expr" {
                (key, expr_on_joined(field, value))
            } else if key.starts_with('$') {
                (key, filters_on_joined(field, value))
            } else {
                (format!("{field}.{key}"), value)
            }
        })
        .collect()
}

/// The operands of `$and`, `$or` and `$nor`.
fn filters_on_joined(field: &str, value: Bson) -> Bson {
    match value {
        Bson::Array(filters) => Bson::Array(
            filters
                .into_iter()
                .map(|filter| match filter {
                    Bson::Document(filter) => Bson::Document(on_joined(field, filter)),
                    other => other,
                })
                .collect(),
        ),
        Bson::Document(filter) => Bson::Document(on_joined(field, filter)),
        other => other,
    }
}

fn expr_on_joined(field: &str, value: Bson) -> Bson {
    match value {
        Bson::String(path) if path.starts_with('$') && !path.starts_with("$$") => {
            Bson::String(format!("${field}.{}", &path[1..]))
        }
        Bson::Array(values) => Bson::Array(
            values
                .into_iter()
                .map(|value| expr_on_joined(field, value))
                .collect(),
        ),
        Bson::Document(document) => Bson::Document(
            document
                .into_iter()
                .map(|(key, value)| (key, expr_on_joined(field, value)))
                .collect(),
        ),
        other => other,
    }
}

/// Pipeline stages that order documents as Postgres does `ORDER BY order`, NULLs last ascending
/// and first descending. They add `__hs_null_rank*` fields; a later exclusion `$project` drops
/// them.
pub(crate) fn sort_stages(order: &[SortKey]) -> Vec<Document> {
    let mut ranks = Document::new();
    let mut sort = Document::new();
    for (index, key) in order.iter().enumerate() {
        if key.nullable {
            let rank = format!("{NULL_RANK}{index}");
            ranks.insert(
                rank.clone(),
                doc! { "$cond": [{ "$eq": [{ "$ifNull": [format!("${}", key.column), Bson::Null] }, Bson::Null] }, 1, 0] },
            );
            sort.insert(rank, direction(key));
        }
        sort.insert(key.column, direction(key));
    }
    let mut stages = Vec::new();
    if !ranks.is_empty() {
        stages.push(doc! { "$addFields": ranks });
    }
    if !sort.is_empty() {
        stages.push(doc! { "$sort": sort });
    }
    stages
}

/// The fields `sort_stages` adds, to `$unset` once sorted.
pub(crate) fn sort_rank_fields(order: &[SortKey]) -> Vec<String> {
    order
        .iter()
        .enumerate()
        .filter(|(_, key)| key.nullable)
        .map(|(index, _)| format!("{NULL_RANK}{index}"))
        .collect()
}

/// An aggregation pipeline on `table`, for the joins a table filter cannot express. The
/// documents come back as stored.
pub(crate) async fn pipeline(
    conn: &DatabaseConnectionWithContext<'_>,
    mongo: &MongoConnection,
    table: &'static str,
    stages: Vec<Document>,
) -> StorageResult<Vec<Document>> {
    let statement = format!("{table}.aggregate({stages:?})");
    let documents = conn
        .track_database_call_on(table, DatabaseOperation::Filter, &statement, async {
            aggregate(mongo, table, stages).await.map_err(map_error)
        })
        .await
        .attach_printable("Error running aggregation pipeline")?;
    documents
        .into_iter()
        .map(|raw| raw.to_document().map_err(others))
        .collect()
}

/// `SELECT DISTINCT column … ORDER BY column` of the rows matching `filter`, each value decoded
/// as the one field of `R`, which is named after the column. NULL is one value, as in Postgres.
pub(crate) async fn distinct<R: MongoDocument>(
    conn: &DatabaseConnectionWithContext<'_>,
    mongo: &MongoConnection,
    table: &'static str,
    filter: Filter,
    column: &str,
) -> StorageResult<Vec<R>> {
    let mut stages = vec![
        doc! { "$match": filter.map_err(others)? },
        doc! { "$group": { "_id": format!("${column}") } },
    ];
    // Postgres orders an enum by the order of its labels, not by their text.
    let schema = schema::runtime_schema().map_err(others)?;
    let labels = schema
        .table(table)
        .map_err(others)?
        .column(column)
        .and_then(|column| column.enum_type.as_ref())
        .and_then(|enum_type| schema.enums.get(enum_type));
    match labels {
        Some(labels) => stages.extend([
            doc! { "$addFields": { "_rank": { "$indexOfArray": [labels, "$_id"] } } },
            doc! { "$sort": { "_rank": 1 } },
        ]),
        None => stages.push(doc! { "$sort": { "_id": 1 } }),
    }
    stages.push(doc! { "$project": { "_id": 0, column: "$_id" } });
    pipeline(conn, mongo, table, stages)
        .await?
        .into_iter()
        .map(decode_document)
        .collect()
}

pub(crate) async fn count(
    conn: &DatabaseConnectionWithContext<'_>,
    mongo: &MongoConnection,
    table: &'static str,
    filter: Filter,
) -> StorageResult<usize> {
    let filter = filter.map_err(others)?;
    let statement = statement(table, "count", &filter);
    let count = conn
        .track_database_call_on(table, DatabaseOperation::Count, &statement, async {
            in_session!(
                mongo,
                collection(mongo, table).count_documents(filter.clone())
            )
            .map_err(map_error)
        })
        .await
        .attach_printable("Error counting records by predicate")?;
    usize::try_from(count).map_err(|_| others("Count value does not fit in usize"))
}

pub(crate) async fn update(
    conn: &DatabaseConnectionWithContext<'_>,
    mongo: &MongoConnection,
    table: &'static str,
    filter: Filter,
    changeset: Result<Document, String>,
) -> StorageResult<usize> {
    let filter = filter.map_err(others)?;
    // diesel fails to build an UPDATE without columns, which this helper reports as `Others`.
    let update =
        update_document(table, changeset)?.ok_or_else(|| others("There are no changes to save"))?;
    let statement = statement(table, "update_many", &filter);
    let result = conn
        .track_database_call_on(table, DatabaseOperation::Update, &statement, async {
            in_session!(
                mongo,
                collection(mongo, table).update_many(filter.clone(), update.clone())
            )
            .map_err(map_error)
        })
        .await
        .attach_printable_lazy(|| format!("Error while updating {table}"))?;
    usize::try_from(result.matched_count).map_err(others)
}

pub(crate) async fn update_by_id<Pk: MongoValue<Ser>, R: MongoDocument>(
    conn: &DatabaseConnectionWithContext<'_>,
    mongo: &MongoConnection,
    table: &'static str,
    id: &Pk,
    changeset: Result<Document, String>,
) -> StorageResult<R> {
    let filter = primary_key_filter(table, id)?;
    let update = update_document(table, changeset)?
        .ok_or_else(|| report!(DatabaseError::NoFieldsToUpdate))?;
    let statement = statement(table, "find_one_and_update", &filter);
    let updated = conn
        .track_database_call_on(table, DatabaseOperation::UpdateOne, &statement, async {
            in_session!(
                mongo,
                collection(mongo, table)
                    .find_one_and_update(filter.clone(), update.clone())
                    .return_document(ReturnDocument::After)
            )
            .map_err(map_error)?
            .ok_or_else(|| report!(DatabaseError::NotFound))
        })
        .await
        .attach_printable("Error while updating by ID")?;
    decode(updated)
}

/// `UPDATE … RETURNING *` for a filter the caller declares unique: one findAndModify, no count
/// and no transaction. Should the filter match several documents anyway, only one is updated,
/// where Postgres updates them all and then reports the duplicate.
pub(crate) async fn update_unique<R: MongoDocument>(
    conn: &DatabaseConnectionWithContext<'_>,
    mongo: &MongoConnection,
    table: &'static str,
    filter: Filter,
    changeset: Result<Document, String>,
) -> StorageResult<R> {
    let filter = filter.map_err(others)?;
    let update = update_document(table, changeset)?
        .ok_or_else(|| report!(DatabaseError::NoFieldsToUpdate))?;
    let statement = statement(table, "find_one_and_update", &filter);
    let updated = conn
        .track_database_call_on(table, DatabaseOperation::UpdateOne, &statement, async {
            in_session!(
                mongo,
                collection(mongo, table)
                    .find_one_and_update(filter.clone(), update.clone())
                    .return_document(ReturnDocument::After)
            )
            .map_err(map_error)?
            .ok_or_else(|| report!(DatabaseError::NotFound))
        })
        .await
        .attach_printable_lazy(|| format!("Error while updating {table}"))?;
    decode(updated)
}

/// `UPDATE … RETURNING *`: every matching row is updated and returned, atomically.
pub(crate) async fn update_with_results<R: MongoDocument>(
    conn: &DatabaseConnectionWithContext<'_>,
    mongo: &MongoConnection,
    table: &'static str,
    filter: Filter,
    changeset: Result<Document, String>,
) -> StorageResult<Vec<R>> {
    let filter = filter.map_err(others)?;
    let update = update_document(table, changeset)?
        .ok_or_else(|| report!(DatabaseError::NoFieldsToUpdate))?;
    let statement = statement(table, "update_many_returning", &filter);
    let documents = conn
        .track_database_call_on(
            table,
            DatabaseOperation::UpdateWithResults,
            &statement,
            async {
                // Most updates match one row, by a unique key: one findAndModify updates and returns
                // it atomically, as `UPDATE … RETURNING` does, with no transaction and no re-read.
                // Several matching rows take the transaction below, so they change together.
                let matching = in_session!(
                    mongo,
                    collection(mongo, table)
                        .count_documents(filter.clone())
                        .limit(2)
                )
                .map_err(map_error)?;
                if matching == 0 {
                    return Ok(Vec::new());
                }
                if matching == 1 {
                    let updated = in_session!(
                        mongo,
                        collection(mongo, table)
                            .find_one_and_update(filter.clone(), update.clone())
                            .return_document(ReturnDocument::After)
                    )
                    .map_err(map_error)?;
                    // None: the row stopped matching meanwhile, so the transaction decides.
                    if let Some(document) = updated {
                        return Ok(vec![document]);
                    }
                }
                let collection = collection(mongo, table);
                atomically(mongo, |session| {
                    let collection = collection.clone();
                    let filter = filter.clone();
                    let update = update.clone();
                    Box::pin(async move {
                        let ids = matching_ids(&collection, filter, session).await?;
                        if ids.is_empty() {
                            return Ok(Vec::new());
                        }
                        let by_id = doc! { "_id": { "$in": ids } };
                        collection
                            .update_many(by_id.clone(), update)
                            .session(&mut *session)
                            .await?;
                        let mut cursor = collection.find(by_id).session(&mut *session).await?;
                        cursor.stream(session).try_collect().await
                    })
                })
                .await
            },
        )
        .await
        .attach_printable_lazy(|| format!("Error while updating {table}"))?;
    documents.into_iter().map(decode).collect()
}

pub(crate) async fn delete(
    conn: &DatabaseConnectionWithContext<'_>,
    mongo: &MongoConnection,
    table: &'static str,
    filter: Filter,
) -> StorageResult<bool> {
    let filter = filter.map_err(others)?;
    let statement = statement(table, "delete_many", &filter);
    let result = conn
        .track_database_call_on(table, DatabaseOperation::Delete, &statement, async {
            in_session!(mongo, collection(mongo, table).delete_many(filter.clone()))
                .map_err(map_error)
        })
        .await
        .attach_printable("Error while deleting")?;
    if result.deleted_count == 0 {
        return Err(report!(DatabaseError::NotFound).attach_printable("No records deleted"));
    }
    Ok(true)
}

/// `DELETE … RETURNING *`: every matching row is deleted and the first is returned.
pub(crate) async fn delete_one_with_result<R: MongoDocument>(
    conn: &DatabaseConnectionWithContext<'_>,
    mongo: &MongoConnection,
    table: &'static str,
    filter: Filter,
) -> StorageResult<R> {
    let filter = filter.map_err(others)?;
    let statement = statement(table, "delete_many_returning", &filter);
    let mut documents = conn
        .track_database_call_on(
            table,
            DatabaseOperation::DeleteWithResult,
            &statement,
            async {
                let collection = collection(mongo, table);
                atomically(mongo, |session| {
                    let collection = collection.clone();
                    let filter = filter.clone();
                    Box::pin(async move {
                        let mut cursor = collection.find(filter).session(&mut *session).await?;
                        let documents: Vec<RawDocumentBuf> =
                            cursor.stream(&mut *session).try_collect().await?;
                        let ids: Vec<Bson> = documents.iter().filter_map(id_of).collect();
                        if !ids.is_empty() {
                            collection
                                .delete_many(doc! { "_id": { "$in": ids } })
                                .session(&mut *session)
                                .await?;
                        }
                        Ok(documents)
                    })
                })
                .await
            },
        )
        .await
        .attach_printable("Error while deleting")?;
    if documents.is_empty() {
        return Err(report!(DatabaseError::NotFound)
            .attach_printable("Object to be deleted does not exist"));
    }
    decode(documents.swap_remove(0))
}

async fn matching_ids(
    collection: &Collection<RawDocumentBuf>,
    filter: Document,
    session: &mut ClientSession,
) -> Result<Vec<Bson>, mongodb::error::Error> {
    let mut cursor = collection
        .find(filter)
        .projection(doc! { "_id": 1 })
        .session(&mut *session)
        .await?;
    let documents: Vec<RawDocumentBuf> = cursor.stream(session).try_collect().await?;
    Ok(documents.iter().filter_map(id_of).collect())
}

type Step<'s, T> = std::pin::Pin<
    Box<dyn std::future::Future<Output = Result<T, mongodb::error::Error>> + Send + 's>,
>;

/// Runs `step` as one statement would run in Postgres: inside the connection's open transaction,
/// or else in a transaction of its own, retried on transient errors.
async fn atomically<T, F>(mongo: &MongoConnection, mut step: F) -> StorageResult<T>
where
    F: for<'s> FnMut(&'s mut ClientSession) -> Step<'s, T>,
{
    let mut open = mongo.session.lock().await;
    if let Some(session) = open.as_mut() {
        return step(session).await.map_err(map_error);
    }
    drop(open);

    let mut session = mongo
        .database
        .client()
        .start_session()
        .await
        .map_err(map_error)?;
    let mut attempt = 0;
    loop {
        attempt += 1;
        session.start_transaction().await.map_err(map_error)?;
        let result = match step(&mut session).await {
            Ok(value) => commit(&mut session).await.map(|()| value),
            Err(error) => {
                let _ = session.abort_transaction().await;
                Err(error)
            }
        };
        match result {
            Err(error)
                if attempt < TRANSACTION_ATTEMPTS
                    && error.contains_label(TRANSIENT_TRANSACTION_ERROR) =>
            {
                continue
            }
            result => return result.map_err(map_error),
        }
    }
}

async fn commit(session: &mut ClientSession) -> Result<(), mongodb::error::Error> {
    loop {
        match session.commit_transaction().await {
            Err(error) if error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT) => continue,
            result => return result,
        }
    }
}

/// `transaction_async` on MongoDB: queries `future` runs on this connection join one
/// transaction, committed when it returns `Ok` and aborted otherwise.
pub(crate) async fn transaction<R, E, Fut>(mongo: &MongoConnection, future: Fut) -> Result<R, E>
where
    E: crate::query::generics::TransactionError,
    Fut: std::future::Future<Output = Result<R, E>>,
{
    #[cfg(feature = "postgres")]
    let failed = |error: mongodb::error::Error| {
        E::from(diesel::result::Error::DatabaseError(
            diesel::result::DatabaseErrorKind::Unknown,
            Box::new(error.to_string()),
        ))
    };
    #[cfg(not(feature = "postgres"))]
    let failed = |error: mongodb::error::Error| {
        router_env::logger::error!(?error, "MongoDB transaction failed");
        E::from(DatabaseError::Others)
    };
    {
        let mut open = mongo.session.lock().await;
        if open.is_some() {
            // Already inside a transaction: join it, as diesel does without a savepoint.
            drop(open);
            return future.await;
        }
        let mut session = mongo
            .database
            .client()
            .start_session()
            .await
            .map_err(failed)?;
        session.start_transaction().await.map_err(failed)?;
        *open = Some(session);
    }
    let result = future.await;
    let Some(mut session) = mongo.session.lock().await.take() else {
        return result;
    };
    match result {
        Ok(value) => commit(&mut session).await.map(|()| value).map_err(failed),
        Err(error) => {
            let _ = session.abort_transaction().await;
            Err(error)
        }
    }
}
