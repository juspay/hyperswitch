//! Encoding of diesel_models table structs as MongoDB documents.
//!
//! A struct is stored one column per field, under the column name, the way Postgres stores that
//! column. `#[derive(router_derive::MongoDocument)]` generates the per-field calls; this module
//! decides how each field type is encoded:
//!
//! - Types with a [`MongoExact`] impl use it. Only types whose serde form loses information
//!   compared with Postgres need one: `PrimitiveDateTime` serializes with millisecond precision
//!   through `custom_serde::iso8601`, while Postgres keeps microseconds.
//! - Every other type goes through `serde_json`, which is also how diesel writes `jsonb` columns
//!   today, so the stored value matches what Postgres holds.
//!
//! The executor then stores `bytea` columns as BSON binary, using the runtime schema, and the
//! collection validator rejects any value Postgres would reject for the column.

use std::{
    collections::HashSet,
    marker::PhantomData,
    sync::{LazyLock, RwLock},
};

#[cfg(feature = "v1")]
pub(crate) mod attempt_lookup;
pub mod bootstrap;
pub(crate) mod exec;
pub mod filter;
pub mod labels;
pub mod schema;

pub use bson;
use bson::Bson;
pub use mongodb;
use serde::{de::DeserializeOwned, Serialize};
use time::{Date, Month, PrimitiveDateTime, Time};

/// A MongoDB database to run queries on, with the transaction `transaction_async` opened on it.
/// The driver pools connections inside `database`, so this is cheap to create per request.
pub struct MongoConnection {
    database: mongodb::Database,
    session: tokio::sync::Mutex<Option<mongodb::ClientSession>>,
}

impl MongoConnection {
    pub fn new(database: mongodb::Database) -> Self {
        Self {
            database,
            session: tokio::sync::Mutex::new(None),
        }
    }

    /// Whether this database is on a sharded cluster, as [`bootstrap::bootstrap`] found when it
    /// set the database up.
    pub(crate) fn is_sharded(&self) -> bool {
        SHARDED_DATABASES
            .read()
            .is_ok_and(|names| names.contains(self.database.name()))
    }
}

/// The databases [`bootstrap::bootstrap`] found reached through `mongos`. Every connection is
/// opened on a database bootstrap has set up, so a name missing here is on a replica set.
static SHARDED_DATABASES: LazyLock<RwLock<HashSet<String>>> = LazyLock::new(Default::default);

fn mark_sharded(name: &str) {
    if let Ok(mut names) = SHARDED_DATABASES.write() {
        names.insert(name.to_owned());
    }
}

/// A table struct that can be written to and read from a MongoDB document.
pub trait MongoDocument: Sized {
    /// Every field under its column name. `None` is written as BSON null.
    fn to_document(&self) -> CodecResult<bson::Document>;

    /// The struct from a stored document. A missing column reads as NULL.
    fn from_document(document: bson::Document) -> CodecResult<Self>;

    /// A projection of the struct's columns, so a read fetches what `SELECT` of the same
    /// struct would and no more.
    fn projection() -> bson::Document;

    /// The `$set` document of an update, following diesel's `AsChangeset` rules: a `None` field is
    /// left out, `Some(None)` writes NULL and a field that is not an `Option` is always written.
    fn to_changeset(&self) -> CodecResult<bson::Document>;
}

#[derive(Debug, thiserror::Error)]
pub enum CodecError {
    #[error("failed to encode column `{column}`: {message}")]
    Encode { column: String, message: String },
    #[error("failed to decode column `{column}`: {message}")]
    Decode { column: String, message: String },
}

pub type CodecResult<T> = Result<T, CodecError>;

fn encode_error(column: &str, message: impl ToString) -> CodecError {
    CodecError::Encode {
        column: column.to_owned(),
        message: message.to_string(),
    }
}

fn decode_error(column: &str, message: impl ToString) -> CodecError {
    CodecError::Decode {
        column: column.to_owned(),
        message: message.to_string(),
    }
}

