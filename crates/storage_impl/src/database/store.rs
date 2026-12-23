use std::sync::Arc;
#[cfg(feature = "postgres")]
use std::{future::Future, pin::Pin};

#[cfg(feature = "postgres")]
use async_bb8_diesel::{AsyncConnection, ConnectionError};
#[cfg(feature = "postgres")]
use bb8::CustomizeConnection;
use common_utils::{
    external_service::ExternalServiceEventEmitter,
    id_type,
    request_context::RequestContext,
    types::{keymanager, TenantConfig},
};
#[cfg(feature = "postgres")]
use common_utils::{external_service::NoOpEventEmitter, DbConnectionParams};
pub use diesel_models::DatabaseConnectionWithContext;
#[cfg(feature = "postgres")]
use diesel_models::{DejaPgConnection, RawPgConnection};
use error_stack::ResultExt;

#[cfg(feature = "postgres")]
use crate::metrics;
use crate::{
    config::Database,
    errors::{StorageError, StorageResult},
};

#[cfg(feature = "postgres")]
pub type RawPgPool = bb8::Pool<async_bb8_diesel::ConnectionManager<DejaPgConnection>>;

#[derive(Debug, Clone)]
pub struct PgPool {
    #[cfg(feature = "postgres")]
    pub pg_pool: RawPgPool,
    pub event_emitter: Arc<dyn ExternalServiceEventEmitter>,
    pub tenant_id: id_type::TenantId,
    #[cfg(feature = "postgres")]
    pub pool_metrics: super::pool_metrics::PgPoolMetrics,
    /// Set when this pool's queries run on MongoDB.
    #[cfg(feature = "mongodb")]
    pub mongo: Option<diesel_models::mongo::mongodb::Database>,
}

impl PgPool {
    /// A MongoDB connection, when this pool runs on MongoDB. The driver pools connections
    /// itself, so this neither waits nor fails.
    #[cfg(feature = "mongodb")]
    pub fn mongo_connection(
        &self,
        request_id: Option<&str>,
        read_ledger: Option<&Arc<common_utils::read_ledger::ReadLedger>>,
    ) -> Option<DatabaseConnectionWithContext<'static>> {
        self.mongo.as_ref().map(|database| {
            DatabaseConnectionWithContext::new_mongo(
                diesel_models::mongo::MongoConnection::new(database.clone()),
                request_id.map(str::to_owned),
                self.event_emitter.clone(),
                read_ledger.cloned(),
            )
        })
    }

    #[cfg(feature = "postgres")]
    pub fn new(
        pg_pool: RawPgPool,
        event_emitter: Arc<dyn ExternalServiceEventEmitter>,
        tenant_id: id_type::TenantId,
        pool_metrics: super::pool_metrics::PgPoolMetrics,
    ) -> Self {
        Self {
            pg_pool,
            event_emitter,
            tenant_id,
            pool_metrics,
            #[cfg(feature = "mongodb")]
            mongo: None,
        }
    }

    #[cfg(feature = "postgres")]
    pub fn new_without_event_emitter(
        pool: RawPgPool,
        tenant_id: id_type::TenantId,
        pool_metrics: super::pool_metrics::PgPoolMetrics,
    ) -> Self {
        Self::new(pool, Arc::new(NoOpEventEmitter), tenant_id, pool_metrics)
    }
}

/// Shared database-pool ownership.
///
/// Request-scoped wrappers such as `RouterStore` and `KVRouterStore` implement
/// `RequestContext` separately. Connection helpers require that context when leasing
/// a connection, while pool-only stores can implement this trait without it.
#[async_trait::async_trait]
pub trait DatabaseStore: Clone + Send + Sync {
    type Config: Send;
    async fn new(
        config: Self::Config,
        tenant_config: &dyn TenantConfig,
        test_transaction: bool,
        key_manager_state: Option<keymanager::KeyManagerState>,
        event_emitter: Arc<dyn ExternalServiceEventEmitter>,
    ) -> StorageResult<Self>;
    fn get_master_pool(&self) -> &PgPool;
    fn get_replica_pool(&self) -> &PgPool;
    fn get_accounts_master_pool(&self) -> &PgPool;
    fn get_accounts_replica_pool(&self) -> &PgPool;

