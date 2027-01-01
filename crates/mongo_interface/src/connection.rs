//! A Diesel connection that answers from MongoDB.
//!
//! To Diesel this is a PostgreSQL connection: the backend type is [`Pg`], so every query the
//! application already builds compiles and runs unchanged. Instead of sending the query to a
//! server, this connection takes the SQL text and bind parameters Diesel produced, runs the
//! equivalent MongoDB command, and hands the result back as rows in PostgreSQL's binary format.

use std::{
    collections::{HashMap, HashSet},
    num::NonZeroU32,
    sync::{Arc, Mutex, OnceLock, RwLock},
};

use diesel::{
    connection::{
        AnsiTransactionManager, CacheSize, ConnectionSealed, DefaultLoadingMode, Instrumentation,
        LoadConnection, SimpleConnection,
    },
    expression::QueryMetadata,
    pg::{GetPgMetadataCache, Pg, PgMetadataCache, PgQueryBuilder, PgTypeMetadata, PgValue},
    query_builder::{bind_collector::RawBytesBindCollector, Query, QueryBuilder, QueryFragment, QueryId},
    result::{DatabaseErrorKind, Error as DieselError},
    row::{Field, PartialRow, Row, RowIndex, RowSealed},
    Connection, ConnectionError, ConnectionResult, QueryResult,
};
use error_stack::{report, Report, ResultExt};
use mongodb::{
    bson::{doc, Bson},
    options::ClientOptions,
    sync::{Client, ClientSession, Database},
};

use crate::{
    catalog::Catalog,
    codec::{self, PgType},
    errors::{CustomResult, MongoInterfaceError},
    executor::{mongo_error, Executor, Outcome, RowSet},
    plan::Planner,
    prepare::is_prepared,
    sql::{self, Statement},
    types::{Datum, SchemaName},
};

/// Parsed statements kept for the whole process. Diesel produces the same text for the same
/// query shape, with the values passed separately, so a statement is read once and reused.
const STATEMENT_CACHE_LIMIT: usize = 2048;
/// Type caches kept for connections to come. Far above the number of connections an
/// application has open at once; past it a cache is dropped and built again when needed.
const METADATA_CACHE_LIMIT: usize = 1024;

/// Environment variable naming the MongoDB URL, used when the URL handed to
/// [`Connection::establish`] is not a MongoDB one (the application passes its PostgreSQL URL).
pub const URL_VARIABLE: &str = "MONGO_INTERFACE_URL";
/// Environment variable naming the catalog file.
pub const CATALOG_VARIABLE: &str = "MONGO_INTERFACE_CATALOG";
/// The environment variable that names the database, for a MongoDB URL that names none. When set
/// it is used in place of the database in the URL.
pub const DATABASE_VARIABLE: &str = "MONGO_INTERFACE_DATABASE";
/// The environment variable that says where a joined read is sorted: `after_joins` or
/// `before_joins`. Unset, the server named by [`URL_VARIABLE`] decides.
pub const SORT_VARIABLE: &str = "MONGO_INTERFACE_SORT";
/// The environment variable that sets how many sockets the MongoDB client may open to each
/// server, in place of `maxPoolSize` in the URL. Unset, the URL decides, and the driver's own
/// default (10) applies when the URL does not say.
///
/// An application that makes a connection for each piece of work has no pool of its own in
/// front of this one, so this is the number of statements that run on MongoDB at once.
pub const MAX_POOL_SIZE_VARIABLE: &str = "MONGO_INTERFACE_MAX_POOL_SIZE";

/// Where a transaction reads. A transaction may only read from the primary, and the driver refuses
/// to start one when the URL asks for anything else, as the usual Amazon DocumentDB URL does with
/// `readPreference=secondaryPreferred`. Reads outside a transaction still follow the URL.
pub(crate) fn primary() -> mongodb::options::SelectionCriteria {
    mongodb::options::SelectionCriteria::ReadPreference(mongodb::options::ReadPreference::Primary)
}