/// A type whose BSON form is defined here rather than derived from serde.
pub trait MongoExact: Sized {
    fn to_bson(&self) -> Result<Bson, String>;
    fn from_bson(value: Bson) -> Result<Self, String>;
}

/// Postgres counts `timestamp` microseconds from 2000-01-01, and diesel truncates toward zero
/// relative to that epoch. Doing the same keeps every stored value identical to Postgres.
const POSTGRES_EPOCH: PrimitiveDateTime = PrimitiveDateTime::new(
    match Date::from_calendar_date(2000, Month::January, 1) {
        Ok(date) => date,
        Err(_) => panic!("2000-01-01 is a valid date"),
    },
    Time::MIDNIGHT,
);
/// Microseconds from 1970-01-01 to 2000-01-01.
const POSTGRES_EPOCH_UNIX_MICROS: i64 = 946_684_800_000_000;

impl MongoExact for PrimitiveDateTime {
    /// Int64 microseconds since 1970-01-01 (UTC, as Postgres `timestamp` has no zone).
    fn to_bson(&self) -> Result<Bson, String> {
        let since_postgres_epoch = i64::try_from((*self - POSTGRES_EPOCH).whole_microseconds())
            .map_err(|_| "timestamp out of range".to_owned())?;
        since_postgres_epoch
            .checked_add(POSTGRES_EPOCH_UNIX_MICROS)
            .map(Bson::Int64)
            .ok_or_else(|| "timestamp out of range".to_owned())
    }

    fn from_bson(value: Bson) -> Result<Self, String> {
        let micros = match value {
            Bson::Int64(micros) => micros,
            Bson::Int32(micros) => i64::from(micros),
            other => return Err(format!("expected Int64 microseconds, found {other:?}")),
        };
        let since_postgres_epoch = micros
            .checked_sub(POSTGRES_EPOCH_UNIX_MICROS)
            .ok_or_else(|| "timestamp out of range".to_owned())?;
        POSTGRES_EPOCH
            .checked_add(time::Duration::microseconds(since_postgres_epoch))
            .ok_or_else(|| "timestamp out of range".to_owned())
    }
}

// Types whose serde form (kept for Redis and KV) differs from the value their diesel `ToSql`
// writes. These store the Postgres value, so stored documents match the Postgres row.

/// Postgres `bytea`: the ciphertext bytes, not serde's `{"inner": [..]}`.
impl MongoExact for common_utils::encryption::Encryption {
    fn to_bson(&self) -> Result<Bson, String> {
        use hyperswitch_masking::PeekInterface;
        Ok(Bson::Binary(bson::Binary {
            subtype: bson::spec::BinarySubtype::Generic,
            bytes: self.get_inner().peek().clone(),
        }))
    }

    fn from_bson(value: Bson) -> Result<Self, String> {
        let bytes = match value {
            Bson::Binary(binary) => binary.bytes,
            // `schema::from_stored` hands `bytea` back as an array of byte values.
            Bson::Array(items) => items
                .into_iter()
                .map(|item| match item {
                    Bson::Int32(byte) => u8::try_from(byte).ok(),
                    Bson::Int64(byte) => u8::try_from(byte).ok(),
                    _ => None,
                })
                .collect::<Option<Vec<u8>>>()
                .ok_or_else(|| "expected an array of bytes".to_owned())?,
            other => return Err(format!("expected bytes, found {other:?}")),
        };
        Ok(Self::new(hyperswitch_masking::Secret::new(bytes)))
    }
}

/// Postgres `varchar`: the id itself, not serde's `{"TxnId": ..}`. Read back like diesel's
/// `FromSql`, which picks the variant from the stored string.
impl MongoExact for common_utils::types::ConnectorTransactionId {
    fn to_bson(&self) -> Result<Bson, String> {
        Ok(Bson::String(self.get_id().clone()))
    }

    fn from_bson(value: Bson) -> Result<Self, String> {
        match value {
            Bson::String(id) => Ok(Self::from(id)),
            other => Err(format!("expected a string, found {other:?}")),
        }
    }
}

