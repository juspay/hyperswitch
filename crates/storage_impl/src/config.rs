use common_utils::DbConnectionParams;
use hyperswitch_domain_models::master_key::MasterKeyInterface;
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use hyperswitch_masking::PeekInterface;
use hyperswitch_masking::Secret;

#[cfg(feature = "postgres")]
use crate::kv_router_store;
use crate::MockDb;
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use crate::{DatabaseStore, RouterStore};

#[derive(Debug, Clone, serde::Deserialize)]
pub struct Database {
    pub username: String,
    pub password: Secret<String>,
    pub host: String,
    pub port: u16,
    pub dbname: String,
    #[serde(alias = "pool_size")]
    pub max_pool_size: u32,
    pub connection_timeout: u64,
    pub queue_strategy: QueueStrategy,
    #[serde(alias = "min_idle", default = "default_min_idle_pool_size")]
    pub min_idle_pool_size: u32,
    #[serde(default = "default_max_lifetime")]
    pub max_lifetime: u64,
    #[serde(default = "default_idle_timeout")]
    pub idle_timeout: u64,
    #[serde(default = "default_keepalives_idle")]
    pub keepalives_idle: u64,
    #[serde(default = "default_keepalives_interval")]
    pub keepalives_interval: u64,
    #[serde(default = "default_keepalives_count")]
    pub keepalives_count: u32,
    #[serde(default = "default_tcp_user_timeout_ms")]
    pub tcp_user_timeout_ms: u64,
    /// When set, this pool's queries run on MongoDB instead of Postgres.
    #[cfg(feature = "mongodb")]
    #[serde(default)]
    pub mongodb: Option<MongoDatabase>,
}

/// A MongoDB database, which must be a replica set member for transactions.
#[cfg(feature = "mongodb")]
#[derive(Debug, Clone, serde::Deserialize)]
pub struct MongoDatabase {
    /// Connection string, such as `mongodb://host:27017/?replicaSet=rs0`.
    pub url: Secret<String>,
    /// Database name for the default schema; a tenant on another schema uses `<name>_<schema>`.
    pub database: String,
}

const fn default_min_idle_pool_size() -> u32 {
    2
}

const fn default_max_lifetime() -> u64 {
    1800
}

const fn default_idle_timeout() -> u64 {
    300
}

const fn default_keepalives_idle() -> u64 {
    common_utils::DEFAULT_DB_KEEPALIVES_IDLE_SECS
}

const fn default_keepalives_interval() -> u64 {
    common_utils::DEFAULT_DB_KEEPALIVES_INTERVAL_SECS
}

const fn default_keepalives_count() -> u32 {
    common_utils::DEFAULT_DB_KEEPALIVES_COUNT
}

const fn default_tcp_user_timeout_ms() -> u64 {
    common_utils::DEFAULT_DB_TCP_USER_TIMEOUT_MS
}

impl DbConnectionParams for Database {
    fn get_username(&self) -> &str {
        &self.username
    }
    fn get_password(&self) -> Secret<String> {
        self.password.clone()
    }
    fn get_host(&self) -> &str {
        &self.host
    }
    fn get_port(&self) -> u16 {
        self.port
    }
    fn get_dbname(&self) -> &str {
        &self.dbname
    }
    fn get_pool_keepalives_idle(&self) -> u64 {
        self.keepalives_idle
    }
    fn get_pool_keepalives_interval(&self) -> u64 {
        self.keepalives_interval
    }
    fn get_pool_keepalives_count(&self) -> u32 {
        self.keepalives_count
    }
    fn get_pool_tcp_user_timeout_ms(&self) -> u64 {
        self.tcp_user_timeout_ms
    }
}

#[derive(Debug, serde::Deserialize, Clone, Copy, Default)]
#[serde(rename_all = "PascalCase")]
pub enum QueueStrategy {
    #[default]
    Fifo,
    Lifo,
}

#[cfg(feature = "postgres")]
impl From<QueueStrategy> for bb8::QueueStrategy {
    fn from(value: QueueStrategy) -> Self {
        match value {
            QueueStrategy::Fifo => Self::Fifo,
            QueueStrategy::Lifo => Self::Lifo,
        }
    }
}

impl Default for Database {
    fn default() -> Self {
        Self {
            username: String::new(),
            password: Secret::<String>::default(),
            host: "localhost".into(),
            port: 5432,
            dbname: String::new(),
            max_pool_size: 5,
            connection_timeout: 10,
            queue_strategy: QueueStrategy::default(),
            min_idle_pool_size: default_min_idle_pool_size(),
            max_lifetime: default_max_lifetime(),
            idle_timeout: default_idle_timeout(),
            keepalives_idle: default_keepalives_idle(),
            keepalives_interval: default_keepalives_interval(),
            keepalives_count: default_keepalives_count(),
            tcp_user_timeout_ms: default_tcp_user_timeout_ms(),
            #[cfg(feature = "mongodb")]
            mongodb: None,
        }
    }
}

#[cfg(feature = "postgres")]
impl<T: DatabaseStore> MasterKeyInterface for kv_router_store::KVRouterStore<T> {
    fn get_master_key(&self) -> &[u8] {
        self.master_key().peek()
    }
}

#[cfg(any(feature = "postgres", feature = "mongodb"))]
impl<T: DatabaseStore> MasterKeyInterface for RouterStore<T> {
    fn get_master_key(&self) -> &[u8] {
        self.master_key().peek()
    }
}

/// Default dummy key for MockDb
impl MasterKeyInterface for MockDb {
    fn get_master_key(&self) -> &[u8] {
        self.master_key()
    }
}