/// Whether a joined read has to be sorted after its joins.
///
/// MongoDB keeps the order of rows through a lookup, so a read is sorted first, on an index, and
/// stops when its page is full. Amazon DocumentDB promises an order only for a sort that is the
/// last one to run, so there the sort moves after the joins and every matching row is joined.
pub(crate) fn sort_after_joins() -> bool {
    static CHOICE: OnceLock<bool> = OnceLock::new();
    *CHOICE.get_or_init(|| match std::env::var(SORT_VARIABLE).as_deref() {
        Ok("after_joins") => true,
        Ok("before_joins") => false,
        _ => configured_url().is_some_and(|url| url.contains(".docdb.amazonaws.com")),
    })
}

static CATALOG: OnceLock<Arc<Catalog>> = OnceLock::new();
static URL: OnceLock<String> = OnceLock::new();
static CLIENTS: OnceLock<Mutex<HashMap<String, Client>>> = OnceLock::new();
/// Statements already parsed, by their SQL text. A statement's parsed form depends on its text
/// alone, so every connection shares these, and a connection made for one statement does not
/// parse it again.
static STATEMENTS: OnceLock<RwLock<HashMap<String, Arc<Statement>>>> = OnceLock::new();
/// The type caches of connections that have been dropped, for the next connections to take.
///
/// Diesel keeps, per connection, the OIDs of the custom types it has asked about, and asks
/// again on a new connection. Here an OID is derived from the type's name, so a cache filled
/// by one connection is right for any other, and handing them on spares a connection made for
/// one statement from asking about every enum in it.
static METADATA_CACHES: Mutex<Vec<PgMetadataCache>> = Mutex::new(Vec::new());
/// Databases this process has already seen to be prepared, as (MongoDB URL, database name).
static PREPARED: OnceLock<Mutex<HashSet<(String, String)>>> = OnceLock::new();

/// The schema PostgreSQL would use when no `search_path` is given. It maps to the database the
/// MongoDB URL names, so a deployment with one tenant needs no naming rule at all.
const DEFAULT_SCHEMA: &str = "public";
/// MongoDB's limit on the length of a database name, in bytes.
const DATABASE_NAME_LIMIT: usize = 63;

/// Set the MongoDB URL for every connection of this process. Without this call the URL is read
/// from [`URL_VARIABLE`].
///
/// For an application that is handed the URL encrypted and decrypts it itself: the variable then
/// holds ciphertext, and this is how the plain URL reaches the connection. The first call wins.
pub fn set_url(url: String) {
    URL.get_or_init(|| url);
}

fn configured_url() -> Option<String> {
    URL.get().cloned().or_else(|| std::env::var(URL_VARIABLE).ok())
}

/// Prepare the database of one schema, with the URL and the catalog this process is configured
/// with, and store each of `configs` (key, value) that the database does not hold yet. Returns
/// what was done, and the keys that were stored.
///
/// For an application to call at start, once per schema it uses, before it opens connections.
pub fn prepare_schema(schema: &str, configs: &[(String, String)]) -> CustomResult<(crate::prepare::Prepared, Vec<String>), MongoInterfaceError> {
    let url = configured_url().ok_or_else(|| {
        report!(MongoInterfaceError::ConnectionError).attach_printable(format!("{URL_VARIABLE} is not set"))
    })?;
    let schema = SchemaName::new(schema).change_context(MongoInterfaceError::ConnectionError)?;
    let (_, database) = open(&url, Some(&schema))?;
    let prepared = crate::prepare::prepare(&database, &*catalog()?, &[])?;
    let mut stored = Vec::new();
    for (key, value) in configs {
        if crate::prepare::seed_config(&database, key, value)? {
            stored.push(key.clone());
        }
    }
    Ok((prepared, stored))
}

/// Set the catalog for every connection of this process. Without this call the catalog is read
/// from the file named by [`CATALOG_VARIABLE`].
pub fn set_catalog(catalog: Catalog) -> Arc<Catalog> {
    Arc::clone(CATALOG.get_or_init(|| Arc::new(catalog)))
}

fn catalog() -> CustomResult<Arc<Catalog>, MongoInterfaceError> {
    if let Some(catalog) = CATALOG.get() {
        return Ok(Arc::clone(catalog));
    }
    let path = std::env::var(CATALOG_VARIABLE)
        .change_context(MongoInterfaceError::InvalidCatalog {
            reason: format!("{CATALOG_VARIABLE} is not set"),
        })?;
    Ok(set_catalog(Catalog::from_file(&path)?))
}

