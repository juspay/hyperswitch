//! Runs a plan against MongoDB.
//!
//! Each row is one document whose fields are the row's columns, and SQL NULL is an absent field.
//!
//! The executor takes a [`Plan`], which has already been checked against the catalog and the bind
//! values. Nothing here can fail because of the statement: every error is MongoDB's.
//!
//! Atomicity follows from the plan's [`Target`]:
//! - a write that names one row is a single MongoDB command, which matches, changes and returns
//!   the row in one step;
//! - a write that may touch many rows runs inside a transaction, so it is all or nothing.

use error_stack::{report, Report};
use mongodb::{
    bson::{doc, Bson, Document},
    error::{ErrorKind, WriteFailure, TRANSIENT_TRANSACTION_ERROR},
    options::{FindOptions, ReturnDocument},
    sync::{Client, ClientSession, Collection, Database},
};

use crate::{
    errors::{CustomResult, MongoInterfaceError},
    plan::{
        Cell, ColumnPath, Count, Delete, Find, Group, GroupKey, GroupOutput, Insert, Join, NewRow, OnConflict, Output, Page,
        Plan, SortKey, Source, Target, Update, UpsertChange, WhenAbsent,
    },
    sql::JoinKind,
    types::{ColumnName, NonEmpty, TableName},
};

/// MongoDB's error code for a unique index violation.
const DUPLICATE_KEY: i32 = 11000;
/// MongoDB's error code for a write that lost to a concurrent transaction.
const WRITE_CONFLICT: i32 = 112;
/// Collection holding one counter per auto-increment column.
pub(crate) const SEQUENCES: &str = "__sequences";
/// How often a transaction this layer opened itself is retried after a conflict. With the pauses
/// below this allows about two seconds for the conflicting writer to finish, which is far longer
/// than a statement holds its rows.
const TRANSACTION_ATTEMPTS: u32 = 12;
/// How often an upsert is sent again when another session inserted the same key first.
const UPSERT_ATTEMPTS: usize = 5;

type Executed<T> = CustomResult<T, MongoInterfaceError>;

/// Rows of a result, by position.
#[derive(Debug, Clone, PartialEq)]
pub struct RowSet {
    /// One label per output column.
    pub labels: Vec<String>,
    /// One entry per row, each with one value per output column. `None` is SQL NULL.
    pub rows: Vec<Vec<Option<Bson>>>,
}

/// What a statement produced.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// Rows.
    Rows(RowSet),
    /// The number of rows a write touched, when it asked for nothing back.
    Affected(usize),
}

/// Runs the action inside the open transaction, if there is one.
macro_rules! run {
    ($session:expr, $action:expr) => {
        match $session.as_mut() {
            Some(session) => $action.session(&mut *session).run(),
            None => $action.run(),
        }
        .map_err(mongo_error)
    };
}

/// Turn a MongoDB error into this crate's error.
///
/// MongoDB's message for a duplicate key quotes the offending values. Only the index name and the
/// error code are kept, so row data does not travel into logs through the error.
pub fn mongo_error(error: mongodb::error::Error) -> Report<MongoInterfaceError> {
    let index_of = |message: &str| {
        message
            .split("index: ")
            .nth(1)
            .and_then(|rest| rest.split_whitespace().next())
            .map(|index| format!("unique index {index}"))
            .unwrap_or_else(|| "a unique index".to_string())
    };
    let (context, detail) = match error.kind.as_ref() {
        ErrorKind::Write(WriteFailure::WriteError(write)) if write.code == DUPLICATE_KEY => {
            (MongoInterfaceError::DuplicateValue, index_of(&write.message))
        }
        ErrorKind::Command(command) if command.code == DUPLICATE_KEY => {
            (MongoInterfaceError::DuplicateValue, index_of(&command.message))
        }
        ErrorKind::InsertMany(many)
            if many
                .write_errors
                .as_ref()
                .is_some_and(|errors| errors.iter().any(|write| write.code == DUPLICATE_KEY)) =>
        {
            (MongoInterfaceError::DuplicateValue, "a unique index".to_string())
        }
        ErrorKind::Command(command) if command.code == WRITE_CONFLICT => {
            (MongoInterfaceError::WriteConflict, command.code_name.clone())
        }
        _ if error.contains_label(TRANSIENT_TRANSACTION_ERROR) => {
            (MongoInterfaceError::WriteConflict, "transient transaction error".to_string())
        }
        ErrorKind::Write(WriteFailure::WriteError(write)) => {
            (MongoInterfaceError::CommandFailed, format!("write error {}", write.code))
        }
        ErrorKind::Command(command) => (
            MongoInterfaceError::CommandFailed,
            format!("{} ({})", command.code_name, command.code),
        ),
        ErrorKind::InsertMany(_) | ErrorKind::BulkWrite(_) => {
            (MongoInterfaceError::CommandFailed, "bulk write error".to_string())
        }
        other => (MongoInterfaceError::CommandFailed, other.to_string()),
    };
    report!(context).attach_printable(detail)
}

