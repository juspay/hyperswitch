#[cfg(any(feature = "postgres", feature = "mongodb"))]
use std::{fmt::Debug, sync::Arc};

#[cfg(any(feature = "postgres", feature = "mongodb"))]
use common_utils::{
    external_service::ExternalServiceEventEmitter, external_service::NoOpEventEmitter,
    request_context::RequestContext, types::TenantConfig,
};
use diesel_models as store;
use error_stack::ResultExt;
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use hyperswitch_domain_models::{
    behaviour::Conversion, behaviour::ReverseConversion, merchant_key_store::MerchantKeyStore,
};
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use hyperswitch_masking::StrongSecret;
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use redis::{kv_store::RedisConnInterface, pub_sub::PubSubInterface, RedisStore};
mod address;
pub mod authentication;
pub mod behaviour;
pub mod business_profile;
pub mod callback_mapper;
pub mod capture;
pub mod card_issuer;
pub mod cards_info;
pub mod config;
pub mod configs;
#[cfg(any(feature = "postgres", feature = "mongodb"))]
pub mod connection;
pub mod customers;
#[cfg(any(feature = "postgres", feature = "mongodb"))]
pub mod database;
pub mod dispute;
pub mod errors;
pub mod hierarchical_resource;
pub mod invoice;
#[cfg(feature = "postgres")]
pub mod kv_router_store;
pub mod lookup;
pub mod mandate;
pub mod merchant_account;
pub mod merchant_connector_account;
pub mod merchant_key_store;
pub mod metrics;
pub mod mock_db;
pub mod payment_method;
pub mod payments;
#[cfg(feature = "payouts")]
pub mod payouts;
pub mod platform_wrapper;
pub mod redis;
pub mod refund;
#[cfg(feature = "v2")]
pub mod revenue_recovery_payment_processor_token;
#[cfg(feature = "v2")]
pub mod revenue_recovery_retry_stats;
mod reverse_lookup;
pub mod subscription;
pub mod utils;

use common_utils::{errors::CustomResult, types::keymanager::KeyManagerState};
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use database::store::PgPool;
pub mod tokenization;
#[cfg(not(feature = "payouts"))]
use hyperswitch_domain_models::{PayoutAttemptInterface, PayoutsInterface};
pub use mock_db::MockDb;
use redis_interface::{errors::RedisError, RedisConnectionWithContext, SaddReply};

#[cfg(any(feature = "postgres", feature = "mongodb"))]
pub use crate::database::store::DatabaseStore;
#[cfg(all(
    any(feature = "postgres", feature = "mongodb"),
    not(feature = "payouts")
))]
pub use crate::database::store::Store;
pub use crate::errors::StorageError;
use crate::redis::kv_store;
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use crate::{redis::cache::CacheInterface, redis::cache::Caches};

#[cfg(any(feature = "postgres", feature = "mongodb"))]
#[derive(Debug, Clone)]
pub struct RouterStore<T: DatabaseStore> {
    db_store: T,
    cache_store: Arc<RedisStore>,
    /// The process-wide in-memory caches. Shared with every other tenant's store and with
    /// the redis subscriber that invalidates them; see [`Caches`].
    caches: Arc<Caches>,
    master_encryption_key: StrongSecret<Vec<u8>>,
    pub request_id: Option<String>,
    /// Records this session has already read. Shared with its other stores, so
    /// one record read through two of them is one record.
    pub read_ledger: Option<Arc<common_utils::read_ledger::ReadLedger>>,
    pub key_manager_state: Option<KeyManagerState>,
}

#[cfg(any(feature = "postgres", feature = "mongodb"))]
impl<T: DatabaseStore> RedisConnInterface for RouterStore<T> {
    fn get_redis_conn(&self) -> error_stack::Result<RedisConnectionWithContext, RedisError> {
        Ok(RedisConnectionWithContext::new(
            Arc::clone(&self.cache_store.get_redis_pool()?),
            self,
        ))
    }
}