    /// Lease an accounts read connection with request and read-ledger context.
    async fn pg_accounts_connection_read(&self) -> StorageResult<DatabaseConnectionWithContext<'_>>
    where
        Self: RequestContext,
    {
        // If only OLAP is enabled, get the replica pool.
        #[cfg(all(feature = "olap", not(feature = "oltp")))]
        #[cfg_attr(not(feature = "postgres"), allow(unused_variables))]
        let (pool, db_pool_label) = (
            self.get_accounts_replica_pool(),
            super::pool_metrics::DbPool::AccountsReplica,
        );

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
        let (pool, db_pool_label) = (
            self.get_accounts_master_pool(),
            super::pool_metrics::DbPool::AccountsMaster,
        );

        #[cfg(feature = "mongodb")]
        if let Some(connection) = pool.mongo_connection(self.request_id(), self.read_ledger()) {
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
            crate::utils::deja_route_replay_schema(&mut connection, self).await;

            Ok(DatabaseConnectionWithContext::new(
                connection,
                self.request_id().map(str::to_owned),
                pool.event_emitter.clone(),
                self.read_ledger().cloned(),
            ))
        }
        #[cfg(not(feature = "postgres"))]
        Err(error_stack::report!(StorageError::DatabaseConnectionError)
            .attach_printable("this build has no Postgres and the pool has no MongoDB database"))
    }

    /// Lease an accounts-master write connection with request and read-ledger context.
    async fn pg_accounts_connection_write(&self) -> StorageResult<DatabaseConnectionWithContext<'_>>
    where
        Self: RequestContext,
    {
        let pool = self.get_accounts_master_pool();

        #[cfg(feature = "mongodb")]
        if let Some(connection) = pool.mongo_connection(self.request_id(), self.read_ledger()) {
            return Ok(connection);
        }

        #[cfg(feature = "postgres")]
        {
            let tenant_id = pool.tenant_id.get_string_repr();
            #[cfg_attr(not(feature = "deja"), allow(unused_mut))]
            let mut connection = metrics::record_db_connection_acquire_duration(
                pool.pg_pool.get(),
                super::pool_metrics::DbPool::AccountsMaster,
                tenant_id,
            )
            .await
            .change_context(StorageError::DatabaseConnectionError)?;

            #[cfg(feature = "deja")]
            crate::utils::deja_route_replay_schema(&mut connection, self).await;

            Ok(DatabaseConnectionWithContext::new(
                connection,
                self.request_id().map(str::to_owned),
                pool.event_emitter.clone(),
                self.read_ledger().cloned(),
            ))
        }
        #[cfg(not(feature = "postgres"))]
        Err(error_stack::report!(StorageError::DatabaseConnectionError)
            .attach_printable("this build has no Postgres and the pool has no MongoDB database"))
    }

    /// Request correlation used by deja replay to route database connections to
    /// the active replay schema. Stores without request identity return `None`.
    #[cfg(feature = "deja")]
    fn get_request_id(&self) -> Option<String> {
        None
    }
}

#[derive(Debug, Clone)]
pub struct Store {
    pub master_pool: PgPool,
    pub accounts_pool: PgPool,
}

#[async_trait::async_trait]
impl DatabaseStore for Store {
    /// (master config, accounts config)
    type Config = (Database, Database);
    async fn new(
        config: (Database, Database),
        tenant_config: &dyn TenantConfig,
        test_transaction: bool,
        _key_manager_state: Option<keymanager::KeyManagerState>,
        event_emitter: Arc<dyn ExternalServiceEventEmitter>,
    ) -> StorageResult<Self> {
        let (master_config, accounts_config) = config;
        Ok(Self {
            master_pool: diesel_make_pg_pool(
                &master_config,
                tenant_config.get_schema(),
                test_transaction,
                Arc::clone(&event_emitter),
                super::pool_metrics::DbPool::Master,
                tenant_config.get_tenant_id(),
            )
            .await?,
            accounts_pool: diesel_make_pg_pool(
                &accounts_config,
                tenant_config.get_accounts_schema(),
                test_transaction,
                event_emitter,
                super::pool_metrics::DbPool::AccountsMaster,
                tenant_config.get_tenant_id(),
            )
            .await?,
        })
    }

    fn get_master_pool(&self) -> &PgPool {
        &self.master_pool
    }

    fn get_replica_pool(&self) -> &PgPool {
        &self.master_pool
    }

    fn get_accounts_master_pool(&self) -> &PgPool {
        &self.accounts_pool
    }

    fn get_accounts_replica_pool(&self) -> &PgPool {
        &self.accounts_pool
    }
}

#[derive(Debug, Clone)]
pub struct ReplicaStore {
    pub master_pool: PgPool,
    pub replica_pool: PgPool,
    pub accounts_master_pool: PgPool,
    pub accounts_replica_pool: PgPool,
}