impl<T: MongoExact> MongoExact for Option<T> {
    fn to_bson(&self) -> Result<Bson, String> {
        self.as_ref().map_or(Ok(Bson::Null), T::to_bson)
    }

    fn from_bson(value: Bson) -> Result<Self, String> {
        match value {
            Bson::Null => Ok(None),
            value => T::from_bson(value).map(Some),
        }
    }
}

impl<T: MongoExact> MongoExact for Vec<T> {
    fn to_bson(&self) -> Result<Bson, String> {
        self.iter()
            .map(T::to_bson)
            .collect::<Result<_, _>>()
            .map(Bson::Array)
    }

    fn from_bson(value: Bson) -> Result<Self, String> {
        match value {
            Bson::Array(values) => values.into_iter().map(T::from_bson).collect(),
            other => Err(format!("expected an array, found {other:?}")),
        }
    }
}

// The derive calls `(&&Field(&value)).mongo_encode(column)` with the concrete field type. Method
// resolution tries `ExactEncode` (on `&Field`) first and falls back to `SerdeEncode` (on `Field`)
// when the type has no `MongoExact` impl.

pub struct Field<'a, T: ?Sized>(pub &'a T);

pub trait ExactEncode {
    fn mongo_encode(&self, column: &str) -> CodecResult<Bson>;
}

impl<T: MongoExact> ExactEncode for &Field<'_, T> {
    fn mongo_encode(&self, column: &str) -> CodecResult<Bson> {
        self.0
            .to_bson()
            .map_err(|message| encode_error(column, message))
    }
}

pub trait SerdeEncode {
    fn mongo_encode(&self, column: &str) -> CodecResult<Bson>;
}

impl<T: Serialize + ?Sized> SerdeEncode for Field<'_, T> {
    fn mongo_encode(&self, column: &str) -> CodecResult<Bson> {
        let json = serde_json::to_value(self.0).map_err(|error| encode_error(column, error))?;
        // `to_bson` maps JSON objects literally; `Bson::try_from` would read keys such as
        // `$date` in merchant metadata as extended JSON and change the value.
        bson::to_bson(&json).map_err(|error| encode_error(column, error))
    }
}

pub struct Decode<T>(PhantomData<T>);

impl<T> Decode<T> {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self(PhantomData)
    }
}

pub trait ExactDecode<T> {
    fn mongo_decode(&self, value: Option<Bson>, column: &str) -> CodecResult<T>;
}

impl<T: MongoExact> ExactDecode<T> for &Decode<T> {
    fn mongo_decode(&self, value: Option<Bson>, column: &str) -> CodecResult<T> {
        T::from_bson(value.unwrap_or(Bson::Null)).map_err(|message| decode_error(column, message))
    }
}

pub trait SerdeDecode<T> {
    fn mongo_decode(&self, value: Option<Bson>, column: &str) -> CodecResult<T>;
}