#[cfg(any(feature = "postgres", feature = "mongodb"))]
impl<T: DatabaseStore> CacheInterface for RouterStore<T> {
    fn caches(&self) -> &Caches {
        &self.caches
    }

    fn cache_key_prefix(&self) -> &str {
        self.cache_store.key_prefix()
    }
}

#[cfg(any(feature = "postgres", feature = "mongodb"))]
impl<T: DatabaseStore> RouterStore<T> {
    pub fn set_key_manager_state(&mut self, state: KeyManagerState) {
        self.key_manager_state = Some(state);
    }
    pub fn get_keymanager_state(&self) -> Result<&KeyManagerState, StorageError> {
        self.key_manager_state
            .as_ref()
            .ok_or_else(|| StorageError::DecryptionError)
    }
    pub fn update_key_manager_request_id(&mut self, request_id: String) {
        if let Some(ref mut km_state) = self.key_manager_state {
            km_state.request_id = Some(request_id);
        }
    }
}

#[cfg(any(feature = "postgres", feature = "mongodb"))]
#[async_trait::async_trait]
impl<T: DatabaseStore> DatabaseStore for RouterStore<T>
where
    T::Config: Send,
{
    type Config = (
        T::Config,
        redis_interface::RedisSettings,
        StrongSecret<Vec<u8>>,
        tokio::sync::oneshot::Sender<()>,
        Arc<Caches>,
    );
    async fn new(
        config: Self::Config,
        tenant_config: &dyn TenantConfig,
        test_transaction: bool,
        key_manager_state: Option<KeyManagerState>,
        event_emitter: Arc<dyn ExternalServiceEventEmitter>,
    ) -> error_stack::Result<Self, StorageError> {
        let (db_conf, cache_conf, encryption_key, cache_error_signal, caches) = config;
        if test_transaction {
            Self::test_store(
                db_conf,
                tenant_config,
                &cache_conf,
                encryption_key,
                caches,
                key_manager_state,
                event_emitter,
            )
            .await
            .attach_printable("failed to create test router store")
        } else {
            Self::from_config(
                db_conf,
                tenant_config,
                encryption_key,
                Self::cache_store(&cache_conf, cache_error_signal, Arc::new(NoOpEventEmitter))
                    .await?,
                caches,
                key_manager_state,
                event_emitter,
            )
            .await
            .attach_printable("failed to create store")
        }
    }
    fn get_master_pool(&self) -> &PgPool {
        self.db_store.get_master_pool()
    }
    fn get_replica_pool(&self) -> &PgPool {
        self.db_store.get_replica_pool()
    }

    fn get_accounts_master_pool(&self) -> &PgPool {
        self.db_store.get_accounts_master_pool()
    }

    fn get_accounts_replica_pool(&self) -> &PgPool {
        self.db_store.get_accounts_replica_pool()
    }

    /// Request correlation consumed by the deja replay DB routing hook.
    #[cfg(feature = "deja")]
    fn get_request_id(&self) -> Option<String> {
        self.request_id.clone()
    }
}

#[cfg(any(feature = "postgres", feature = "mongodb"))]
impl<T: DatabaseStore> RequestContext for RouterStore<T> {
    fn request_id(&self) -> Option<&str> {
        self.request_id.as_deref()
    }

    fn read_ledger(&self) -> Option<&Arc<common_utils::read_ledger::ReadLedger>> {
        self.read_ledger.as_ref()
    }
}

