pub mod api;
pub mod authentication;
pub mod authorization;
pub mod connector_integration_interface;
#[cfg(feature = "email")]
pub mod email;
pub mod encryption;
#[cfg(feature = "olap")]
pub mod jwt;
pub mod kafka;
pub mod logger;
pub mod pm_auth;

pub mod card_testing_guard;
#[cfg(feature = "olap")]
pub mod oidc_provider;
#[cfg(feature = "olap")]
pub mod openidconnect;

use std::sync::Arc;

#[cfg(any(feature = "postgres", feature = "mongodb"))]
use common_utils::{types::keymanager, types::TenantConfig};
use error_stack::ResultExt;
pub use hyperswitch_interfaces::connector_integration_v2::{
    BoxedConnectorIntegrationV2, ConnectorIntegrationAnyV2, ConnectorIntegrationV2,
};
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use hyperswitch_masking::{ExposeInterface, StrongSecret};
#[cfg(all(feature = "kv_store", feature = "postgres"))]
use storage_impl::kv_router_store::KVRouterStore;
use storage_impl::{errors::StorageResult, redis::RedisStore};
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use storage_impl::{redis::cache::Caches, RouterStore};
use tokio::sync::oneshot;

pub use self::{api::*, encryption::*};
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use crate::configs::settings::Database;
use crate::{configs::Settings, core::errors};

#[cfg(all(any(feature = "postgres", feature = "mongodb"), not(feature = "olap")))]
pub type StoreType = storage_impl::database::store::Store;
#[cfg(all(any(feature = "postgres", feature = "mongodb"), feature = "olap"))]
pub type StoreType = storage_impl::database::store::ReplicaStore;

#[cfg(all(
    any(feature = "postgres", feature = "mongodb"),
    not(all(feature = "kv_store", feature = "postgres"))
))]
pub type Store = RouterStore<StoreType>;
#[cfg(all(feature = "kv_store", feature = "postgres"))]
pub type Store = KVRouterStore<StoreType>;

#[cfg(any(feature = "postgres", feature = "mongodb"))]
/// # Panics
///
/// Will panic if hex decode of master key fails
#[allow(clippy::expect_used, clippy::too_many_arguments)]
pub async fn get_store(
    config: &Settings,
    tenant: &dyn TenantConfig,
    master_config: Database,
    accounts_config: Database,
    cache_store: Arc<RedisStore>,
    caches: Arc<Caches>,
    test_transaction: bool,
    key_manager_state: keymanager::KeyManagerState,
) -> StorageResult<Store> {
    let database_event_emitter = Arc::clone(&key_manager_state.event_emitter);
    // Reads are served off a single replica pool regardless of tenant/accounts/global role.
    #[cfg(feature = "olap")]
    let replica_config = config.replica_database.clone().into_inner();
    #[cfg(feature = "olap")]
    let accounts_replica_config = replica_config.clone();

    #[allow(clippy::expect_used)]
    let master_enc_key = hex::decode(config.secrets.get_inner().master_enc_key.clone().expose())
        .map(StrongSecret::new)
        .expect("Failed to decode master key from hex");

    #[cfg(not(feature = "olap"))]
    let conf = (master_config.into(), accounts_config.into());
    #[cfg(feature = "olap")]
    // this would get abstracted, for all cases
    #[allow(clippy::useless_conversion)]
    let conf = (
        master_config.into(),
        replica_config.into(),
        accounts_config.into(),
        accounts_replica_config.into(),
    );

    let store: RouterStore<StoreType> = if test_transaction {
        RouterStore::test_store(
            conf,
            tenant,
            &config.redis,
            master_enc_key,
            caches,
            Some(key_manager_state.clone()),
            Arc::clone(&database_event_emitter),
        )
        .await?
    } else {
        RouterStore::from_config(
            conf,
            tenant,
            master_enc_key,
            cache_store,
            caches,
            Some(key_manager_state.clone()),
            database_event_emitter,
        )
        .await?
    };

    #[cfg(all(feature = "kv_store", feature = "postgres"))]
    let store = KVRouterStore::from_store(
        store,
        config.drainer.stream_name.clone(),
        config.drainer.num_partitions,
        config.kv_config.ttl,
        config.kv_config.soft_kill,
        Some(key_manager_state),
    );

    Ok(store)
}

#[allow(clippy::expect_used)]
pub async fn get_cache_store(
    config: &Settings,
    shut_down_signal: oneshot::Sender<()>,
    event_emitter: Arc<dyn common_utils::external_service::ExternalServiceEventEmitter>,
    _test_transaction: bool,
) -> StorageResult<Arc<RedisStore>> {
    let cache_store = RedisStore::new(&config.redis, event_emitter)
        .await
        .change_context(storage_impl::errors::StorageError::InitializationError)
        .attach_printable("Failed to create cache store")?;
    cache_store.set_error_callback(shut_down_signal);
    Ok(Arc::new(cache_store))
}

// deja: the per-merchant data-encryption key (DEK) is random. It is stored
// (master-key-encrypted) in merchant_key_store AND used to encrypt the merchant's
// own columns, so it must replay to the recorded value or the substituted DB rows
// and the response body diverge.
#[inline]
#[cfg_attr(
    feature = "deja",
    deja::id(
        component = "router::services",
        operation = "generate_aes256_key",
        codec = deja::codec::ResultCodec::<[u8; 32], common_utils::errors::CryptoError>,
        // A synthesized key diverges the ciphertext it encrypts, attributably;
        // a fail-stop here would blind every later column encryption.
        on_miss = Ok(deja::synth::bytes::<32>(&__deja_miss)),
    )
)]
pub fn generate_aes256_key() -> errors::CustomResult<[u8; 32], common_utils::errors::CryptoError> {
    use ring::rand::SecureRandom;

    let rng = ring::rand::SystemRandom::new();
    let mut key: [u8; 256 / 8] = [0_u8; 256 / 8];
    rng.fill(&mut key)
        .change_context(common_utils::errors::CryptoError::EncodingFailed)?;
    Ok(key)
}