/// The value of one result column. `base` is the statement's first table.
fn value_of(base: &TableName, document: &Document, output: &Output) -> Executed<Option<Bson>> {
    let (table, column, row) = match &output.path {
        ColumnPath::Base(column) => (base, column, Some(document)),
        ColumnPath::Joined { table, column } => (table, column, document.get_document(table.as_str()).ok()),
    };
    // A LEFT JOIN that matched nothing has no row, and every column of it is NULL.
    let Some(row) = row else { return Ok(None) };
    match (row.get(column.as_str()), &output.when_absent) {
        (Some(value), _) => Ok(Some(value.clone())),
        (None, WhenAbsent::Null) => Ok(None),
        (None, WhenAbsent::Default(value)) => Ok(Some(value.clone())),
        (None, WhenAbsent::Missing) => Err(report!(MongoInterfaceError::MissingValue {
            table: table.to_string(),
            column: column.to_string(),
        })),
    }
}

fn rows_of(table: &TableName, outputs: &[Output], documents: &[Document]) -> Executed<RowSet> {
    Ok(RowSet {
        labels: outputs.iter().map(|output| output.path.column().to_string()).collect(),
        rows: documents
            .iter()
            .map(|document| outputs.iter().map(|output| value_of(table, document, output)).collect())
            .collect::<Executed<_>>()?,
    })
}

/// The stages that join one table in: a lookup by the first key pair, the matches narrowed to the
/// ones SQL would join, then one output row per match.
///
/// Only the equality form of `$lookup` is used. Every MongoDB-compatible server runs it; the form
/// that carries a sub-pipeline is missing from Amazon DocumentDB before 8.0.
fn join_stages(join: &Join) -> [Document; 3] {
    let (local, foreign) = join.on.first();
    let joined = join.table.as_str();
    // Matches of the lookup that also agree on every further key pair.
    let matches = if join.on.rest().is_empty() {
        Bson::String(format!("${joined}"))
    } else {
        let agree = join
            .on
            .rest()
            .iter()
            .map(|(local, foreign)| doc! { "$eq": [format!("$$candidate.{foreign}"), format!("${}", local.field())] })
            .collect::<Vec<_>>();
        Bson::Document(doc! { "$filter": { "input": format!("${joined}"), "as": "candidate", "cond": { "$and": agree } } })
    };
    // In SQL a NULL key matches nothing. The lookup would pair an absent field with joined rows
    // that lack the key field, so a row with a NULL in any of its keys keeps no match.
    let without_key = join
        .on
        .iter()
        .map(|(local, _)| doc! { "$eq": [{ "$ifNull": [format!("${}", local.field()), Bson::Null] }, Bson::Null] })
        .collect::<Vec<_>>();
    let none: Vec<Bson> = Vec::new();
    [
        doc! { "$lookup": {
            "from": joined,
            "localField": local.field(),
            "foreignField": foreign.as_str(),
            "as": joined,
        } },
        doc! { "$addFields": { joined: { "$cond": [{ "$or": without_key }, none, matches] } } },
        doc! { "$unwind": {
            "path": format!("${joined}"),
            "preserveNullAndEmptyArrays": join.kind == JoinKind::Left,
        } },
    ]
}