#[cfg(any(feature = "postgres", feature = "mongodb"))]
impl<T: DatabaseStore> RouterStore<T> {
    pub async fn from_config(
        db_conf: T::Config,
        tenant_config: &dyn TenantConfig,
        encryption_key: StrongSecret<Vec<u8>>,
        cache_store: Arc<RedisStore>,
        caches: Arc<Caches>,
        key_manager_state: Option<KeyManagerState>,
        event_emitter: Arc<dyn ExternalServiceEventEmitter>,
    ) -> error_stack::Result<Self, StorageError> {
        let db_store = T::new(
            db_conf,
            tenant_config,
            false,
            key_manager_state.clone(),
            event_emitter,
        )
        .await?;
        let cache_store = Arc::new(
            cache_store
                .clone()
                .clone_pool_with_prefix(tenant_config.get_redis_key_prefix()),
        );
        cache_store
            .get_redis_pool()
            .change_context(StorageError::InitializationError)?
            .subscribe(&caches.invalidation_channel, Arc::clone(&caches))
            .await
            .change_context(StorageError::InitializationError)
            .attach_printable("Failed to subscribe to inmemory cache stream")?;

        Ok(Self {
            db_store,
            cache_store,
            caches,
            master_encryption_key: encryption_key,
            request_id: None,
            read_ledger: None,
            key_manager_state,
        })
    }

    pub async fn cache_store(
        cache_conf: &redis_interface::RedisSettings,
        cache_error_signal: tokio::sync::oneshot::Sender<()>,
        event_emitter: Arc<dyn ExternalServiceEventEmitter>,
    ) -> error_stack::Result<Arc<RedisStore>, StorageError> {
        let cache_store = RedisStore::new(cache_conf, event_emitter)
            .await
            .change_context(StorageError::InitializationError)
            .attach_printable("Failed to create cache store")?;
        cache_store.set_error_callback(cache_error_signal);
        Ok(Arc::new(cache_store))
    }

    pub fn master_key(&self) -> &StrongSecret<Vec<u8>> {
        &self.master_encryption_key
    }

    // TODO: This needs to be removed after the removal of diesel_models dependency from domain_models is done
    pub async fn call_database<D, R, M>(
        &self,
        key_store: &MerchantKeyStore,
        execute_query: R,
    ) -> error_stack::Result<D, StorageError>
    where
        D: Debug + Sync + Conversion,
        R: futures::Future<Output = error_stack::Result<M, diesel_models::errors::DatabaseError>>
            + Send,
        M: ReverseConversion<D>,
    {
        execute_query
            .await
            .map_err(|error| {
                let new_err = diesel_error_to_data_error(*error.current_context());
                error.change_context(new_err)
            })?
            .convert(
                self.get_keymanager_state()
                    .attach_printable("Missing KeyManagerState")?,
                key_store.key.get_inner(),
                key_store.merchant_id.clone().into(),
            )
            .await
            .change_context(StorageError::DecryptionError)
    }

    // Equivalent of call_database but where conversion trait is implemented in storage_impl crate
    pub async fn call_database_new<D, R, M>(
        &self,
        key_store: &MerchantKeyStore,
        execute_query: R,
    ) -> error_stack::Result<D, StorageError>
    where
        D: Debug + Sync + behaviour::Conversion,
        R: futures::Future<Output = error_stack::Result<M, diesel_models::errors::DatabaseError>>
            + Send,
        M: behaviour::ReverseConversion<D>,
    {
        execute_query
            .await
            .map_err(|error| {
                let new_err = diesel_error_to_data_error(*error.current_context());
                error.change_context(new_err)
            })?
            .convert(
                self.get_keymanager_state()
                    .attach_printable("Missing KeyManagerState")?,
                key_store.key.get_inner(),
                key_store.merchant_id.clone().into(),
            )
            .await
            .change_context(StorageError::DecryptionError)
    }

    pub async fn find_optional_resource<D, R, M>(
        &self,
        key_store: &MerchantKeyStore,
        execute_query_fut: R,
    ) -> error_stack::Result<Option<D>, StorageError>
    where
        D: Debug + Sync + Conversion,
        R: futures::Future<
                Output = error_stack::Result<Option<M>, diesel_models::errors::DatabaseError>,
            > + Send,
        M: ReverseConversion<D>,
    {
        match execute_query_fut.await.map_err(|error| {
            let new_err = diesel_error_to_data_error(*error.current_context());
            error.change_context(new_err)
        })? {
            Some(resource) => Ok(Some(
                resource
                    .convert(
                        self.get_keymanager_state()
                            .attach_printable("Missing KeyManagerState")?,
                        key_store.key.get_inner(),
                        key_store.merchant_id.clone().into(),
                    )
                    .await
                    .change_context(StorageError::DecryptionError)?,
            )),
            None => Ok(None),
        }
    }

