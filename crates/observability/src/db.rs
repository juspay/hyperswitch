use diesel_models::{errors::DatabaseError, DejaPgConnection, StorageResult};
use error_stack::ResultExt;

use crate::{errors, settings::Database};

pub type PgPool = bb8::Pool<async_bb8_diesel::ConnectionManager<DejaPgConnection>>;
pub type PgPooledConn<'a> =
    bb8::PooledConnection<'a, async_bb8_diesel::ConnectionManager<DejaPgConnection>>;

#[derive(Clone)]
pub struct Store {
    pub master_pool: PgPool,
}

impl Store {
    pub async fn new(database: &Database) -> errors::ObservabilityResult<Self> {
        let manager = async_bb8_diesel::ConnectionManager::<DejaPgConnection>::new(
            database.get_database_url(),
        );
        let master_pool = bb8::Pool::builder()
            .max_size(database.pool_size)
            .connection_timeout(std::time::Duration::from_secs(database.connection_timeout))
            .build(manager)
            .await
            .change_context(errors::ConfigurationError::DatabaseConnectionFailed)
            .attach_printable("Failed to create PostgreSQL connection pool")?;
        Ok(Self { master_pool })
    }

    pub async fn get_connection(&self) -> StorageResult<PgPooledConn<'_>> {
        self.master_pool
            .get()
            .await
            .change_context(DatabaseError::DatabaseConnectionError)
            .attach_printable("Failed to get database connection from pool")
    }
}