/// Sort stages that order NULLs the way PostgreSQL does: last when ascending, first when
/// descending. MongoDB does the opposite, so a nullable key is preceded by an "is null" flag.
/// Each entry is a field path, whether it is descending, and whether it can be NULL.
fn sort_stages(keys: &[(String, bool, bool)]) -> Vec<Document> {
    if keys.is_empty() {
        return Vec::new();
    }
    let mut flags = Document::new();
    let mut sort = Document::new();
    for (position, (field, descending, nullable)) in keys.iter().enumerate() {
        let direction = if *descending { -1 } else { 1 };
        if *nullable {
            let flag = format!("__null_{position}");
            flags.insert(
                flag.clone(),
                doc! { "$cond": [{ "$eq": [{ "$ifNull": [format!("${field}"), Bson::Null] }, Bson::Null] }, 1, 0] },
            );
            sort.insert(flag, direction);
        }
        sort.insert(field, direction);
    }
    let mut stages = Vec::new();
    if !flags.is_empty() {
        stages.push(doc! { "$addFields": flags });
    }
    stages.push(doc! { "$sort": sort });
    stages
}

fn page_stages(page: Page) -> Executed<Vec<Document>> {
    let mut stages = Vec::new();
    if let Some(skip) = page.skip {
        let skip = i64::try_from(skip).map_err(|_| report!(MongoInterfaceError::CommandFailed))?;
        stages.push(doc! { "$skip": skip });
    }
    if let Some(limit) = page.limit {
        stages.push(doc! { "$limit": limit });
    }
    Ok(stages)
}

/// The pipeline for a read with joins or a NULL-aware sort.
///
/// Conditions on the first table run first so they can use its indexes. When the sort needs only
/// NOT NULL columns of the first table it also runs before the joins, so MongoDB walks an index in
/// order and stops as soon as the page is full. A server that does not keep the order of rows
/// through a lookup is sorted after the joins instead: see [`crate::connection::sort_after_joins`].
fn read_pipeline(source: &Source, filter: Option<crate::plan::Filter>, order: &[SortKey], page: Page) -> Executed<Vec<Document>> {
    let (early, late) = match filter {
        Some(filter) if !source.joins.is_empty() => filter.split_for_join(),
        other => (other, None),
    };
    let keys = order
        .iter()
        .map(|key| (key.column.field(), key.descending, key.nullable))
        .collect::<Vec<_>>();
    let sort_first = (source.joins.is_empty() || !crate::connection::sort_after_joins())
        && order.iter().all(|key| !key.nullable && !key.column.is_joined());
    let mut pipeline = Vec::new();
    if let Some(early) = early {
        pipeline.push(doc! { "$match": early.document() });
    }
    if sort_first {
        pipeline.extend(sort_stages(&keys));
    }
    for join in &source.joins {
        pipeline.extend(join_stages(join));
    }
    if let Some(late) = late {
        pipeline.push(doc! { "$match": late.document() });
    }
    if !sort_first {
        pipeline.extend(sort_stages(&keys));
    }
    pipeline.extend(page_stages(page)?);
    Ok(pipeline)
}

/// Everything needed to run one plan.
#[allow(missing_debug_implementations)]
pub struct Executor<'a> {
    /// Used to open a transaction when a multi-row write needs one.
    pub client: &'a Client,
    /// Database holding one collection per table.
    pub database: &'a Database,
    /// The open transaction, if any.
    pub session: &'a mut Option<ClientSession>,
}