    pub async fn find_optional_resource_new<D, R, M>(
        &self,
        key_store: &MerchantKeyStore,
        execute_query_fut: R,
    ) -> error_stack::Result<Option<D>, StorageError>
    where
        D: Debug + Sync + behaviour::Conversion,
        R: futures::Future<
                Output = error_stack::Result<Option<M>, diesel_models::errors::DatabaseError>,
            > + Send,
        M: behaviour::ReverseConversion<D>,
    {
        match execute_query_fut.await.map_err(|error| {
            let new_err = diesel_error_to_data_error(*error.current_context());
            error.change_context(new_err)
        })? {
            Some(resource) => Ok(Some(
                resource
                    .convert(
                        self.get_keymanager_state()
                            .attach_printable("Missing KeyManagerState")?,
                        key_store.key.get_inner(),
                        key_store.merchant_id.clone().into(),
                    )
                    .await
                    .change_context(StorageError::DecryptionError)?,
            )),
            None => Ok(None),
        }
    }

    // TODO: This needs to be removed after the removal of diesel_models dependency from domain_models is done
    pub async fn find_resources<D, R, M>(
        &self,
        key_store: &MerchantKeyStore,
        execute_query: R,
    ) -> error_stack::Result<Vec<D>, StorageError>
    where
        D: Debug + Sync + Conversion,
        R: futures::Future<
                Output = error_stack::Result<Vec<M>, diesel_models::errors::DatabaseError>,
            > + Send,
        M: ReverseConversion<D>,
    {
        let resource_futures = execute_query
            .await
            .map_err(|error| {
                let new_err = diesel_error_to_data_error(*error.current_context());
                error.change_context(new_err)
            })?
            .into_iter()
            .map(|resource| async {
                resource
                    .convert(
                        self.get_keymanager_state()
                            .attach_printable("Missing KeyManagerState")?,
                        key_store.key.get_inner(),
                        key_store.merchant_id.clone().into(),
                    )
                    .await
                    .change_context(StorageError::DecryptionError)
            })
            .collect::<Vec<_>>();

        let resources = futures::future::try_join_all(resource_futures).await?;

        Ok(resources)
    }

    // Equivalent of find_resources but where conversion trait is implemented in storage_impl crate
    pub async fn find_resources_new<D, R, M>(
        &self,
        key_store: &MerchantKeyStore,
        execute_query: R,
    ) -> error_stack::Result<Vec<D>, StorageError>
    where
        D: Debug + Sync + behaviour::Conversion,
        R: futures::Future<
                Output = error_stack::Result<Vec<M>, diesel_models::errors::DatabaseError>,
            > + Send,
        M: behaviour::ReverseConversion<D>,
    {
        let resource_futures = execute_query
            .await
            .map_err(|error| {
                let new_err = diesel_error_to_data_error(*error.current_context());
                error.change_context(new_err)
            })?
            .into_iter()
            .map(|resource| async {
                resource
                    .convert(
                        self.get_keymanager_state()
                            .attach_printable("Missing KeyManagerState")?,
                        key_store.key.get_inner(),
                        key_store.merchant_id.clone().into(),
                    )
                    .await
                    .change_context(StorageError::DecryptionError)
            })
            .collect::<Vec<_>>();

        let resources = futures::future::try_join_all(resource_futures).await?;

        Ok(resources)
    }