/// One MongoDB client per URL for the whole process. The client keeps its own socket pool and is
/// cheap to clone, so every pooled Diesel connection shares it.
fn client(url: &str) -> CustomResult<Client, MongoInterfaceError> {
    let mut clients = CLIENTS
        .get_or_init(Mutex::default)
        .lock()
        .map_err(|_| report!(MongoInterfaceError::ConnectionError))?;
    if let Some(client) = clients.get(url) {
        return Ok(client.clone());
    }
    let mut options = ClientOptions::parse(url).run().change_context(MongoInterfaceError::ConnectionError)?;
    if let Some(sockets) = std::env::var(MAX_POOL_SIZE_VARIABLE).ok().and_then(|value| value.parse::<u32>().ok()) {
        options.max_pool_size = Some(sockets);
    }
    let client = Client::with_options(options).change_context(MongoInterfaceError::ConnectionError)?;
    clients.insert(url.to_string(), client.clone());
    Ok(client)
}

/// Undo the `%XX` escapes of a URL query value.
fn percent_decoded(text: &str) -> String {
    let mut pieces = text.split('%');
    let mut bytes = pieces.next().unwrap_or_default().as_bytes().to_vec();
    for piece in pieces {
        match piece.get(..2).and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
            Some(byte) => {
                bytes.push(byte);
                bytes.extend_from_slice(piece.get(2..).unwrap_or_default().as_bytes());
            }
            None => {
                bytes.push(b'%');
                bytes.extend_from_slice(piece.as_bytes());
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// The schema a PostgreSQL URL selects through `options=-c search_path=<schema>`.
///
/// The application gives each tenant its own schema this way, and it is the only part of that URL
/// this connection uses. A `search_path` listing several schemas has no meaning here and is
/// refused rather than guessed at.
fn schema_of(postgres_url: &str) -> CustomResult<Option<SchemaName>, MongoInterfaceError> {
    let options = postgres_url
        .split_once('?')
        .and_then(|(_, query)| query.split('&').find_map(|pair| pair.strip_prefix("options=")))
        .map(percent_decoded);
    let path = options
        .as_deref()
        .and_then(|options| options.split_once("search_path="))
        .map(|(_, rest)| rest.split_whitespace().next().unwrap_or_default());
    match path {
        None => Ok(None),
        Some(path) => SchemaName::new(path.trim_matches('"'))
            .map(Some)
            .change_context(MongoInterfaceError::ConnectionError)
            .attach_printable_lazy(|| format!("search_path `{path}` does not name one schema")),
    }
}

fn open(mongodb_url: &str, schema: Option<&SchemaName>) -> CustomResult<(Client, Database), MongoInterfaceError> {
    let client = client(mongodb_url)?;
    let named = match std::env::var(DATABASE_VARIABLE).ok().filter(|name| !name.is_empty()) {
        Some(name) => client.database(&name),
        None => client.default_database().ok_or_else(|| {
            report!(MongoInterfaceError::ConnectionError)
                .attach_printable(format!("the MongoDB URL must name a database, or {DATABASE_VARIABLE} must be set"))
        })?,
    };
    let database = match schema {
        Some(schema) if schema.as_str() != DEFAULT_SCHEMA => {
            let name = format!("{}_{schema}", named.name());
            if name.len() > DATABASE_NAME_LIMIT {
                return Err(report!(MongoInterfaceError::ConnectionError)
                    .attach_printable(format!("database name `{name}` is longer than {DATABASE_NAME_LIMIT} bytes")));
            }
            client.database(&name)
        }
        Some(_) | None => named,
    };
    Ok((client, database))
}

/// The MongoDB database that holds a schema's tables.
///
/// Each PostgreSQL schema is its own database, so tenants never share a collection: schema
/// `public`, or no schema, is the database the URL names, and any other schema is
/// `<that database>_<schema>`. All of them share one client and its sockets.
pub fn database_for(mongodb_url: &str, schema: Option<&SchemaName>) -> CustomResult<Database, MongoInterfaceError> {
    open(mongodb_url, schema).map(|(_, database)| database)
}

/// Refuse a database the prepare step has not been run on. The answer is kept per process, so
/// the check costs one read the first time a database is used.
fn require_prepared(mongodb_url: &str, database: &Database, catalog: &Catalog) -> CustomResult<(), MongoInterfaceError> {
    let key = (mongodb_url.to_string(), database.name().to_string());
    let seen = || {
        PREPARED
            .get_or_init(Mutex::default)
            .lock()
            .map_err(|_| report!(MongoInterfaceError::ConnectionError))
    };
    if seen()?.contains(&key) {
        return Ok(());
    }
    if !is_prepared(database, catalog)? {
        return Err(report!(MongoInterfaceError::NotPrepared {
            database: database.name().to_string(),
        }));
    }
    seen()?.insert(key);
    Ok(())
}

fn to_diesel(error: Report<MongoInterfaceError>) -> DieselError {
    let message = format!("{error:?}");
    match error.current_context() {
        MongoInterfaceError::DuplicateValue => {
            DieselError::DatabaseError(DatabaseErrorKind::UniqueViolation, Box::new(message))
        }
        MongoInterfaceError::NotNullViolation { .. } => {
            DieselError::DatabaseError(DatabaseErrorKind::NotNullViolation, Box::new(message))
        }
        // PostgreSQL reports a transaction that lost to a concurrent one the same way, and callers
        // that retry on it keep working.
        MongoInterfaceError::WriteConflict => {
            DieselError::DatabaseError(DatabaseErrorKind::SerializationFailure, Box::new(message))
        }
        MongoInterfaceError::UnsupportedSql { .. }
        | MongoInterfaceError::SqlSyntax { .. }
        | MongoInterfaceError::InvalidIdentifier { .. }
        | MongoInterfaceError::UnknownTable { .. }
        | MongoInterfaceError::UnknownColumn { .. }
        | MongoInterfaceError::MissingBind { .. } => DieselError::QueryBuilderError(message.into()),
        MongoInterfaceError::BindDecodeError { .. } | MongoInterfaceError::UnknownType { .. } => {
            DieselError::SerializationError(message.into())
        }
        MongoInterfaceError::ValueEncodeError { .. } | MongoInterfaceError::MissingValue { .. } => {
            DieselError::DeserializationError(message.into())
        }
        MongoInterfaceError::ConnectionError
        | MongoInterfaceError::NotPrepared { .. }
        | MongoInterfaceError::CommandFailed
        | MongoInterfaceError::InvalidCatalog { .. } => {
            DieselError::DatabaseError(DatabaseErrorKind::Unknown, Box::new(message))
        }
    }
}

/// A Diesel connection backed by a MongoDB database.
#[allow(missing_debug_implementations)]
pub struct MongoConnection {
    client: Client,
    database: Database,
    catalog: Arc<Catalog>,
    session: Option<ClientSession>,
    metadata_cache: PgMetadataCache,
    transaction_state: AnsiTransactionManager,
    instrumentation: Option<Box<dyn Instrumentation>>,
}

impl Drop for MongoConnection {
    /// Leave this connection's type cache for the next connection.
    fn drop(&mut self) {
        let cache = std::mem::take(&mut self.metadata_cache);
        if let Ok(mut caches) = METADATA_CACHES.lock() {
            if caches.len() < METADATA_CACHE_LIMIT {
                caches.push(cache);
            }
        }
    }
}

impl MongoConnection {
    /// The database this connection reads and writes.
    pub fn database(&self) -> &Database {
        &self.database
    }

    /// The catalog in use.
    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    /// Render a Diesel query to its SQL text and its bind values, decoded.
    fn render<T>(&mut self, source: &T) -> QueryResult<(String, Vec<Datum>)>
    where
        T: QueryFragment<Pg>,
    {
        let mut builder = PgQueryBuilder::default();
        source.to_sql(&mut builder, &Pg)?;
        let sql = builder.finish();
        let mut collector = RawBytesBindCollector::<Pg>::new();
        source.collect_binds(&mut collector, self, &Pg)?;
        let binds = collector
            .binds
            .iter()
            .zip(&collector.metadata)
            .map(|(bytes, metadata)| {
                let Some(bytes) = bytes else {
                    return Ok(Datum::Null);
                };
                let oid = metadata
                    .oid()
                    .map_err(|error| DieselError::SerializationError(error.to_string().into()))?;
                PgType::from_oid(oid)
                    .and_then(|pg_type| pg_type.decode(bytes))
                    .map(Datum::Value)
                    .map_err(to_diesel)
            })
            .collect::<QueryResult<Vec<_>>>()?;
        Ok((sql, binds))
    }

    /// The parsed form of a statement, read once per distinct SQL text.
    fn statement(sql: &str) -> CustomResult<Arc<Statement>, MongoInterfaceError> {
        let statements = STATEMENTS.get_or_init(RwLock::default);
        if let Some(statement) = statements.read().ok().and_then(|known| known.get(sql).map(Arc::clone)) {
            return Ok(statement);
        }
        let statement = Arc::new(sql::parse(sql)?);
        if let Ok(mut known) = statements.write() {
            if known.len() >= STATEMENT_CACHE_LIMIT {
                known.clear();
            }
            known.insert(sql.to_string(), Arc::clone(&statement));
        }
        Ok(statement)
    }

    /// Read, resolve and run one statement. The first two steps raise every error the statement
    /// itself can cause, before any command reaches MongoDB.
    fn run(&mut self, sql: &str, binds: &[Datum]) -> QueryResult<Outcome> {
        // Diesel asks the server for the OID of each custom type the first time it is used. There
        // is no server here, so every enum gets a fixed made-up OID derived from its name.
        if sql.contains("\"pg_type\"") {
            let name = match binds.first() {
                Some(Datum::Value(Bson::String(name))) => name.as_str(),
                _ => "",
            };
            let (oid, array_oid) = codec::enum_oids(name);
            return Ok(Outcome::Rows(RowSet {
                labels: vec!["oid".to_string(), "typarray".to_string()],
                rows: vec![vec![Some(Bson::Int64(i64::from(oid))), Some(Bson::Int64(i64::from(array_oid)))]],
            }));
        }
        let plan = Self::statement(sql)
            .and_then(|statement| Planner::new(&self.catalog, binds).plan(&statement))
            .attach_printable_lazy(|| sql.to_string())
            .map_err(to_diesel)?;
        // Trace, not debug: this is every statement's full text, and an application that logs at
        // debug would spend its time writing it.
        tracing::trace!(sql, "running statement on MongoDB");
        Executor {
            client: &self.client,
            database: &self.database,
            session: &mut self.session,
        }
        .execute(plan)
        .attach_printable_lazy(|| sql.to_string())
        .map_err(to_diesel)
    }
}

impl GetPgMetadataCache for MongoConnection {
    fn get_metadata_cache(&mut self) -> &mut PgMetadataCache {
        &mut self.metadata_cache
    }
}

impl SimpleConnection for MongoConnection {
    /// Diesel's transaction manager sends `BEGIN`, `COMMIT` and `ROLLBACK` through here. They map
    /// to a MongoDB session transaction, which needs a replica set.
    fn batch_execute(&mut self, query: &str) -> QueryResult<()> {
        let command = query.trim().trim_end_matches(';').trim().to_ascii_uppercase();
        let outcome = match command.as_str() {
            "BEGIN" => self.client.start_session().causal_consistency(false).run().and_then(|mut session| {
                session.start_transaction().selection_criteria(primary()).run()?;
                self.session = Some(session);
                Ok(())
            }),
            "COMMIT" => match self.session.take() {
                Some(mut session) => session.commit_transaction().run(),
                None => Ok(()),
            },
            "ROLLBACK" => match self.session.take() {
                Some(mut session) => session.abort_transaction().run(),
                None => Ok(()),
            },
            _ => {
                return Err(to_diesel(report!(MongoInterfaceError::unsupported(format!(
                    "the raw SQL command `{query}`"
                )))))
            }
        };
        outcome.map_err(|error| to_diesel(mongo_error(error)))
    }
}

impl ConnectionSealed for MongoConnection {}

impl Connection for MongoConnection {
    type Backend = Pg;
    type TransactionManager = AnsiTransactionManager;

    fn establish(database_url: &str) -> ConnectionResult<Self> {
        let bad_connection = |error: Report<MongoInterfaceError>| ConnectionError::BadConnection(format!("{error:?}"));
        // The application passes its PostgreSQL URL. The server it names is not used; the schema
        // it selects is, because that is how the application keeps tenants apart.
        let (url, schema) = if database_url.starts_with("mongodb") {
            (database_url.to_string(), None)
        } else {
            let url = configured_url()
                .ok_or_else(|| ConnectionError::InvalidConnectionUrl(format!("{URL_VARIABLE} is not set")))?;
            (url, schema_of(database_url).map_err(bad_connection)?)
        };
        let (client, database) = open(&url, schema.as_ref()).map_err(bad_connection)?;
        let catalog = catalog().map_err(bad_connection)?;
        require_prepared(&url, &database, &catalog).map_err(bad_connection)?;
        Ok(Self {
            client,
            database,
            catalog,
            session: None,
            metadata_cache: METADATA_CACHES.lock().ok().and_then(|mut caches| caches.pop()).unwrap_or_default(),
            transaction_state: AnsiTransactionManager::default(),
            instrumentation: None,
        })
    }

    fn execute_returning_count<T>(&mut self, source: &T) -> QueryResult<usize>
    where
        T: QueryFragment<Self::Backend> + QueryId,
    {
        let (sql, binds) = self.render(source)?;
        Ok(match self.run(&sql, &binds)? {
            Outcome::Affected(count) => count,
            Outcome::Rows(rows) => rows.rows.len(),
        })
    }

    fn transaction_state(&mut self) -> &mut AnsiTransactionManager {
        &mut self.transaction_state
    }

    fn instrumentation(&mut self) -> &mut dyn Instrumentation {
        &mut self.instrumentation
    }

    fn set_instrumentation(&mut self, instrumentation: impl Instrumentation) {
        self.instrumentation = Some(Box::new(instrumentation));
    }

    fn set_prepared_statement_cache_size(&mut self, _size: CacheSize) {}
}

impl LoadConnection<DefaultLoadingMode> for MongoConnection {
    type Cursor<'conn, 'query> = MongoCursor;
    type Row<'conn, 'query> = MongoRow;

    fn load<'conn, 'query, T>(&'conn mut self, source: T) -> QueryResult<Self::Cursor<'conn, 'query>>
    where
        T: Query + QueryFragment<Self::Backend> + QueryId + 'query,
        Self::Backend: QueryMetadata<T::SqlType>,
    {
        // Diesel knows the SQL type of every column it is about to read. Those types decide how
        // each stored value is encoded, so no column types need to be kept anywhere else.
        let mut expected: Vec<Option<PgTypeMetadata>> = Vec::new();
        <Pg as QueryMetadata<T::SqlType>>::row_metadata(self, &mut expected);
        let (sql, binds) = self.render(&source)?;
        let RowSet { labels, rows } = match self.run(&sql, &binds)? {
            Outcome::Rows(rows) => rows,
            Outcome::Affected(_) => RowSet {
                labels: Vec::new(),
                rows: Vec::new(),
            },
        };
        if labels.len() != expected.len() && !rows.is_empty() {
            return Err(to_diesel(report!(MongoInterfaceError::unsupported(format!(
                "a statement returning {} columns where the query expects {}: {sql}",
                labels.len(),
                expected.len()
            )))));
        }
        let columns = labels
            .into_iter()
            .zip(expected)
            .map(|(name, metadata)| {
                let oid = metadata.and_then(|metadata| metadata.oid().ok()).ok_or_else(|| {
                    to_diesel(report!(MongoInterfaceError::unsupported(format!(
                        "column `{name}` with no declared type: {sql}"
                    ))))
                })?;
                let pg_type = PgType::from_oid(oid).map_err(to_diesel)?;
                let oid = NonZeroU32::new(oid).ok_or_else(|| to_diesel(report!(MongoInterfaceError::UnknownType { oid })))?;
                Ok(ColumnInfo { name, oid, pg_type })
            })
            .collect::<QueryResult<Arc<[ColumnInfo]>>>()?;
        let rows = rows
            .iter()
            .map(|row| MongoRow::encode(&columns, row))
            .collect::<QueryResult<Vec<_>>>()?;
        Ok(MongoCursor { rows: rows.into_iter() })
    }
}

impl diesel::r2d2::R2D2Connection for MongoConnection {
    fn ping(&mut self) -> QueryResult<()> {
        self.database
            .run_command(doc! { "ping": 1 })
            .run()
            .map(|_| ())
            .map_err(|error| to_diesel(mongo_error(error)))
    }

    fn is_broken(&mut self) -> bool {
        false
    }
}

struct ColumnInfo {
    name: String,
    oid: NonZeroU32,
    pg_type: PgType,
}

/// One result row, already in PostgreSQL's binary format.
#[allow(missing_debug_implementations)]
pub struct MongoRow {
    columns: Arc<[ColumnInfo]>,
    values: Vec<Option<Vec<u8>>>,
}

impl MongoRow {
    fn encode(columns: &Arc<[ColumnInfo]>, row: &[Option<Bson>]) -> QueryResult<Self> {
        let values = columns
            .iter()
            .zip(row)
            .map(|(column, value)| column.pg_type.encode(&column.name, value.as_ref()).map_err(to_diesel))
            .collect::<QueryResult<Vec<_>>>()?;
        Ok(Self {
            columns: Arc::clone(columns),
            values,
        })
    }
}

impl RowSealed for MongoRow {}

impl<'a> Row<'a, Pg> for MongoRow {
    type Field<'f>
        = MongoField<'f>
    where
        'a: 'f,
        Self: 'f;
    type InnerPartialRow = Self;

    fn field_count(&self) -> usize {
        self.columns.len()
    }

    fn get<'b, I>(&'b self, idx: I) -> Option<Self::Field<'b>>
    where
        'a: 'b,
        Self: RowIndex<I>,
    {
        let index = self.idx(idx)?;
        Some(MongoField {
            column: self.columns.get(index)?,
            value: self.values.get(index)?.as_deref(),
        })
    }

    fn partial_row(&self, range: std::ops::Range<usize>) -> PartialRow<'_, Self::InnerPartialRow> {
        PartialRow::new(self, range)
    }
}

impl RowIndex<usize> for MongoRow {
    fn idx(&self, idx: usize) -> Option<usize> {
        (idx < self.columns.len()).then_some(idx)
    }
}

impl<'a> RowIndex<&'a str> for MongoRow {
    fn idx(&self, field_name: &'a str) -> Option<usize> {
        self.columns.iter().position(|column| column.name == field_name)
    }
}

/// One value of a [`MongoRow`].
#[allow(missing_debug_implementations)]
pub struct MongoField<'a> {
    column: &'a ColumnInfo,
    value: Option<&'a [u8]>,
}

impl<'a> Field<'a, Pg> for MongoField<'a> {
    fn field_name(&self) -> Option<&str> {
        Some(&self.column.name)
    }

    fn value(&self) -> Option<PgValue<'_>> {
        self.value.map(|raw| PgValue::new(raw, &self.column.oid))
    }
}