impl Executor<'_> {
    fn collection(&self, table: &TableName) -> Collection<Document> {
        self.database.collection(table.as_str())
    }

    /// Run `work` so that all of it happens or none of it does.
    ///
    /// Inside a transaction the caller opened, `work` simply joins it. Otherwise a transaction is
    /// opened for it, and retried when MongoDB aborts it because another write got there first.
    fn atomically<T>(&mut self, mut work: impl FnMut(&mut Self) -> Executed<T>) -> Executed<T> {
        if self.session.is_some() {
            return work(self);
        }
        let mut last_conflict = report!(MongoInterfaceError::WriteConflict);
        for attempt in 0..TRANSACTION_ATTEMPTS {
            // PostgreSQL makes the second writer wait for the first. MongoDB aborts it instead, so
            // the wait happens here: a short pause that grows with each attempt, capped at 256 ms.
            if attempt > 0 {
                // The wait holds this connection, so a database that aborts often shows here.
                tracing::warn!(attempt, "a transaction lost to another write and is being run again");
                std::thread::sleep(std::time::Duration::from_millis(1 << attempt.min(8)));
            }
            let mut session = self.client.start_session().causal_consistency(false).run().map_err(mongo_error)?;
            session.start_transaction().selection_criteria(crate::connection::primary()).run().map_err(mongo_error)?;
            *self.session = Some(session);
            let result = work(self);
            let session = self.session.take();
            let outcome = match (result, session) {
                (Ok(value), Some(mut session)) => session.commit_transaction().run().map(|()| value).map_err(mongo_error),
                (Ok(value), None) => Ok(value),
                (Err(error), session) => {
                    if let Some(mut session) = session {
                        // The transaction is being abandoned; a failed abort changes nothing.
                        drop(session.abort_transaction().run());
                    }
                    Err(error)
                }
            };
            match outcome {
                Err(error) if matches!(error.current_context(), MongoInterfaceError::WriteConflict) => {
                    last_conflict = error;
                }
                other => return other,
            }
        }
        Err(last_conflict)
    }

    fn find_documents(&mut self, table: &TableName, filter: Document, options: FindOptions) -> Executed<Vec<Document>> {
        let collection = self.collection(table);
        let action = collection.find(filter).with_options(options);
        match self.session.as_mut() {
            Some(session) => {
                let mut cursor = action.session(&mut *session).run().map_err(mongo_error)?;
                cursor.iter(session).collect::<Result<Vec<_>, _>>().map_err(mongo_error)
            }
            None => action
                .run()
                .map_err(mongo_error)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(mongo_error),
        }
    }

    fn aggregate(&mut self, table: &TableName, pipeline: Vec<Document>) -> Executed<Vec<Document>> {
        let collection = self.collection(table);
        let action = collection.aggregate(pipeline);
        match self.session.as_mut() {
            Some(session) => {
                let mut cursor = action.session(&mut *session).run().map_err(mongo_error)?;
                cursor.iter(session).collect::<Result<Vec<_>, _>>().map_err(mongo_error)
            }
            None => action
                .run()
                .map_err(mongo_error)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(mongo_error),
        }
    }

    fn find(&mut self, find: Find) -> Executed<RowSet> {
        let plain = find.source.joins.is_empty() && !find.order.iter().any(|key| key.nullable);
        let documents = if plain {
            let mut options = FindOptions::default();
            if !find.order.is_empty() {
                options.sort = Some(
                    find.order
                        .iter()
                        .map(|key| (key.column.field(), Bson::Int32(if key.descending { -1 } else { 1 })))
                        .collect(),
                );
            }
            options.limit = find.page.limit;
            options.skip = find.page.skip;
            let filter = find.filter.as_ref().map(crate::plan::Filter::document).unwrap_or_default();
            self.find_documents(&find.source.table, filter, options)?
        } else {
            let pipeline = read_pipeline(&find.source, find.filter, &find.order, find.page)?;
            self.aggregate(&find.source.table, pipeline)?
        };
        rows_of(&find.source.table, &find.columns, &documents)
    }

    fn count(&mut self, count: Count) -> Executed<RowSet> {
        let total = if count.source.joins.is_empty() {
            let filter = count.filter.as_ref().map(crate::plan::Filter::document).unwrap_or_default();
            let collection = self.collection(&count.source.table);
            let total = run!(self.session, collection.count_documents(filter))?;
            i64::try_from(total).map_err(|_| report!(MongoInterfaceError::CommandFailed))?
        } else {
            let mut pipeline = read_pipeline(&count.source, count.filter, &[], Page::default())?;
            pipeline.push(doc! { "$count": "total" });
            // No matching rows gives no document, which is a count of zero.
            self.aggregate(&count.source.table, pipeline)?
                .first()
                .and_then(|document| document.get("total"))
                .and_then(|total| total.as_i64().or_else(|| total.as_i32().map(i64::from)))
                .unwrap_or(0)
        };
        Ok(RowSet {
            labels: vec!["count".to_string()],
            rows: vec![vec![Some(Bson::Int64(total))]],
        })
    }

    fn group(&mut self, group: Group) -> Executed<RowSet> {
        let key_field = |position: usize| format!("k{position}");
        let mut id = Document::new();
        for (position, key) in group.keys.iter().enumerate() {
            let expression = match key {
                GroupKey::Column(column) => Bson::String(format!("${column}")),
                // `length()` counts characters, and is NULL for a NULL column.
                GroupKey::Length(column) => Bson::Document(doc! { "$cond": [
                    { "$eq": [{ "$type": format!("${column}") }, "string"] },
                    { "$strLenCP": format!("${column}") },
                    Bson::Null,
                ] }),
            };
            id.insert(key_field(position), expression);
        }
        let mut pipeline = Vec::new();
        if let Some(filter) = &group.filter {
            pipeline.push(doc! { "$match": filter.document() });
        }
        pipeline.push(doc! { "$group": { "_id": id, "total": { "$sum": 1_i64 } } });
        let order = group
            .order
            .iter()
            .map(|(position, descending)| (format!("_id.{}", key_field(*position)), *descending, true))
            .collect::<Vec<_>>();
        pipeline.extend(sort_stages(&order));
        pipeline.extend(page_stages(group.page)?);
        let documents = self.aggregate(&group.table, pipeline)?;
        let labels = group
            .outputs
            .iter()
            .map(|output| match output {
                GroupOutput::Count => "count".to_string(),
                GroupOutput::Key(position) => match group.keys.iter().nth(*position) {
                    Some(GroupKey::Column(column)) => column.to_string(),
                    Some(GroupKey::Length(_)) | None => "length".to_string(),
                },
            })
            .collect();
        let rows = documents
            .iter()
            .map(|document| {
                group
                    .outputs
                    .iter()
                    .map(|output| match output {
                        GroupOutput::Count => document.get("total").cloned(),
                        GroupOutput::Key(position) => document
                            .get_document("_id")
                            .ok()
                            .and_then(|id| id.get(key_field(*position)))
                            .filter(|value| !matches!(value, Bson::Null))
                            .cloned(),
                    })
                    .collect()
            })
            .collect();
        Ok(RowSet { labels, rows })
    }

    fn next_in_sequence(&mut self, table: &TableName, column: &ColumnName) -> Executed<Bson> {
        let sequences: Collection<Document> = self.database.collection(SEQUENCES);
        // A sequence is never rolled back in PostgreSQL either, so this runs outside any transaction.
        let counter = sequences
            .find_one_and_update(doc! { "_id": format!("{table}.{column}") }, doc! { "$inc": { "value": 1_i64 } })
            .upsert(true)
            .return_document(ReturnDocument::After)
            .run()
            .map_err(mongo_error)?;
        counter
            .and_then(|counter| counter.get("value").cloned())
            .ok_or_else(|| report!(MongoInterfaceError::CommandFailed).attach_printable("sequence returned no value"))
    }

    /// Build the document for a new row, drawing the values that only exist at write time.
    fn materialise(&mut self, table: &TableName, row: &NewRow) -> Executed<Document> {
        let mut document = Document::new();
        for (column, cell) in &row.0 {
            let value = match cell {
                Cell::Value(value) => value.clone(),
                Cell::Now => Bson::Int64(now_micros()),
                Cell::EpochText => Bson::String(epoch_text(now_micros())),
                Cell::Sequence => self.next_in_sequence(table, column)?,
            };
            document.insert(column.as_str(), value);
        }
        Ok(document)
    }

    /// Insert rows, leaving out those that already exist. Returns the rows that were written.
    fn insert_new_only(&mut self, collection: &Collection<Document>, documents: Vec<Document>) -> Executed<Vec<Document>> {
        let action = collection.insert_many(&documents).ordered(false);
        let result = match self.session.as_mut() {
            Some(session) => action.session(&mut *session).run(),
            None => action.run(),
        };
        let Err(error) = result else {
            return Ok(documents);
        };
        let only_duplicates = match error.kind.as_ref() {
            ErrorKind::InsertMany(many) if many.write_concern_error.is_none() => many
                .write_errors
                .as_ref()
                .filter(|errors| errors.iter().all(|write| write.code == DUPLICATE_KEY))
                .map(|errors| errors.iter().map(|write| write.index).collect::<Vec<_>>()),
            _ => None,
        };
        match only_duplicates {
            Some(skipped) => Ok(documents
                .into_iter()
                .enumerate()
                .filter(|(position, _)| !skipped.contains(position))
                .map(|(_, document)| document)
                .collect()),
            None => Err(mongo_error(error)),
        }
    }

    /// Insert one row, or change the existing row with the same key. Each step is one atomic command.
    fn upsert(
        &mut self,
        collection: &Collection<Document>,
        document: &Document,
        key: &NonEmpty<ColumnName>,
        changes: &[(ColumnName, UpsertChange)],
    ) -> Executed<Document> {
        let filter: Document = key
            .iter()
            .filter_map(|column| document.get(column.as_str()).map(|value| (column.to_string(), value.clone())))
            .collect();
        let mut set = Document::new();
        let mut unset = Document::new();
        let mut increment = Document::new();
        for (column, change) in changes {
            match change {
                UpsertChange::Set(value) => {
                    set.insert(column.as_str(), value.clone());
                }
                UpsertChange::Unset => {
                    unset.insert(column.as_str(), "");
                }
                UpsertChange::Increment(value) => {
                    increment.insert(column.as_str(), value.clone());
                }
                UpsertChange::FromNewRow(source) => match document.get(source.as_str()) {
                    Some(value) => {
                        set.insert(column.as_str(), value.clone());
                    }
                    None => {
                        unset.insert(column.as_str(), "");
                    }
                },
            }
        }
        let mut update = Document::new();
        for (operator, fields) in [("$set", set), ("$unset", unset), ("$inc", increment)] {
            if !fields.is_empty() {
                update.insert(operator, fields);
            }
        }
        // PostgreSQL applies the changes only to a row that already exists, and inserts a new row
        // exactly as given. So: change the existing row, and if there is none, insert. When
        // another session inserts the same key in between, the insert fails as a duplicate and
        // the next round finds that row and changes it.
        let in_transaction = self.session.is_some();
        for _ in 0..UPSERT_ATTEMPTS {
            let action = collection
                .find_one_and_update(filter.clone(), update.clone())
                .return_document(ReturnDocument::After);
            if let Some(existing) = run!(self.session, action)? {
                return Ok(existing);
            }
            match run!(self.session, collection.insert_one(document)) {
                Ok(_) => return Ok(document.clone()),
                // Inside a transaction MongoDB has already aborted it, so the error is final.
                Err(error) if in_transaction || !matches!(error.current_context(), MongoInterfaceError::DuplicateValue) => {
                    return Err(error);
                }
                Err(_) => {}
            }
        }
        Err(report!(MongoInterfaceError::DuplicateValue))
    }

    fn insert(&mut self, insert: Insert) -> Executed<Outcome> {
        let collection = self.collection(&insert.table);
        // Every row has been checked by now, so drawing sequence numbers cannot be wasted on a
        // statement that then fails its own checks.
        let documents = insert
            .rows
            .iter()
            .map(|row| self.materialise(&insert.table, row))
            .collect::<Executed<Vec<_>>>()?;
        let stored = match (&insert.on_conflict, documents.as_slice()) {
            (OnConflict::Fail, [single]) => {
                run!(self.session, collection.insert_one(single))?;
                documents
            }
            (OnConflict::Fail, _) => {
                self.atomically(|this| run!(this.session, collection.insert_many(&documents)).map(|_| ()))?;
                documents
            }
            (OnConflict::Skip, _) => self.insert_new_only(&collection, documents)?,
            (OnConflict::Update { key, changes }, [single]) => vec![self.upsert(&collection, single, key, changes)?],
            (OnConflict::Update { key, changes }, _) => self.atomically(|this| {
                documents
                    .iter()
                    .map(|document| this.upsert(&collection, document, key, changes))
                    .collect::<Executed<Vec<_>>>()
            })?,
        };
        Ok(if insert.returning.is_empty() {
            Outcome::Affected(stored.len())
        } else {
            Outcome::Rows(rows_of(&insert.table, &insert.returning, &stored)?)
        })
    }

    /// The `_id` of every row a condition matches, with the condition kept for the write itself.
    fn matching(&mut self, table: &TableName, filter: Option<&crate::plan::Filter>) -> Executed<Vec<Document>> {
        let filter = filter.map(crate::plan::Filter::document).unwrap_or_default();
        let mut options = FindOptions::default();
        options.projection = Some(doc! { "_id": 1 });
        // Outside a transaction a read follows the URL, which may prefer a secondary. These rows
        // are about to be written, so they are looked up where the write goes.
        if self.session.is_none() {
            options.selection_criteria = Some(crate::connection::primary());
        }
        Ok(self
            .find_documents(table, filter.clone(), options)?
            .into_iter()
            .filter_map(|document| document.get("_id").cloned())
            .map(|id| doc! { "$and": [{ "_id": id }, filter.clone()] })
            .collect())
    }

    /// Write every row a condition matches and give the rows back. `write` changes one row, or
    /// returns nothing when the row no longer matches.
    ///
    /// A condition that pins no unique key usually still matches one row: an application looks a
    /// row up by its id together with a column no unique index covers. One row needs no
    /// transaction, because one command writes one document atomically. So outside a
    /// transaction the rows are looked up first, and only two or more of them open one.
    ///
    /// The single command carries the condition again. A row that stopped matching between the
    /// lookup and the write is left alone, as PostgreSQL leaves a row it checks again after
    /// waiting for another writer. A row that starts to match after the lookup is not written,
    /// as PostgreSQL does not write a row its statement never saw.
    fn write_matching(
        &mut self,
        table: &TableName,
        filter: Option<&crate::plan::Filter>,
        mut write: impl FnMut(&mut Self, Document) -> Executed<Option<Document>>,
    ) -> Executed<Vec<Document>> {
        if self.session.is_none() {
            let mut targets = self.matching(table, filter)?;
            if targets.len() < 2 {
                return match targets.pop() {
                    Some(target) => Ok(write(self, target)?.into_iter().collect()),
                    None => Ok(Vec::new()),
                };
            }
        }
        self.atomically(|this| {
            let mut documents = Vec::new();
            for target in this.matching(table, filter)? {
                documents.extend(write(this, target)?);
            }
            Ok(documents)
        })
    }

    fn update(&mut self, update: Update) -> Executed<Outcome> {
        let collection = self.collection(&update.table);
        let changes = update.changes.document();
        let wants_rows = !update.returning.is_empty();
        let affected = |matched: u64| usize::try_from(matched).map_err(|_| report!(MongoInterfaceError::CommandFailed));
        let documents = match update.target {
            Target::OneRow(filter) if wants_rows => {
                let action = collection
                    .find_one_and_update(filter.document(), changes)
                    .return_document(ReturnDocument::After);
                run!(self.session, action)?.into_iter().collect::<Vec<_>>()
            }
            Target::OneRow(filter) => {
                let result = run!(self.session, collection.update_one(filter.document(), changes))?;
                return Ok(Outcome::Affected(affected(result.matched_count)?));
            }
            Target::ManyRows(filter) if wants_rows => self.write_matching(&update.table, filter.as_ref(), |this, target| {
                let action = collection
                    .find_one_and_update(target, changes.clone())
                    .return_document(ReturnDocument::After);
                run!(this.session, action)
            })?,
            Target::ManyRows(filter) => {
                let filter = filter.as_ref().map(crate::plan::Filter::document).unwrap_or_default();
                let matched = self.atomically(|this| {
                    run!(this.session, collection.update_many(filter.clone(), changes.clone())).map(|result| result.matched_count)
                })?;
                return Ok(Outcome::Affected(affected(matched)?));
            }
        };
        Ok(Outcome::Rows(rows_of(&update.table, &update.returning, &documents)?))
    }

    fn delete(&mut self, delete: Delete) -> Executed<Outcome> {
        let collection = self.collection(&delete.table);
        let wants_rows = !delete.returning.is_empty();
        let affected = |deleted: u64| usize::try_from(deleted).map_err(|_| report!(MongoInterfaceError::CommandFailed));
        let documents = match delete.target {
            Target::OneRow(filter) if wants_rows => run!(self.session, collection.find_one_and_delete(filter.document()))?
                .into_iter()
                .collect::<Vec<_>>(),
            Target::OneRow(filter) => {
                let result = run!(self.session, collection.delete_one(filter.document()))?;
                return Ok(Outcome::Affected(affected(result.deleted_count)?));
            }
            Target::ManyRows(filter) if wants_rows => self.write_matching(&delete.table, filter.as_ref(), |this, target| {
                run!(this.session, collection.find_one_and_delete(target))
            })?,
            Target::ManyRows(filter) => {
                let filter = filter.as_ref().map(crate::plan::Filter::document).unwrap_or_default();
                let deleted = self.atomically(|this| {
                    run!(this.session, collection.delete_many(filter.clone())).map(|result| result.deleted_count)
                })?;
                return Ok(Outcome::Affected(affected(deleted)?));
            }
        };
        Ok(Outcome::Rows(rows_of(&delete.table, &delete.returning, &documents)?))
    }

    /// Run a plan.
    pub fn execute(&mut self, plan: Plan) -> Executed<Outcome> {
        match plan {
            Plan::Constant(value) => Ok(Outcome::Rows(RowSet {
                labels: vec!["value".to_string()],
                rows: vec![vec![Some(Bson::Int64(value))]],
            })),
            Plan::Find(find) => self.find(find).map(Outcome::Rows),
            Plan::Count(count) => self.count(count).map(Outcome::Rows),
            Plan::Group(group) => self.group(group).map(Outcome::Rows),
            Plan::Insert(insert) => self.insert(insert),
            Plan::Update(update) => self.update(update),
            Plan::Delete(delete) => self.delete(delete),
        }
    }
}

/// A time as seconds since 1970 in text, the way `EXTRACT(epoch FROM now())::text` prints it.
pub(crate) fn epoch_text(micros: i64) -> String {
    format!("{}.{:06}", micros / 1_000_000, micros % 1_000_000)
}

/// The current time as microseconds since 1970, the stored form of a timestamp.
///
/// The workspace routes clock reads through `common_utils::date_time` so they can be recorded and
/// replayed. This crate does not depend on `common_utils` yet; when it is wired in, this is the
/// one place to switch over.
#[allow(clippy::disallowed_methods)]
pub(crate) fn now_micros() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_micros()).ok())
        .unwrap_or_default()
}