    /// # Panics
    ///
    /// Will panic if `CONNECTOR_AUTH_FILE_PATH` is not set
    pub async fn test_store(
        db_conf: T::Config,
        tenant_config: &dyn TenantConfig,
        cache_conf: &redis_interface::RedisSettings,
        encryption_key: StrongSecret<Vec<u8>>,
        caches: Arc<Caches>,
        key_manager_state: Option<KeyManagerState>,
        event_emitter: Arc<dyn ExternalServiceEventEmitter>,
    ) -> error_stack::Result<Self, StorageError> {
        // TODO: create an error enum and return proper error here
        let db_store = T::new(
            db_conf,
            tenant_config,
            true,
            key_manager_state.clone(),
            event_emitter,
        )
        .await?;
        let cache_store = RedisStore::new_without_event_emitter(cache_conf)
            .await
            .change_context(StorageError::InitializationError)
            .attach_printable("failed to create redis cache")?;
        Ok(Self {
            db_store,
            cache_store: Arc::new(cache_store),
            caches,
            master_encryption_key: encryption_key,
            request_id: None,
            read_ledger: None,
            key_manager_state,
        })
    }
}

// TODO: This should not be used beyond this crate
// Remove the pub modified once StorageScheme usage is completed
pub trait DataModelExt {
    type StorageModel;
    fn to_storage_model(self) -> Self::StorageModel;
    fn from_storage_model(storage_model: Self::StorageModel) -> Self;
}

#[cfg(any(feature = "postgres", feature = "mongodb"))]
pub(crate) fn diesel_error_to_data_error(
    diesel_error: diesel_models::errors::DatabaseError,
) -> StorageError {
    match diesel_error {
        diesel_models::errors::DatabaseError::DatabaseConnectionError => {
            StorageError::DatabaseConnectionError
        }
        diesel_models::errors::DatabaseError::NotFound => {
            StorageError::ValueNotFound("Value not found".to_string())
        }
        diesel_models::errors::DatabaseError::UniqueViolation => StorageError::DuplicateValue {
            entity: "entity ",
            key: None,
        },
        _ => StorageError::DatabaseError(error_stack::report!(diesel_error)),
    }
}

#[async_trait::async_trait]
pub trait UniqueConstraints {
    fn unique_constraints(&self) -> Vec<String>;
    fn table_name(&self) -> &str;
    async fn check_for_constraints(
        &self,
        redis_conn: &RedisConnectionWithContext,
    ) -> CustomResult<(), RedisError> {
        let constraints = self.unique_constraints();
        let unique_contraint_count = constraints.len();
        let sadd_result = redis_conn
            .sadd(
                &format!("unique_constraint:{}", self.table_name()).into(),
                constraints.clone(),
            )
            .await?;

        match sadd_result {
            SaddReply::KeyNotSet => Err(error_stack::report!(RedisError::SetAddMembersFailed)),
            SaddReply::KeySet(set_count) => {
                if usize::try_from(set_count) == Ok(unique_contraint_count) {
                    // If all unique constraints were succesfully inserted into the set, then no collision occurred
                    Ok(())
                } else {
                    Err(error_stack::report!(RedisError::SetAddMembersFailed)).attach_printable_lazy(||{
                        // saturating_sub avoids panic if set_count somehow exceeds unique_contraint_count.
                        let duplicates_found = unique_contraint_count
                            .saturating_sub(usize::try_from(set_count).unwrap_or(0));
                        format!(
                            "Unique constraint collision in table '{}': tried to insert {} constraint(s), but {} already existed. Attempted constraints: {:?}",
                            self.table_name(),
                            unique_contraint_count,
                            duplicates_found,
                            constraints
                        )
                    })
                }
            }
        }
    }
}

/// This trait defines behaviour that must be followed by any table that has support for KV
pub trait KvSupportedEntity: UniqueConstraints {
    fn get_partition_key(&self) -> kv_store::PartitionKey<'_>;
    fn get_hash_field_key(&self) -> String;
}

