//! Errors raised while translating a Diesel query or running it against MongoDB.

/// Custom result alias, mirroring `common_utils::errors::CustomResult`.
pub type CustomResult<T, E> = error_stack::Result<T, E>;

/// Everything that can go wrong between receiving a query from Diesel and answering it.
///
/// The first group is raised while reading and resolving the statement, before any command is
/// sent. The second group can only come from MongoDB itself.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum MongoInterfaceError {
    /// The statement uses SQL this layer does not translate. Returned instead of guessing.
    #[error("Unsupported SQL: {construct}")]
    UnsupportedSql {
        /// The construct that is not translated.
        construct: String,
    },
    /// The SQL text does not have the form Diesel generates.
    #[error("Unexpected SQL at token {position}: expected {expected}")]
    SqlSyntax {
        /// What the reader was looking for.
        expected: String,
        /// Index of the token it found instead.
        position: usize,
    },
    /// A name cannot be used as a table or column name.
    #[error("Invalid identifier `{name}`")]
    InvalidIdentifier {
        /// The rejected name.
        name: String,
    },
    /// The statement names a table the catalog does not hold.
    #[error("Unknown table `{table}`")]
    UnknownTable {
        /// The table name.
        table: String,
    },
    /// The statement names a column the table does not have.
    #[error("Unknown column `{column}` of table `{table}`")]
    UnknownColumn {
        /// The table name.
        table: String,
        /// The column name.
        column: String,
    },
    /// The statement refers to a bind parameter that was not supplied.
    #[error("Bind parameter ${number} was not supplied")]
    MissingBind {
        /// One-based parameter number.
        number: usize,
    },
    /// A PostgreSQL type this layer has no conversion for.
    #[error("PostgreSQL type {oid} is not supported")]
    UnknownType {
        /// Type OID.
        oid: u32,
    },
    /// A bind parameter could not be decoded from PostgreSQL's binary format.
    #[error("Failed to decode bind parameter of PostgreSQL type {oid}")]
    BindDecodeError {
        /// Type OID of the parameter.
        oid: u32,
    },
    /// A stored value could not be encoded into PostgreSQL's binary format.
    #[error("Failed to encode column `{column}` as PostgreSQL type {oid}")]
    ValueEncodeError {
        /// Column being read.
        column: String,
        /// Type OID Diesel expects.
        oid: u32,
    },
    /// A column declared NOT NULL was given no value.
    #[error("Null value in column `{column}` violates its not-null constraint")]
    NotNullViolation {
        /// Column that was left empty.
        column: String,
    },
    /// The catalog file is missing or malformed.
    #[error("Invalid catalog: {reason}")]
    InvalidCatalog {
        /// What is wrong with it.
        reason: String,
    },
    /// The MongoDB URL is invalid or the server cannot be reached.
    #[error("Failed to connect to MongoDB")]
    ConnectionError,
    /// MongoDB rejected a write because a unique key already exists.
    #[error("Duplicate value for a unique key")]
    DuplicateValue,
    /// MongoDB aborted a transaction because another one changed the same rows first.
    #[error("Transaction aborted by a conflicting write")]
    WriteConflict,
    /// A stored row lacks a column that may not be NULL and has no fixed default to stand in.
    #[error("Stored row of `{table}` has no value for NOT NULL column `{column}`; the database needs the prepare step")]
    MissingValue {
        /// The table.
        table: String,
        /// The column.
        column: String,
    },
    /// The database has not been through the prepare step for the catalog in use.
    #[error("Database `{database}` has not been prepared for this catalog")]
    NotPrepared {
        /// The MongoDB database.
        database: String,
    },
    /// Any other failure reported by MongoDB.
    #[error("MongoDB command failed")]
    CommandFailed,
}

impl MongoInterfaceError {
    /// Shorthand for [`Self::UnsupportedSql`].
    pub fn unsupported(construct: impl Into<String>) -> Self {
        Self::UnsupportedSql {
            construct: construct.into(),
        }
    }
}