#[async_trait::async_trait]
impl DatabaseStore for ReplicaStore {
    /// (master config, replica config, accounts master config, accounts replica config)
    type Config = (Database, Database, Database, Database);
    async fn new(
        config: (Database, Database, Database, Database),
        tenant_config: &dyn TenantConfig,
        test_transaction: bool,
        _key_manager_state: Option<keymanager::KeyManagerState>,
        event_emitter: Arc<dyn ExternalServiceEventEmitter>,
    ) -> StorageResult<Self> {
        let (master_config, replica_config, accounts_master_config, accounts_replica_config) =
            config;
        let master_pool = diesel_make_pg_pool(
            &master_config,
            tenant_config.get_schema(),
            test_transaction,
            Arc::clone(&event_emitter),
            super::pool_metrics::DbPool::Master,
            tenant_config.get_tenant_id(),
        )
        .await
        .attach_printable("failed to create master pool")?;
        let accounts_master_pool = diesel_make_pg_pool(
            &accounts_master_config,
            tenant_config.get_accounts_schema(),
            test_transaction,
            Arc::clone(&event_emitter),
            super::pool_metrics::DbPool::AccountsMaster,
            tenant_config.get_tenant_id(),
        )
        .await
        .attach_printable("failed to create accounts master pool")?;
        let replica_pool = diesel_make_pg_pool(
            &replica_config,
            tenant_config.get_schema(),
            test_transaction,
            Arc::clone(&event_emitter),
            super::pool_metrics::DbPool::Replica,
            tenant_config.get_tenant_id(),
        )
        .await
        .attach_printable("failed to create replica pool")?;

        let accounts_replica_pool = diesel_make_pg_pool(
            &accounts_replica_config,
            tenant_config.get_accounts_schema(),
            test_transaction,
            event_emitter,
            super::pool_metrics::DbPool::AccountsReplica,
            tenant_config.get_tenant_id(),
        )
        .await
        .attach_printable("failed to create accounts pool")?;
        Ok(Self {
            master_pool,
            replica_pool,
            accounts_master_pool,
            accounts_replica_pool,
        })
    }

    fn get_master_pool(&self) -> &PgPool {
        &self.master_pool
    }

    fn get_replica_pool(&self) -> &PgPool {
        &self.replica_pool
    }

    fn get_accounts_master_pool(&self) -> &PgPool {
        &self.accounts_master_pool
    }

    fn get_accounts_replica_pool(&self) -> &PgPool {
        &self.accounts_replica_pool
    }
}

/// Connects to the configured MongoDB database and brings it to the runtime schema.
#[cfg(feature = "mongodb")]
async fn make_mongo_database(
    database: &Database,
    config: &crate::config::MongoDatabase,
    schema: &str,
) -> StorageResult<diesel_models::mongo::mongodb::Database> {
    use diesel_models::mongo::mongodb::{
        options::{Acknowledgment, ClientOptions, ReadConcern, WriteConcern},
        Client,
    };
    use hyperswitch_masking::PeekInterface;

    let mut options = ClientOptions::parse(config.url.peek())
        .await
        .change_context(StorageError::InitializationError)
        .attach_printable("Invalid MongoDB connection string")?;
    // A write is acknowledged once a majority has journaled it, so a failover loses nothing,
    // and reads see only majority-committed data.
    options.write_concern = Some(
        WriteConcern::builder()
            .w(Acknowledgment::Majority)
            .journal(true)
            .build(),
    );
    options.read_concern = Some(ReadConcern::majority());
    // Retry writes unless the URL turns it off: Amazon DocumentDB needs `retryWrites=false`.
    options.retry_writes.get_or_insert(true);
    // Close pooled connections idle for 4 minutes, unless the URL sets `maxIdleTimeMS`. Proxies on
    // the way (the Istio sidecar, AWS load balancers at 350 s) drop idle connections silently, and
    // without retryable writes the first write on such a connection fails with a broken pipe.
    options
        .max_idle_time
        .get_or_insert(std::time::Duration::from_secs(240));
    // The pool size the Postgres pool takes from this database's config, unless the URL sets
    // `maxPoolSize` or `minPoolSize`. The driver's own default allows only 10 connections.
    options.max_pool_size.get_or_insert(database.max_pool_size);
    options
        .min_pool_size
        .get_or_insert(database.min_idle_pool_size);
    let client = Client::with_options(options)
        .change_context(StorageError::InitializationError)
        .attach_printable("Failed to create MongoDB client")?;
    let name = if schema == "public" {
        config.database.clone()
    } else {
        format!("{}_{schema}", config.database)
    };
    let database = client.database(&name);
    diesel_models::mongo::bootstrap::bootstrap(&database)
        .await
        .change_context(StorageError::InitializationError)
        .attach_printable_lazy(|| format!("Failed to bootstrap MongoDB database {name}"))?;
    Ok(database)
}