impl KvSupportedEntity for diesel_models::Capture {
    fn get_partition_key(&self) -> kv_store::PartitionKey<'_> {
        kv_store::PartitionKey::MerchantIdPaymentId {
            merchant_id: &self.merchant_id,
            payment_id: &self.payment_id,
        }
    }
    fn get_hash_field_key(&self) -> String {
        format!(
            "pa_{}_capture_{}",
            self.authorized_attempt_id, self.capture_id
        )
    }
}

impl KvSupportedEntity for diesel_models::Dispute {
    fn get_partition_key(&self) -> kv_store::PartitionKey<'_> {
        kv_store::PartitionKey::MerchantIdPaymentId {
            merchant_id: &self.merchant_id,
            payment_id: &self.payment_id,
        }
    }
    fn get_hash_field_key(&self) -> String {
        format!("dispute_{}", self.dispute_id)
    }
}

impl UniqueConstraints for diesel_models::Address {
    fn unique_constraints(&self) -> Vec<String> {
        vec![format!("address_{}", self.address_id)]
    }
    fn table_name(&self) -> &str {
        "Address"
    }
}

#[cfg(feature = "v2")]
impl UniqueConstraints for diesel_models::PaymentIntent {
    fn unique_constraints(&self) -> Vec<String> {
        vec![self.id.get_string_repr().to_owned()]
    }

    fn table_name(&self) -> &str {
        "PaymentIntent"
    }
}

#[cfg(feature = "v1")]
impl UniqueConstraints for diesel_models::PaymentIntent {
    #[cfg(feature = "v1")]
    fn unique_constraints(&self) -> Vec<String> {
        vec![format!(
            "pi_{}_{}",
            self.merchant_id.get_string_repr(),
            self.payment_id.get_string_repr()
        )]
    }

    #[cfg(feature = "v2")]
    fn unique_constraints(&self) -> Vec<String> {
        vec![format!("pi_{}", self.id.get_string_repr())]
    }

    fn table_name(&self) -> &str {
        "PaymentIntent"
    }
}

#[cfg(feature = "v1")]
impl UniqueConstraints for diesel_models::PaymentAttempt {
    fn unique_constraints(&self) -> Vec<String> {
        vec![format!(
            "pa_{}_{}_{}",
            self.merchant_id.get_string_repr(),
            self.payment_id.get_string_repr(),
            self.attempt_id
        )]
    }
    fn table_name(&self) -> &str {
        "PaymentAttempt"
    }
}

#[cfg(feature = "v2")]
impl UniqueConstraints for diesel_models::PaymentAttempt {
    fn unique_constraints(&self) -> Vec<String> {
        vec![format!("pa_{}", self.id.get_string_repr())]
    }
    fn table_name(&self) -> &str {
        "PaymentAttempt"
    }
}

#[cfg(feature = "v1")]
impl UniqueConstraints for diesel_models::Refund {
    fn unique_constraints(&self) -> Vec<String> {
        vec![format!(
            "refund_{}_{}",
            self.merchant_id.get_string_repr(),
            self.refund_id
        )]
    }
    fn table_name(&self) -> &str {
        "Refund"
    }
}

#[cfg(feature = "v2")]
impl UniqueConstraints for diesel_models::Refund {
    fn unique_constraints(&self) -> Vec<String> {
        vec![self.id.get_string_repr().to_owned()]
    }
    fn table_name(&self) -> &str {
        "Refund"
    }
}

impl UniqueConstraints for diesel_models::ReverseLookup {
    fn unique_constraints(&self) -> Vec<String> {
        vec![format!("reverselookup_{}", self.lookup_id)]
    }
    fn table_name(&self) -> &str {
        "ReverseLookup"
    }
}

#[cfg(feature = "payouts")]
impl UniqueConstraints for diesel_models::Payouts {
    fn unique_constraints(&self) -> Vec<String> {
        vec![format!(
            "po_{}_{}",
            self.merchant_id.get_string_repr(),
            self.payout_id.get_string_repr()
        )]
    }
    fn table_name(&self) -> &str {
        "Payouts"
    }
}

