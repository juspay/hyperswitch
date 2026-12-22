use common_utils::errors;
#[cfg(feature = "postgres")]
use error_stack::ResultExt;

#[cfg(feature = "postgres")]
use crate::metrics;
use crate::{
    database::{pool_metrics, store::DatabaseConnectionWithContext},
    errors::StorageError,
    DatabaseStore, RequestContext,
};

pub async fn pg_connection_read<'a, T: DatabaseStore + RequestContext>(
    store: &'a T,
) -> errors::CustomResult<DatabaseConnectionWithContext<'a>, StorageError> {
    // If only OLAP is enabled, get the replica pool.
    #[cfg(all(feature = "olap", not(feature = "oltp")))]
    #[cfg_attr(not(feature = "postgres"), allow(unused_variables))]
    let (pool, db_pool_label) = (store.get_replica_pool(), pool_metrics::DbPool::Replica);

    // If either one of these is true, get the master pool:
    //  1. Only OLTP is enabled.
    //  2. Both OLAP and OLTP are enabled.
    //  3. Both OLAP and OLTP are disabled.
    #[cfg(any(
        all(not(feature = "olap"), feature = "oltp"),
        all(feature = "olap", feature = "oltp"),
        all(not(feature = "olap"), not(feature = "oltp"))
    ))]
    #[cfg_attr(not(feature = "postgres"), allow(unused_variables))]
    let (pool, db_pool_label) = (store.get_master_pool(), pool_metrics::DbPool::Master);

    #[cfg(feature = "mongodb")]
    if let Some(connection) = pool.mongo_connection(store.request_id(), store.read_ledger()) {
        return Ok(connection);
    }

    #[cfg(feature = "postgres")]
    {
        let tenant_id = pool.tenant_id.get_string_repr();
        #[cfg_attr(not(feature = "deja"), allow(unused_mut))]
        let mut connection = metrics::record_db_connection_acquire_duration(
            pool.pg_pool.get(),
            db_pool_label,
            tenant_id,
        )
        .await
        .change_context(StorageError::DatabaseConnectionError)?;

        #[cfg(feature = "deja")]
        crate::utils::deja_route_replay_schema(&mut connection, store).await;

        Ok(DatabaseConnectionWithContext::new(
            connection,
            store.request_id().map(str::to_owned),
            pool.event_emitter.clone(),
            store.read_ledger().cloned(),
        ))
    }
    #[cfg(not(feature = "postgres"))]
    Err(error_stack::report!(StorageError::DatabaseConnectionError)
        .attach_printable("this build has no Postgres and the pool has no MongoDB database"))
}

pub async fn pg_connection_write<'a, T: DatabaseStore + RequestContext>(
    store: &'a T,
) -> errors::CustomResult<DatabaseConnectionWithContext<'a>, StorageError> {
    // Since all writes should happen to master DB only choose master DB.
    let pool = store.get_master_pool();

    #[cfg(feature = "mongodb")]
    if let Some(connection) = pool.mongo_connection(store.request_id(), store.read_ledger()) {
        return Ok(connection);
    }

    #[cfg(feature = "postgres")]
    {
        let tenant_id = pool.tenant_id.get_string_repr();
        #[cfg_attr(not(feature = "deja"), allow(unused_mut))]
        let mut connection = metrics::record_db_connection_acquire_duration(
            pool.pg_pool.get(),
            pool_metrics::DbPool::Master,
            tenant_id,
        )
        .await
        .change_context(StorageError::DatabaseConnectionError)?;

        #[cfg(feature = "deja")]
        crate::utils::deja_route_replay_schema(&mut connection, store).await;

        Ok(DatabaseConnectionWithContext::new(
            connection,
            store.request_id().map(str::to_owned),
            pool.event_emitter.clone(),
            store.read_ledger().cloned(),
        ))
    }
    #[cfg(not(feature = "postgres"))]
    Err(error_stack::report!(StorageError::DatabaseConnectionError)
        .attach_printable("this build has no Postgres and the pool has no MongoDB database"))
}