pub async fn diesel_make_pg_pool(
    database: &Database,
    schema: &str,
    test_transaction: bool,
    event_emitter: Arc<dyn ExternalServiceEventEmitter>,
    db_pool: super::pool_metrics::DbPool,
    tenant_id: &id_type::TenantId,
) -> StorageResult<PgPool> {
    #[cfg(not(feature = "postgres"))]
    {
        let _ = (test_transaction, db_pool);
        let mongodb = database
            .mongodb
            .as_ref()
            .ok_or(StorageError::InitializationError)
            .attach_printable(
                "this build has no Postgres: the database config needs a `mongodb` section",
            )?;
        Ok(PgPool {
            event_emitter,
            tenant_id: tenant_id.clone(),
            mongo: Some(make_mongo_database(database, mongodb, schema).await?),
        })
    }
    #[cfg(feature = "postgres")]
    {
        let database_url = database.get_database_url(schema);
        let manager = async_bb8_diesel::ConnectionManager::<DejaPgConnection>::new(database_url);
        let mut pool = bb8::Pool::builder()
            .max_size(database.max_pool_size)
            .min_idle(Some(database.min_idle_pool_size))
            .queue_strategy(database.queue_strategy.into())
            .connection_timeout(std::time::Duration::from_secs(database.connection_timeout))
            .max_lifetime(std::time::Duration::from_secs(database.max_lifetime))
            .idle_timeout(std::time::Duration::from_secs(database.idle_timeout));

        if test_transaction {
            pool = pool.connection_customizer(Box::new(TestTransaction));
        }

        #[cfg(feature = "mongodb")]
        if let Some(mongodb) = &database.mongodb {
            let mongo = make_mongo_database(database, mongodb, schema).await?;
            // Never used: every connection of this pool comes from MongoDB.
            let raw_pool = pool.build_unchecked(manager);
            let pool_metrics =
                super::pool_metrics::PgPoolMetrics::new(raw_pool.clone(), db_pool, tenant_id);
            let mut pool = PgPool::new(raw_pool, event_emitter, tenant_id.clone(), pool_metrics);
            pool.mongo = Some(mongo);
            return Ok(pool);
        }

        let raw_pool = pool
            .build(manager)
            .await
            .change_context(StorageError::InitializationError)
            .attach_printable("Failed to create PostgreSQL connection pool")?;

        // Register row identity (primary-key columns) with deja from this
        // database's own catalog. Idempotent; on failure identity stays
        // unregistered, making recorded row keys absent rather than wrong.
        #[cfg(feature = "deja")]
        if !deja::runtime_mode_is_disabled() {
            use async_bb8_diesel::AsyncConnection;
            use diesel::RunQueryDsl;
            if let Ok(connection) = raw_pool.get().await {
                let rows = connection
                    .run(|conn| {
                        diesel::sql_query(deja::TABLE_IDENTITY_SQL)
                            .load::<deja::db::TableIdentityRow>(conn)
                            .map(|rows| {
                                rows.into_iter()
                                    .map(|row| (row.table_name, row.column_name))
                                    .collect::<Vec<(String, String)>>()
                            })
                    })
                    .await;
                match rows {
                    Ok(rows) => deja::db::register_table_identity_rows(rows),
                    Err(error) => {
                        router_env::logger::warn!(
                        ?error,
                        "deja: could not read row identity from the schema; recorded row keys will fall back to query fingerprints"
                    );
                    }
                }
            }
        }

        let pool_metrics =
            super::pool_metrics::PgPoolMetrics::new(raw_pool.clone(), db_pool, tenant_id);

        Ok(PgPool::new(
            raw_pool,
            event_emitter,
            tenant_id.clone(),
            pool_metrics,
        ))
    }
}

#[cfg(feature = "postgres")]
#[derive(Debug)]
struct TestTransaction;

#[cfg(feature = "postgres")]
impl CustomizeConnection<RawPgConnection, ConnectionError> for TestTransaction {
    #[allow(clippy::unwrap_used)]
    fn on_acquire<'a>(
        &'a self,
        conn: &'a mut RawPgConnection,
    ) -> Pin<Box<dyn Future<Output = Result<(), ConnectionError>> + Send + 'a>> {
        Box::pin(async move {
            use diesel::Connection;

            conn.run(|conn| {
                conn.begin_test_transaction().unwrap();
                Ok(())
            })
            .await
        })
    }
}