#[cfg(feature = "payouts")]
impl UniqueConstraints for diesel_models::PayoutAttempt {
    fn unique_constraints(&self) -> Vec<String> {
        vec![format!(
            "poa_{}_{}",
            self.merchant_id.get_string_repr(),
            self.payout_attempt_id
        )]
    }
    fn table_name(&self) -> &str {
        "PayoutAttempt"
    }
}

#[cfg(feature = "v1")]
impl UniqueConstraints for diesel_models::PaymentMethod {
    fn unique_constraints(&self) -> Vec<String> {
        vec![format!("paymentmethod_{}", self.payment_method_id)]
    }
    fn table_name(&self) -> &str {
        "PaymentMethod"
    }
}

#[cfg(feature = "v2")]
impl UniqueConstraints for diesel_models::PaymentMethod {
    fn unique_constraints(&self) -> Vec<String> {
        vec![self.id.get_string_repr().to_owned()]
    }
    fn table_name(&self) -> &str {
        "PaymentMethod"
    }
}

impl UniqueConstraints for diesel_models::Capture {
    fn unique_constraints(&self) -> Vec<String> {
        vec![format!(
            "capture_{}_{}_{}",
            self.merchant_id.get_string_repr(),
            self.authorized_attempt_id,
            self.capture_id
        )]
    }
    fn table_name(&self) -> &str {
        "Capture"
    }
}

impl UniqueConstraints for diesel_models::Mandate {
    fn unique_constraints(&self) -> Vec<String> {
        vec![format!(
            "mand_{}_{}",
            self.merchant_id.get_string_repr(),
            self.mandate_id
        )]
    }
    fn table_name(&self) -> &str {
        "Mandate"
    }
}

impl UniqueConstraints for diesel_models::authentication::Authentication {
    fn unique_constraints(&self) -> Vec<String> {
        // Mirror the DB's only uniqueness: the `authentication_id` primary key.
        vec![format!(
            "authentication_{}",
            self.authentication_id.get_string_repr()
        )]
    }
    fn table_name(&self) -> &str {
        "Authentication"
    }
}

#[cfg(feature = "v1")]
impl UniqueConstraints for diesel_models::Customer {
    fn unique_constraints(&self) -> Vec<String> {
        vec![format!(
            "customer_{}_{}",
            self.customer_id.get_string_repr(),
            self.merchant_id.get_string_repr(),
        )]
    }
    fn table_name(&self) -> &str {
        "Customer"
    }
}

#[cfg(feature = "v2")]
impl UniqueConstraints for diesel_models::Customer {
    fn unique_constraints(&self) -> Vec<String> {
        vec![format!("customer_{}", self.id.get_string_repr())]
    }
    fn table_name(&self) -> &str {
        "Customer"
    }
}

#[cfg(all(
    any(feature = "postgres", feature = "mongodb"),
    not(feature = "payouts")
))]
impl<T: DatabaseStore> PayoutAttemptInterface for RouterStore<T> {}
#[cfg(all(
    any(feature = "postgres", feature = "mongodb"),
    not(feature = "payouts")
))]
impl<T: DatabaseStore> PayoutsInterface for RouterStore<T> {}

#[cfg(all(feature = "v2", feature = "tokenization_v2"))]
impl UniqueConstraints for diesel_models::tokenization::Tokenization {
    fn unique_constraints(&self) -> Vec<String> {
        vec![format!("id_{}", self.id.get_string_repr())]
    }

    fn table_name(&self) -> &str {
        "tokenization"
    }
}

impl UniqueConstraints for diesel_models::Dispute {
    fn unique_constraints(&self) -> Vec<String> {
        vec![
            format!(
                "dispute_{}_{}",
                self.merchant_id.get_string_repr(),
                self.dispute_id
            ),
            format!(
                "dispute_{}_{}_{}",
                self.merchant_id.get_string_repr(),
                self.payment_id.get_string_repr(),
                self.connector_dispute_id
            ),
        ]
    }
    fn table_name(&self) -> &str {
        "Dispute"
    }
}
