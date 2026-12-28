pub mod cache;
pub mod kv_store;
pub mod pub_sub;

use std::sync::{atomic, Arc};

use common_utils::external_service::{ExternalServiceEventEmitter, NoOpEventEmitter};
use router_env::logger;

#[derive(Clone)]
pub struct RedisStore {
    redis_conn: Arc<redis_interface::RedisConnectionPool>,
}

impl std::fmt::Debug for RedisStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CacheStore")
            .field("redis_conn", &"Redis conn doesn't implement debug")
            .finish()
    }
}

impl RedisStore {
    pub async fn new_without_event_emitter(
        conf: &redis_interface::RedisSettings,
    ) -> error_stack::Result<Self, redis_interface::errors::RedisError> {
        Self::new(conf, Arc::new(NoOpEventEmitter)).await
    }

    pub async fn new(
        conf: &redis_interface::RedisSettings,
        event_emitter: Arc<dyn ExternalServiceEventEmitter>,
    ) -> error_stack::Result<Self, redis_interface::errors::RedisError> {
        Ok(Self {
            redis_conn: Arc::new(
                redis_interface::RedisConnectionPool::new(conf, event_emitter).await?,
            ),
        })
    }

    /// Spawns the redis connection watchdog as a critical supervised task: it is the
    /// only thing that turns "redis is down" into a process shutdown, so its own death
    /// (today a silent loss of that safety net) must also stop the process.
    ///
    /// TODO: the `callback` oneshot is now belt-and-braces. `on_error` sends on it and
    /// then returns, so the critical task's exit already escalates to the same shutdown
    /// through the registry; the oneshot is kept as the battle-tested fallback until
    /// supervision has soaked in production, after which the sender can be removed from
    /// this chain (`AppState::new` → `get_cache_store` → here → `on_error`) along with
    /// `receiver_for_error` and `TaskId::RedisErrorReceiver`.
    pub async fn set_error_callback(
        &self,
        callback: tokio::sync::oneshot::Sender<()>,
        task_registry: &common_utils::tasks::TaskRegistry,
    ) {
        let redis_clone = self.redis_conn.clone();
        if let Err(error) = task_registry
            .spawn_critical(
                common_utils::tasks::TaskId::RedisErrorWatchdog,
                async move {
                    redis_clone.on_error(callback).await;
                },
            )
            .await
        {
            logger::error!(?error, "Failed to register the redis error watchdog");
        }
    }

    pub fn get_redis_pool(
        &self,
    ) -> error_stack::Result<
        Arc<redis_interface::RedisConnectionPool>,
        redis_interface::errors::RedisError,
    > {
        if self
            .redis_conn
            .is_redis_available
            .load(atomic::Ordering::SeqCst)
        {
            Ok(self.redis_conn.clone())
        } else {
            Err(redis_interface::errors::RedisError::RedisConnectionError.into())
        }
    }

    /// The key prefix this store's keys are namespaced by.
    ///
    /// Deliberately not routed through [`Self::get_redis_pool`]: the prefix is a plain
    /// string that is known whether or not redis is reachable, and callers need it on paths
    /// that must not fail when redis is down.
    pub fn key_prefix(&self) -> &str {
        &self.redis_conn.key_prefix
    }

    pub fn clone_pool_with_prefix(&self, key_prefix: &str) -> Self {
        Self {
            redis_conn: Arc::new(redis_interface::RedisConnectionPool::clone(
                &self.redis_conn,
                key_prefix,
            )),
        }
    }
}
