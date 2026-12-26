use diesel_models::ConfigNew;
use error_stack::ResultExt;
use router_env::{instrument, logger};

use super::{MockDb, Store};
use crate::{
    connection,
    core::errors::{self, CustomResult},
    types::storage,
};

#[router_derive::track_async_interface]
#[async_trait::async_trait]
pub trait HealthCheckDbInterface {
    async fn health_check_db(&self) -> CustomResult<(), errors::HealthCheckDBError>;
}

#[async_trait::async_trait]
impl HealthCheckDbInterface for Store {
    #[instrument(skip_all)]
    async fn health_check_db(&self) -> CustomResult<(), errors::HealthCheckDBError> {
        let conn = connection::pg_connection_write(self)
            .await
            .change_context(errors::HealthCheckDBError::DBError)?;

        // PostgreSQL makes a second check wait while the first holds the row. MongoDB aborts it,
        // so there each check writes a row of its own.
        #[cfg(feature = "mongo")]
        let test_key = common_utils::generate_id_with_default_len("test_key");
        #[cfg(not(feature = "mongo"))]
        let test_key = "test_key".to_string();

        conn.transaction_async(move |conn| async move {
            let query = diesel::select(diesel::dsl::sql::<diesel::sql_types::Integer>("1 + 1"));
            let _x: i32 = conn
                .track_get_result::<(), _, i32>(
                    diesel_models::query::generics::db_metrics::DatabaseOperation::FindOne,
                    query,
                )
                .await
                .map_err(|err| {
                    logger::error!(read_err=?err,"Error while reading element in the database");
                    errors::HealthCheckDBError::DBReadError
                })?;

            logger::debug!("Database read was successful");

            let config = ConfigNew {
                key: test_key.clone(),
                config: "test_value".to_string(),
            };

            config.insert(conn).await.map_err(|err| {
                logger::error!(write_err=?err,"Error while writing to database");
                errors::HealthCheckDBError::DBWriteError
            })?;

            logger::debug!("Database write was successful");

            storage::Config::delete_by_key(conn, &test_key)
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