/// The rows of one result.
#[allow(missing_debug_implementations)]
pub struct MongoCursor {
    rows: std::vec::IntoIter<MongoRow>,
}

impl Iterator for MongoCursor {
    type Item = QueryResult<MongoRow>;

    fn next(&mut self) -> Option<Self::Item> {
        self.rows.next().map(Ok)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn the_schema_is_read_from_the_url_the_application_builds() {
        let url = |schema: &str| {
            format!("postgres://user:pass@host:5432/db?application_name=router&options=-c%20search_path%3D{schema}&keepalives=1&keepalives_idle=30")
        };
        assert_eq!(schema_of(&url("public")).unwrap().unwrap().as_str(), "public");
        assert_eq!(schema_of(&url("tenant_two")).unwrap().unwrap().as_str(), "tenant_two");
        assert_eq!(schema_of("postgres://user:pass@host:5432/db").unwrap(), None);
        assert_eq!(schema_of("postgres://user:pass@host:5432/db?application_name=router").unwrap(), None);
    }

    #[test]
    fn a_search_path_that_is_not_one_schema_is_refused() {
        assert!(schema_of("postgres://h/db?options=-c%20search_path%3Da,b").is_err());
        assert!(schema_of("postgres://h/db?options=-c%20search_path%3Da.b").is_err());
        assert!(schema_of("postgres://h/db?options=-c%20search_path%3D").is_err());
    }
}
