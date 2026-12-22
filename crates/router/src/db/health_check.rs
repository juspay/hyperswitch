#[cfg(any(feature = "postgres", feature = "mongodb"))]
use diesel_models::ConfigNew;
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use error_stack::ResultExt;
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use router_env::{instrument, logger};

use super::MockDb;
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use super::Store;
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use crate::connection;
use crate::core::{errors, errors::CustomResult};
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use crate::types::storage;

#[router_derive::track_async_interface]
#[async_trait::async_trait]
pub trait HealthCheckDbInterface {
    async fn health_check_db(&self) -> CustomResult<(), errors::HealthCheckDBError>;
}

#[cfg(any(feature = "postgres", feature = "mongodb"))]
#[async_trait::async_trait]
impl HealthCheckDbInterface for Store {
    #[instrument(skip_all)]
    async fn health_check_db(&self) -> CustomResult<(), errors::HealthCheckDBError> {
        let conn = connection::pg_connection_write(self)
            .await
            .change_context(errors::HealthCheckDBError::DBError)?;

        conn.transaction_async(move |conn| async move {
            conn.health_read().await.map_err(|err| {
                logger::error!(read_err=?err,"Error while reading element in the database");
                errors::HealthCheckDBError::DBReadError
            })?;

            logger::debug!("Database read was successful");

            let config = ConfigNew {
                key: "test_key".to_string(),
                config: "test_value".to_string(),
            };

            config.insert(conn).await.map_err(|err| {
                logger::error!(write_err=?err,"Error while writing to database");
                errors::HealthCheckDBError::DBWriteError
            })?;

            logger::debug!("Database write was successful");

            storage::Config::delete_by_key(conn, "test_key")
                .await
                .map_err(|err| {
                    logger::error!(delete_err=?err,"Error while deleting element in the database");
                    errors::HealthCheckDBError::DBDeleteError
                })?;

            logger::debug!("Database delete was successful");

            Ok::<_, errors::HealthCheckDBError>(())
        })
        .await?;

        Ok(())
    }
}

#[async_trait::async_trait]
impl HealthCheckDbInterface for MockDb {
    async fn health_check_db(&self) -> CustomResult<(), errors::HealthCheckDBError> {
        Ok(())
    }
}
