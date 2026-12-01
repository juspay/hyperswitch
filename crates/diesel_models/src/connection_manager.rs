//! bb8 connection managers for Postgres read and write pools. A write pool
//! verifies every leased connection is on a primary via `pg_is_in_recovery()`, so
//! a connection pinned to a standby after an Aurora failover is discarded and
//! reconnected. `PgConnectionManager` is a thin enum so every pool stays one type.

use async_bb8_diesel::{AsyncConnection, Connection, ConnectionError, ConnectionManager};
use bb8::ManageConnection;
use diesel::{result::Error as DieselError, select, RunQueryDsl};

use crate::DejaPgConnection;

const STANDBY_CONNECTION_MESSAGE: &str =
    "pg_is_in_recovery() = true: connection is on a standby/reader";

// `pg_is_in_recovery()`: `true` on a standby/reader, `false` on the primary.
diesel::define_sql_function! {
    fn pg_is_in_recovery() -> diesel::sql_types::Bool;
}

/// Errors if `conn` is on a standby/reader, so bb8 discards and reconnects it.
async fn ensure_primary(conn: &Connection<DejaPgConnection>) -> Result<(), ConnectionError> {
    conn.run(|connection| select(pg_is_in_recovery()).get_result::<bool>(connection))
        .await
        .map_err(ConnectionError::Query)
        .and_then(|in_recovery| {
            if in_recovery {
                router_env::logger::warn!(
                    "{STANDBY_CONNECTION_MESSAGE}; discarding connection so bb8 reconnects to the primary"
                );
                Err(ConnectionError::Query(DieselError::QueryBuilderError(
                    STANDBY_CONNECTION_MESSAGE.into(),
                )))
            } else {
                Ok(())
            }
        })
}

/// Connection manager for a read pool.
pub struct PgConnectionReaderManager {
    inner: ConnectionManager<DejaPgConnection>,
}

impl PgConnectionReaderManager {
    pub fn new(database_url: impl Into<String>) -> Self {
        Self {
            inner: ConnectionManager::new(database_url),
        }
    }
}

impl ManageConnection for PgConnectionReaderManager {
    type Connection = Connection<DejaPgConnection>;
    type Error = ConnectionError;

    async fn connect(&self) -> Result<Self::Connection, Self::Error> {
        self.inner.connect().await
    }

    async fn is_valid(&self, conn: &mut Self::Connection) -> Result<(), Self::Error> {
        self.inner.is_valid(conn).await
    }

    fn has_broken(&self, conn: &mut Self::Connection) -> bool {
        self.inner.has_broken(conn)
    }
}

/// Connection manager for a write pool: verifies every leased connection is on a
/// primary (writer).
pub struct PgConnectionWriterManager {
    inner: ConnectionManager<DejaPgConnection>,
}

impl PgConnectionWriterManager {
    pub fn new(database_url: impl Into<String>) -> Self {
        Self {
            inner: ConnectionManager::new(database_url),
        }
    }
}

impl ManageConnection for PgConnectionWriterManager {
    type Connection = Connection<DejaPgConnection>;
    type Error = ConnectionError;

    async fn connect(&self) -> Result<Self::Connection, Self::Error> {
        match self.inner.connect().await {
            Ok(conn) => ensure_primary(&conn).await.map(|()| conn),
            Err(error) => Err(error),
        }
    }

    // Runs on every checkout; `pg_is_in_recovery()` also covers the liveness check.
    async fn is_valid(&self, conn: &mut Self::Connection) -> Result<(), Self::Error> {
        ensure_primary(conn).await
    }

    fn has_broken(&self, conn: &mut Self::Connection) -> bool {
        self.inner.has_broken(conn)
    }
}

/// The single manager type every pool uses, dispatching to a read or write manager.
pub enum PgConnectionManager {
    Reader(PgConnectionReaderManager),
    Writer(PgConnectionWriterManager),
}

impl PgConnectionManager {
    pub fn reader(database_url: String) -> Self {
        router_env::logger::info!("setting up a read pool connection manager");
        Self::Reader(PgConnectionReaderManager::new(database_url))
    }

    pub fn writer(database_url: String) -> Self {
        router_env::logger::info!("setting up a write pool connection manager");
        Self::Writer(PgConnectionWriterManager::new(database_url))
    }
}

impl ManageConnection for PgConnectionManager {
    type Connection = Connection<DejaPgConnection>;
    type Error = ConnectionError;

    async fn connect(&self) -> Result<Self::Connection, Self::Error> {
        match self {
            Self::Reader(manager) => manager.connect().await,
            Self::Writer(manager) => manager.connect().await,
        }
    }

    async fn is_valid(&self, conn: &mut Self::Connection) -> Result<(), Self::Error> {
        match self {
            Self::Reader(manager) => manager.is_valid(conn).await,
            Self::Writer(manager) => manager.is_valid(conn).await,
        }
    }

    fn has_broken(&self, conn: &mut Self::Connection) -> bool {
        match self {
            Self::Reader(manager) => manager.has_broken(conn),
            Self::Writer(manager) => manager.has_broken(conn),
        }
    }
}