impl<T: DeserializeOwned> SerdeDecode<T> for Decode<T> {
    fn mongo_decode(&self, value: Option<Bson>, column: &str) -> CodecResult<T> {
        let json = value.unwrap_or(Bson::Null).into_relaxed_extjson();
        serde_json::from_value(json).map_err(|error| decode_error(column, error))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[derive(Debug, PartialEq, Serialize, serde::Deserialize, router_derive::MongoDocument)]
    struct Row {
        id: String,
        count: i16,
        created_at: PrimitiveDateTime,
        finished_at: Option<PrimitiveDateTime>,
        metadata: Option<serde_json::Value>,
    }

    #[derive(Debug, Serialize, serde::Deserialize, router_derive::MongoDocument)]
    struct Changeset {
        count: Option<i16>,
        finished_at: Option<Option<PrimitiveDateTime>>,
        modified_at: PrimitiveDateTime,
    }

    fn at(micros_after_2000: i64, nanos: i64) -> PrimitiveDateTime {
        POSTGRES_EPOCH
            + time::Duration::microseconds(micros_after_2000)
            + time::Duration::nanoseconds(nanos)
    }

    #[test]
    fn timestamps_keep_postgres_microseconds() {
        // diesel truncates toward zero from 2000-01-01, so nanoseconds are dropped the same way
        // on both sides of that epoch.
        for (micros, nanos, expected) in [
            (1_234_567, 999, 1_234_567),
            (-1_234_567, -999, -1_234_567),
            (0, 0, 0),
        ] {
            let stored = at(micros, nanos).to_bson().unwrap();
            assert_eq!(stored, Bson::Int64(POSTGRES_EPOCH_UNIX_MICROS + expected));
            assert_eq!(
                PrimitiveDateTime::from_bson(stored).unwrap(),
                at(expected, 0)
            );
        }
    }

    #[derive(Debug, PartialEq, Serialize, serde::Deserialize, router_derive::MongoDocument)]
    struct Attempt {
        connector_transaction_id: Option<common_utils::types::ConnectorTransactionId>,
        customer_details: common_utils::encryption::Encryption,
    }

    #[test]
    fn columns_hold_the_postgres_value_not_the_serde_form() {
        let attempt = Attempt {
            connector_transaction_id: Some("pi_123".to_owned().into()),
            customer_details: common_utils::encryption::Encryption::new(
                hyperswitch_masking::Secret::new(vec![1, 2, 255]),
            ),
        };
        let mut document = attempt.to_document().unwrap();
        assert_eq!(
            document.get("connector_transaction_id"),
            Some(&Bson::String("pi_123".to_owned()))
        );
        assert!(matches!(
            document.get("customer_details"),
            Some(Bson::Binary(binary)) if binary.bytes == [1, 2, 255]
        ));
        // Read back both as stored and as `schema::from_stored` hands rows to the codec.
        assert_eq!(Attempt::from_document(document.clone()).unwrap(), attempt);
        schema::from_stored(&mut document);
        assert_eq!(Attempt::from_document(document).unwrap(), attempt);
    }

    #[test]
    fn row_round_trips() {
        let row = Row {
            id: "pay_1".to_owned(),
            count: 3,
            created_at: at(1_234_567, 0),
            finished_at: None,
            metadata: Some(serde_json::json!({ "$date": "kept as text", "a.b": 1 })),
        };
        let document = row.to_document().unwrap();
        assert_eq!(
            document.get("created_at"),
            Some(&Bson::Int64(POSTGRES_EPOCH_UNIX_MICROS + 1_234_567))
        );
        assert_eq!(document.get("finished_at"), Some(&Bson::Null));
        assert_eq!(
            document
                .get_document("metadata")
                .unwrap()
                .get_str("$date")
                .unwrap(),
            "kept as text"
        );
        assert_eq!(Row::from_document(document).unwrap(), row);
    }

    #[test]
    fn missing_column_reads_as_null() {
        let mut document = Row {
            id: "pay_1".to_owned(),
            count: 3,
            created_at: at(0, 0),
            finished_at: None,
            metadata: None,
        }
        .to_document()
        .unwrap();
        document.remove("finished_at");
        assert_eq!(Row::from_document(document).unwrap().finished_at, None);
    }

    #[test]
    fn changeset_follows_diesel_as_changeset() {
        let skip_all = Changeset {
            count: None,
            finished_at: None,
            modified_at: at(5, 0),
        }
        .to_changeset()
        .unwrap();
        assert_eq!(
            skip_all,
            bson::doc! { "modified_at": POSTGRES_EPOCH_UNIX_MICROS + 5 }
        );

        let set_null = Changeset {
            count: Some(2),
            finished_at: Some(None),
            modified_at: at(5, 0),
        }
        .to_changeset()
        .unwrap();
        assert_eq!(
            set_null,
            bson::doc! {
                "count": 2_i64,
                "finished_at": Bson::Null,
                "modified_at": POSTGRES_EPOCH_UNIX_MICROS + 5,
            }
        );
    }
}
