#[cfg(all(feature = "postgres", feature = "olap"))]
use api_models::{payments::AmountFilter, payments::Order, payments::SortBy, payments::SortOn};
#[cfg(all(any(feature = "postgres", feature = "mongodb"), feature = "olap"))]
use common_utils::ext_traits::AsyncExt;
#[cfg(feature = "v2")]
use common_utils::{ext_traits::Encode, fallback_reverse_lookup_not_found};
#[cfg(all(feature = "postgres", feature = "olap"))]
use diesel::{associations::HasTable, ExpressionMethods, JoinOnDsl, QueryDsl};
#[cfg(all(feature = "postgres", feature = "v1"))]
use diesel_models::errors::DatabaseError;
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use diesel_models::payment_intent::PaymentIntent as DieselPaymentIntent;
#[cfg(all(any(feature = "postgres", feature = "mongodb"), feature = "v1"))]
use diesel_models::payment_intent::PaymentIntentUpdate as DieselPaymentIntentUpdate;
#[cfg(all(feature = "postgres", feature = "olap"))]
use diesel_models::query::generics::db_metrics;
#[cfg(feature = "v2")]
use diesel_models::{
    enums::MerchantStorageScheme, payment_intent::PaymentIntentUpdateInternal,
    reverse_lookup::ReverseLookupNew,
};
#[cfg(all(feature = "postgres", all(feature = "v1", feature = "olap")))]
use diesel_models::{
    schema::payment_attempt as payment_attempt_schema, schema::payment_attempt::dsl as pa_dsl,
    schema::payment_intent::dsl as pi_dsl,
};
#[cfg(all(feature = "postgres", all(feature = "v2", feature = "olap")))]
use diesel_models::{
    schema_v2::payment_attempt as payment_attempt_schema,
    schema_v2::payment_attempt::dsl as pa_dsl, schema_v2::payment_intent::dsl as pi_dsl,
};
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use error_stack::ResultExt;
#[cfg(all(
    any(feature = "postgres", feature = "mongodb"),
    all(feature = "v1", feature = "olap")
))]
use futures::future::try_join_all;
#[cfg(all(
    any(feature = "postgres", feature = "mongodb"),
    all(feature = "v1", feature = "olap")
))]
use hyperswitch_domain_models::platform::ProviderMerchantId;
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use hyperswitch_domain_models::{
    behaviour::Conversion, payments::payment_intent::PaymentIntentInterface,
    payments::payment_intent::PaymentIntentUpdate, payments::PaymentIntent,
    platform::ProcessorKeyStore, platform::ProcessorMerchantId, platform::ProcessorStorageScheme,
};
#[cfg(all(any(feature = "postgres", feature = "mongodb"), feature = "olap"))]
use hyperswitch_domain_models::{
    payments::payment_attempt::PaymentAttempt,
    payments::payment_intent::PaymentIntentFetchConstraints,
};
#[cfg(feature = "v2")]
use redis_interface::HsetnxReply;
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use router_env::instrument;

#[cfg(all(any(feature = "postgres", feature = "mongodb"), feature = "olap"))]
use crate::connection;
#[cfg(any(feature = "postgres", feature = "mongodb"))]
use crate::{
    diesel_error_to_data_error, errors::StorageError, utils::pg_connection_read,
    utils::pg_connection_write, DatabaseStore,
};
#[cfg(feature = "v2")]
use crate::{errors, lookup::ReverseLookupInterface};
#[cfg(feature = "v2")]
use crate::{errors::RedisErrorExt, utils};
#[cfg(all(feature = "postgres", feature = "v1"))]
use crate::{
    kv_router_store::FindResourceBy, kv_router_store::InsertResourceParams,
    kv_router_store::UpdateResourceParams,
};
#[cfg(feature = "postgres")]
use crate::{kv_router_store::KVRouterStore, redis::kv_store::Op, redis::kv_store::PartitionKey};
#[cfg(all(feature = "postgres", feature = "v2"))]
use crate::{
    redis::kv_store::decide_storage_scheme, redis::kv_store::kv_wrapper,
    redis::kv_store::KvOperation,
};

#[cfg(feature = "postgres")]
#[async_trait::async_trait]
impl<T: DatabaseStore> PaymentIntentInterface for KVRouterStore<T> {
    type Error = StorageError;
    #[cfg(feature = "v1")]
    async fn insert_payment_intent(
        &self,
        payment_intent: PaymentIntent,
        merchant_key_store: &ProcessorKeyStore,
        storage_scheme: ProcessorStorageScheme,
    ) -> error_stack::Result<PaymentIntent, StorageError> {
        let processor_merchant_id = payment_intent.processor_merchant_id.clone();
        let payment_id = payment_intent.get_id().to_owned();
        let field = payment_intent.get_id().get_hash_key_for_kv_store();
        let key = PartitionKey::MerchantIdPaymentId {
            merchant_id: &processor_merchant_id,
            payment_id: &payment_id,
        };

        let new_payment_intent = payment_intent
            .construct_new()
            .await
            .change_context(StorageError::EncryptionError)?;
        let diesel_payment_intent = DieselPaymentIntent::from(new_payment_intent.clone());

        let create_resource_fut = {
            let new_payment_intent = new_payment_intent.clone();
            async move {
                let conn = pg_connection_write(self)
                    .await
                    .change_context(DatabaseError::DatabaseConnectionError)?;
                new_payment_intent.insert(&conn).await
            }
        };
        let drainer_query_fut = {
            let new_payment_intent = new_payment_intent.clone();
            async move {
                let mut conn = pg_connection_write(self)
                    .await
                    .change_context(DatabaseError::DatabaseConnectionError)?;
                new_payment_intent
                    .generate_drainer_insert_query(&mut conn)
                    .await
            }
        };

        Box::pin(self.insert_resource_old(
            merchant_key_store,
            storage_scheme.inner(),
            create_resource_fut,
            diesel_payment_intent,
            InsertResourceParams {
                drainer_query_fut,
                reverse_lookups: vec![],
                key,
                identifier: field,
                resource_type: "payment_intent",
            },
        ))
        .await
    }

    #[cfg(feature = "v2")]
    async fn insert_payment_intent(
        &self,
        payment_intent: PaymentIntent,
        merchant_key_store: &ProcessorKeyStore,
        storage_scheme: ProcessorStorageScheme,
    ) -> error_stack::Result<PaymentIntent, StorageError> {
        match storage_scheme.inner() {
            MerchantStorageScheme::PostgresOnly => {
                self.router_store
                    .insert_payment_intent(payment_intent, merchant_key_store, storage_scheme)
                    .await
            }

            MerchantStorageScheme::RedisKv => {
                let id = payment_intent.id.clone();
                let key = PartitionKey::GlobalPaymentId { id: &id };
                let field = format!("pi_{}", id.get_string_repr());
                let key_str = key.to_string();

                let new_payment_intent = payment_intent
                    .clone()
                    .construct_new()
                    .await
                    .change_context(StorageError::EncryptionError)?;

                let diesel_payment_intent = payment_intent
                    .clone()
                    .convert()
                    .await
                    .change_context(StorageError::EncryptionError)?;

                if let Some(merchant_reference_id) = &payment_intent.merchant_reference_id {
                    let reverse_lookup = ReverseLookupNew {
                        lookup_id: format!(
                            "pi_merchant_reference_{}_{}",
                            payment_intent.profile_id.get_string_repr(),
                            merchant_reference_id.get_string_repr()
                        ),
                        pk_id: key_str.clone(),
                        sk_id: field.clone(),
                        source: "payment_intent".to_string(),
                        updated_by: storage_scheme.inner().to_string(),
                    };
                    self.insert_reverse_lookup(reverse_lookup, storage_scheme.inner())
                        .await?;
                }

                let mut query_gen_conn = pg_connection_write(self).await?;
                let drainer_query = new_payment_intent
                    .generate_drainer_insert_query(&mut query_gen_conn)
                    .await
                    .change_context(StorageError::KVError)
                    .attach_printable("Failed to generate payment intent insert query")?;

                match Box::pin(kv_wrapper::<DieselPaymentIntent, _, _>(
                    self,
                    KvOperation::<DieselPaymentIntent>::HSetNx(
                        &field,
                        &diesel_payment_intent,
                        drainer_query,
                    ),
                    key,
                ))
                .await
                .map_err(|err| err.to_redis_failed_response(&key_str))?
                .try_into_hsetnx()
                {
                    Ok(HsetnxReply::KeyNotSet) => Err(StorageError::DuplicateValue {
                        entity: "payment_intent",
                        key: Some(key_str),
                    }
                    .into()),
                    Ok(HsetnxReply::KeySet) => Ok(payment_intent),
                    Err(error) => Err(error.change_context(StorageError::KVError)),
                }
            }
        }
    }

    #[cfg(all(feature = "v2", feature = "olap"))]
    #[instrument(skip_all)]
    async fn get_filtered_payment_intents_attempt(
        &self,
        merchant_id: &ProcessorMerchantId,
        constraints: &PaymentIntentFetchConstraints,
        merchant_key_store: &ProcessorKeyStore,
        storage_scheme: ProcessorStorageScheme,
    ) -> error_stack::Result<Vec<(PaymentIntent, Option<PaymentAttempt>)>, StorageError> {
        self.router_store
            .get_filtered_payment_intents_attempt(
                merchant_id,
                constraints,
                merchant_key_store,
                storage_scheme,
            )
            .await
    }

    #[cfg(feature = "v1")]
    #[instrument(skip_all)]
    async fn update_payment_intent(
        &self,
        this: PaymentIntent,
        payment_intent_update: PaymentIntentUpdate,
        merchant_key_store: &ProcessorKeyStore,
        storage_scheme: ProcessorStorageScheme,
    ) -> error_stack::Result<PaymentIntent, StorageError> {
        let processor_merchant_id = this.processor_merchant_id.clone();
        let payment_id = this.get_id().to_owned();
        let updated_by = this.updated_by.clone();
        let key = PartitionKey::MerchantIdPaymentId {
            merchant_id: &processor_merchant_id,
            payment_id: &payment_id,
        };
        let field = format!("pi_{}", this.get_id().get_string_repr());
        let diesel_intent_update = DieselPaymentIntentUpdate::from(payment_intent_update);
        let origin_diesel_intent = this
            .convert()
            .await
            .change_context(StorageError::EncryptionError)?;
        let diesel_intent = diesel_intent_update
            .clone()
            .apply_changeset(origin_diesel_intent.clone());

        let update_resource_fut = {
            let origin_diesel_intent = origin_diesel_intent.clone();
            let diesel_intent_update = diesel_intent_update.clone();
            async move {
                let conn = pg_connection_write(self)
                    .await
                    .change_context(DatabaseError::DatabaseConnectionError)?;
                origin_diesel_intent
                    .update(&conn, diesel_intent_update)
                    .await
            }
        };
        let drainer_query_fut = {
            let diesel_intent_update = diesel_intent_update.clone();
            let payment_id = origin_diesel_intent.payment_id.clone();
            let processor_merchant_id = origin_diesel_intent.processor_merchant_id.clone();
            async move {
                let mut conn = pg_connection_write(self)
                    .await
                    .change_context(DatabaseError::DatabaseConnectionError)?;
                diesel_intent_update
                    .generate_drainer_update_query(&mut conn, payment_id, processor_merchant_id)
                    .await
            }
        };

        Box::pin(self.update_resource_old(
            merchant_key_store,
            storage_scheme.inner(),
            update_resource_fut,
            diesel_intent,
            UpdateResourceParams {
                drainer_query_fut,
                operation: Op::Update(key.clone(), &field, Some(updated_by.as_str())),
            },
        ))
        .await
    }

    #[cfg(feature = "v2")]
    #[instrument(skip_all)]
    async fn update_payment_intent(
        &self,
        this: PaymentIntent,
        payment_intent_update: PaymentIntentUpdate,
        merchant_key_store: &ProcessorKeyStore,
        storage_scheme: ProcessorStorageScheme,
    ) -> error_stack::Result<PaymentIntent, StorageError> {
        match storage_scheme.inner() {
            MerchantStorageScheme::PostgresOnly => {
                self.router_store
                    .update_payment_intent(
                        this,
                        payment_intent_update,
                        merchant_key_store,
                        storage_scheme,
                    )
                    .await
            }
            MerchantStorageScheme::RedisKv => {
                let id = this.id.clone();
                let merchant_id = this.merchant_id.clone();
                let key = PartitionKey::GlobalPaymentId { id: &id };
                let field = format!("pi_{}", id.get_string_repr());
                let key_str = key.to_string();

                let diesel_intent_update =
                    PaymentIntentUpdateInternal::try_from(payment_intent_update)
                        .change_context(StorageError::DeserializationFailed)?;
                let origin_diesel_intent = this
                    .convert()
                    .await
                    .change_context(StorageError::EncryptionError)?;

                let diesel_intent = diesel_intent_update
                    .clone()
                    .apply_changeset(origin_diesel_intent.clone());

                let redis_value = diesel_intent
                    .encode_to_string_of_json()
                    .change_context(StorageError::SerializationFailed)?;

                let mut query_gen_conn = pg_connection_write(self).await?;
                let drainer_query = diesel_intent_update
                    .generate_drainer_update_query(
                        &mut query_gen_conn,
                        origin_diesel_intent.id.clone(),
                    )
                    .await
                    .change_context(StorageError::KVError)
                    .attach_printable("Failed to generate payment intent update query")?;

                Box::pin(kv_wrapper::<(), _, _>(
                    self,
                    KvOperation::<DieselPaymentIntent>::Hset((&field, redis_value), drainer_query),
                    key,
                ))
                .await
                .map_err(|err| err.to_redis_failed_response(&key_str))?
                .try_into_hset()
                .change_context(StorageError::KVError)?;

                let payment_intent = PaymentIntent::convert_back(
                    self.get_keymanager_state()
                        .attach_printable("Missing KeyManagerState")?,
                    diesel_intent,
                    merchant_key_store.key.get_inner(),
                    merchant_id.into(),
                )
                .await
                .change_context(StorageError::DecryptionError)?;

                Ok(payment_intent)
            }
        }
    }

    #[cfg(feature = "v1")]
    #[instrument(skip_all)]
    async fn find_payment_intent_by_payment_id_processor_merchant_id(
        &self,
        payment_id: &common_utils::id_type::PaymentId,
        processor_merchant_id: &ProcessorMerchantId,
        merchant_key_store: &ProcessorKeyStore,
        storage_scheme: ProcessorStorageScheme,
    ) -> error_stack::Result<PaymentIntent, StorageError> {
        let conn = pg_connection_read(self).await?;
        Box::pin(self.find_resource_by_id_old(
            merchant_key_store,
            storage_scheme.inner(),
            DieselPaymentIntent::find_by_payment_id_processor_merchant_id(
                &conn,
                payment_id,
                processor_merchant_id,
            ),
            FindResourceBy::Id(
                payment_id.get_hash_key_for_kv_store(),
                PartitionKey::MerchantIdPaymentId {
                    merchant_id: processor_merchant_id,
                    payment_id,
                },
            ),
        ))
        .await
    }

    #[cfg(feature = "v1")]
    #[instrument(skip_all)]
    async fn find_payment_intent_by_payment_id_processor_merchant_id_profile_id(
        &self,
        payment_id: &common_utils::id_type::PaymentId,
        processor_merchant_id: &ProcessorMerchantId,
        profile_id: &common_utils::id_type::ProfileId,
        merchant_key_store: &ProcessorKeyStore,
        storage_scheme: ProcessorStorageScheme,
    ) -> error_stack::Result<PaymentIntent, StorageError> {
        let conn = pg_connection_read(self).await?;
        let payment_intent: PaymentIntent = Box::pin(self.find_resource_by_id_old(
            merchant_key_store,
            storage_scheme.inner(),
            DieselPaymentIntent::find_by_payment_id_processor_merchant_id_profile_id(
                &conn,
                payment_id,
                processor_merchant_id,
                profile_id,
            ),
            FindResourceBy::Id(
                payment_id.get_hash_key_for_kv_store(),
                PartitionKey::MerchantIdPaymentId {
                    merchant_id: processor_merchant_id,
                    payment_id,
                },
            ),
        ))
        .await?;
        if payment_intent.profile_id.as_ref() == Some(profile_id) {
            Ok(payment_intent)
        } else {
            Err(StorageError::ValueNotFound("PaymentIntent not found".to_owned()).into())
        }
    }

    #[cfg(feature = "v2")]
    #[instrument(skip_all)]
    async fn find_payment_intent_by_id(
        &self,
        id: &common_utils::id_type::GlobalPaymentId,
        merchant_key_store: &ProcessorKeyStore,
        storage_scheme: ProcessorStorageScheme,
    ) -> error_stack::Result<PaymentIntent, StorageError> {
        let storage_scheme = storage_scheme.retag(
            Box::pin(decide_storage_scheme::<_, DieselPaymentIntent>(
                self,
                storage_scheme.inner(),
                Op::Find,
            ))
            .await,
        );

        let database_call = || async {
            let conn = pg_connection_read(self).await?;

            DieselPaymentIntent::find_by_global_id(&conn, id)
                .await
                .map_err(|er| {
                    let new_err = diesel_error_to_data_error(*er.current_context());
                    er.change_context(new_err)
                })
        };

        let diesel_payment_intent = match storage_scheme.inner() {
            MerchantStorageScheme::PostgresOnly => database_call().await,
            MerchantStorageScheme::RedisKv => {
                let key = PartitionKey::GlobalPaymentId { id };
                let field = format!("pi_{}", id.get_string_repr());

                Box::pin(utils::try_redis_get_else_try_database_get(
                    async {
                        Box::pin(kv_wrapper::<DieselPaymentIntent, _, _>(
                            self,
                            KvOperation::<DieselPaymentIntent>::HGet(&field),
                            key,
                        ))
                        .await?
                        .try_into_hget()
                    },
                    database_call,
                ))
                .await
            }
        }?;

        let merchant_id = diesel_payment_intent.merchant_id.clone();

        PaymentIntent::convert_back(
            self.get_keymanager_state()
                .attach_printable("Missing KeyManagerState")?,
            diesel_payment_intent,
            merchant_key_store.key.get_inner(),
            merchant_id.into(),
        )
        .await
        .change_context(StorageError::DecryptionError)
    }

    #[cfg(all(feature = "v1", feature = "olap"))]
    async fn filter_payment_intent_by_constraints(
        &self,
        processor_merchant_id: &ProcessorMerchantId,
        filters: &PaymentIntentFetchConstraints,
        merchant_key_store: &ProcessorKeyStore,
        storage_scheme: ProcessorStorageScheme,
    ) -> error_stack::Result<Vec<PaymentIntent>, StorageError> {
        self.router_store
            .filter_payment_intent_by_constraints(
                processor_merchant_id,
                filters,
                merchant_key_store,
                storage_scheme,
            )
            .await
    }

    #[cfg(all(feature = "v1", feature = "olap"))]
    async fn get_filtered_payment_intents_attempt_for_platform(
        &self,
        provider_merchant_id: &ProviderMerchantId,
        filters: &PaymentIntentFetchConstraints,
    ) -> error_stack::Result<
        Vec<(
            DieselPaymentIntent,
            diesel_models::payment_attempt::PaymentAttempt,
        )>,
        StorageError,
    > {
        self.router_store
            .get_filtered_payment_intents_attempt_for_platform(provider_merchant_id, filters)
            .await
    }

    #[cfg(all(feature = "v1", feature = "olap"))]
    async fn get_payment_intents_attempt_count_for_platform(
        &self,
        provider_merchant_id: &ProviderMerchantId,
        filters: &PaymentIntentFetchConstraints,
    ) -> error_stack::Result<i64, StorageError> {
        self.router_store
            .get_payment_intents_attempt_count_for_platform(provider_merchant_id, filters)
            .await
    }

    #[cfg(all(feature = "v1", feature = "olap"))]
    async fn filter_payment_intents_by_time_range_constraints(
        &self,
        processor_merchant_id: &ProcessorMerchantId,
        time_range: &common_utils::types::TimeRange,
        merchant_key_store: &ProcessorKeyStore,
        storage_scheme: ProcessorStorageScheme,
    ) -> error_stack::Result<Vec<PaymentIntent>, StorageError> {
        self.router_store
            .filter_payment_intents_by_time_range_constraints(
                processor_merchant_id,
                time_range,
                merchant_key_store,
                storage_scheme,
            )
            .await
    }

    #[cfg(feature = "olap")]
    async fn get_intent_status_with_count(
        &self,
        processor_merchant_id: &ProcessorMerchantId,
        profile_id_list: Option<Vec<common_utils::id_type::ProfileId>>,
        time_range: &common_utils::types::TimeRange,
    ) -> error_stack::Result<Vec<(common_enums::IntentStatus, i64)>, StorageError> {
        self.router_store
            .get_intent_status_with_count(processor_merchant_id, profile_id_list, time_range)
            .await
    }

    #[cfg(all(feature = "v1", feature = "olap"))]
    async fn get_filtered_payment_intents_attempt(
        &self,
        processor_merchant_id: &ProcessorMerchantId,
        filters: &PaymentIntentFetchConstraints,
        merchant_key_store: &ProcessorKeyStore,
        storage_scheme: ProcessorStorageScheme,
    ) -> error_stack::Result<Vec<(PaymentIntent, PaymentAttempt)>, StorageError> {
        self.router_store
            .get_filtered_payment_intents_attempt(
                processor_merchant_id,
                filters,
                merchant_key_store,
                storage_scheme,
            )
            .await
    }

    #[cfg(all(feature = "v1", feature = "olap"))]
    async fn get_filtered_active_attempt_ids_for_total_count(
        &self,
        processor_merchant_id: &ProcessorMerchantId,
        constraints: &PaymentIntentFetchConstraints,
        storage_scheme: ProcessorStorageScheme,
    ) -> error_stack::Result<Vec<String>, StorageError> {
        self.router_store
            .get_filtered_active_attempt_ids_for_total_count(
                processor_merchant_id,
                constraints,
                storage_scheme,
            )
            .await
    }

    #[cfg(all(feature = "v2", feature = "olap"))]
    async fn get_filtered_active_attempt_ids_for_total_count(
        &self,
        merchant_id: &ProcessorMerchantId,
        constraints: &PaymentIntentFetchConstraints,
        storage_scheme: ProcessorStorageScheme,
    ) -> error_stack::Result<Vec<Option<String>>, StorageError> {
        self.router_store
            .get_filtered_active_attempt_ids_for_total_count(
                merchant_id,
                constraints,
                storage_scheme,
            )
            .await
    }

    #[cfg(feature = "v2")]
    async fn find_payment_intent_by_merchant_reference_id_profile_id(
        &self,
        merchant_reference_id: &common_utils::id_type::PaymentReferenceId,
        profile_id: &common_utils::id_type::ProfileId,
        merchant_key_store: &ProcessorKeyStore,
        storage_scheme: &ProcessorStorageScheme,
    ) -> error_stack::Result<PaymentIntent, StorageError> {
        match storage_scheme.inner() {
            MerchantStorageScheme::PostgresOnly => {
                self.router_store
                    .find_payment_intent_by_merchant_reference_id_profile_id(
                        merchant_reference_id,
                        profile_id,
                        merchant_key_store,
                        storage_scheme,
                    )
                    .await
            }
            MerchantStorageScheme::RedisKv => {
                let lookup_id = format!(
                    "pi_merchant_reference_{}_{}",
                    profile_id.get_string_repr(),
                    merchant_reference_id.get_string_repr()
                );

                let lookup = fallback_reverse_lookup_not_found!(
                    self.get_lookup_by_lookup_id(&lookup_id, storage_scheme.inner())
                        .await,
                    self.router_store
                        .find_payment_intent_by_merchant_reference_id_profile_id(
                            merchant_reference_id,
                            profile_id,
                            merchant_key_store,
                            storage_scheme,
                        )
                        .await
                );

                let key = PartitionKey::CombinationKey {
                    combination: &lookup.pk_id,
                };

                let database_call = || async {
                    let conn = pg_connection_read(self).await?;
                    DieselPaymentIntent::find_by_merchant_reference_id_profile_id(
                        &conn,
                        merchant_reference_id,
                        profile_id,
                    )
                    .await
                    .map_err(|er| {
                        let new_err = diesel_error_to_data_error(*er.current_context());
                        er.change_context(new_err)
                    })
                };

                let diesel_payment_intent = Box::pin(utils::try_redis_get_else_try_database_get(
                    async {
                        Box::pin(kv_wrapper::<DieselPaymentIntent, _, _>(
                            self,
                            KvOperation::<DieselPaymentIntent>::HGet(&lookup.sk_id),
                            key,
                        ))
                        .await?
                        .try_into_hget()
                    },
                    database_call,
                ))
                .await?;

                let merchant_id = diesel_payment_intent.merchant_id.clone();

                PaymentIntent::convert_back(
                    self.get_keymanager_state()
                        .attach_printable("Missing KeyManagerState")?,
                    diesel_payment_intent,
                    merchant_key_store.key.get_inner(),
                    merchant_id.into(),
                )
                .await
                .change_context(StorageError::DecryptionError)
            }
        }
    }
}

#[cfg(any(feature = "postgres", feature = "mongodb"))]
#[async_trait::async_trait]
impl<T: DatabaseStore> PaymentIntentInterface for crate::RouterStore<T> {
    type Error = StorageError;
    #[instrument(skip_all)]
    async fn insert_payment_intent(
        &self,
        payment_intent: PaymentIntent,
        merchant_key_store: &ProcessorKeyStore,
        _storage_scheme: ProcessorStorageScheme,
    ) -> error_stack::Result<PaymentIntent, StorageError> {
        let conn = pg_connection_write(self).await?;
        let diesel_payment_intent = Box::pin(
            payment_intent
                .construct_new()
                .await
                .change_context(StorageError::EncryptionError)?
                .insert(&conn),
        )
        .await
        .map_err(|er| {
            let new_err = diesel_error_to_data_error(*er.current_context());
            er.change_context(new_err)
        })?;

        PaymentIntent::convert_back(
            self.get_keymanager_state()
                .attach_printable("Missing KeyManagerState")?,
            diesel_payment_intent,
            merchant_key_store.key.get_inner(),
            merchant_key_store.merchant_id.clone().into(),
        )
        .await
        .change_context(StorageError::DecryptionError)
    }

    #[cfg(feature = "v1")]
    #[instrument(skip_all)]
    async fn update_payment_intent(
        &self,
        this: PaymentIntent,
        payment_intent: PaymentIntentUpdate,
        merchant_key_store: &ProcessorKeyStore,
        _storage_scheme: ProcessorStorageScheme,
    ) -> error_stack::Result<PaymentIntent, StorageError> {
        let conn = pg_connection_write(self).await?;
        let diesel_payment_intent_update = DieselPaymentIntentUpdate::from(payment_intent);

        let diesel_payment_intent = Box::pin(
            this.convert()
                .await
                .change_context(StorageError::EncryptionError)?
                .update(&conn, diesel_payment_intent_update),
        )
        .await
        .map_err(|er| {
            let new_err = diesel_error_to_data_error(*er.current_context());
            er.change_context(new_err)
        })?;

        PaymentIntent::convert_back(
            self.get_keymanager_state()
                .attach_printable("Missing KeyManagerState")?,
            diesel_payment_intent,
            merchant_key_store.key.get_inner(),
            merchant_key_store.merchant_id.clone().into(),
        )
        .await
        .change_context(StorageError::DecryptionError)
    }

    #[cfg(feature = "v2")]
    #[instrument(skip_all)]
    async fn update_payment_intent(
        &self,
        this: PaymentIntent,
        payment_intent: PaymentIntentUpdate,
        merchant_key_store: &ProcessorKeyStore,
        _storage_scheme: ProcessorStorageScheme,
    ) -> error_stack::Result<PaymentIntent, StorageError> {
        let conn = pg_connection_write(self).await?;
        let diesel_payment_intent_update = PaymentIntentUpdateInternal::try_from(payment_intent)
            .change_context(StorageError::DeserializationFailed)?;
        let diesel_payment_intent = Box::pin(
            this.convert()
                .await
                .change_context(StorageError::EncryptionError)?
                .update(&conn, diesel_payment_intent_update),
        )
        .await
        .map_err(|er| {
            let new_err = diesel_error_to_data_error(*er.current_context());
            er.change_context(new_err)
        })?;

        PaymentIntent::convert_back(
            self.get_keymanager_state()
                .attach_printable("Missing KeyManagerState")?,
            diesel_payment_intent,
            merchant_key_store.key.get_inner(),
            merchant_key_store.merchant_id.clone().into(),
        )
        .await
        .change_context(StorageError::DecryptionError)
    }

    #[cfg(feature = "v1")]
    #[instrument(skip_all)]
    async fn find_payment_intent_by_payment_id_processor_merchant_id(
        &self,
        payment_id: &common_utils::id_type::PaymentId,
        processor_merchant_id: &ProcessorMerchantId,
        merchant_key_store: &ProcessorKeyStore,
        _storage_scheme: ProcessorStorageScheme,
    ) -> error_stack::Result<PaymentIntent, StorageError> {
        let conn = pg_connection_read(self).await?;

        DieselPaymentIntent::find_by_payment_id_processor_merchant_id(
            &conn,
            payment_id,
            processor_merchant_id,
        )
        .await
        .map_err(|er| {
            let new_err = diesel_error_to_data_error(*er.current_context());
            er.change_context(new_err)
        })
        .async_and_then(|diesel_payment_intent| async {
            PaymentIntent::convert_back(
                self.get_keymanager_state()
                    .attach_printable("Missing KeyManagerState")?,
                diesel_payment_intent,
                merchant_key_store.key.get_inner(),
                merchant_key_store.merchant_id.clone().into(),
            )
            .await
            .change_context(StorageError::DecryptionError)
        })
        .await
    }

    #[cfg(feature = "v1")]
    #[instrument(skip_all)]
    async fn find_payment_intent_by_payment_id_processor_merchant_id_profile_id(
        &self,
        payment_id: &common_utils::id_type::PaymentId,
        processor_merchant_id: &ProcessorMerchantId,
        profile_id: &common_utils::id_type::ProfileId,
        merchant_key_store: &ProcessorKeyStore,
        _storage_scheme: ProcessorStorageScheme,
    ) -> error_stack::Result<PaymentIntent, StorageError> {
        let conn = pg_connection_read(self).await?;
        DieselPaymentIntent::find_by_payment_id_processor_merchant_id_profile_id(
            &conn,
            payment_id,
            processor_merchant_id,
            profile_id,
        )
        .await
        .map_err(|error| {
            let context = diesel_error_to_data_error(*error.current_context());
            error.change_context(context)
        })
        .async_and_then(|payment_intent| async {
            PaymentIntent::convert_back(
                self.get_keymanager_state()
                    .attach_printable("Missing KeyManagerState")?,
                payment_intent,
                merchant_key_store.key.get_inner(),
                merchant_key_store.merchant_id.clone().into(),
            )
            .await
            .change_context(StorageError::DecryptionError)
        })
        .await
    }

    #[cfg(feature = "v2")]
    #[instrument(skip_all)]
    async fn find_payment_intent_by_id(
        &self,
        id: &common_utils::id_type::GlobalPaymentId,
        merchant_key_store: &ProcessorKeyStore,
        _storage_scheme: ProcessorStorageScheme,
    ) -> error_stack::Result<PaymentIntent, StorageError> {
        let conn = pg_connection_read(self).await?;
        let diesel_payment_intent = DieselPaymentIntent::find_by_global_id(&conn, id)
            .await
            .map_err(|er| {
                let new_err = diesel_error_to_data_error(*er.current_context());
                er.change_context(new_err)
            })?;

        let merchant_id = diesel_payment_intent.merchant_id.clone();

        PaymentIntent::convert_back(
            self.get_keymanager_state()
                .attach_printable("Missing KeyManagerState")?,
            diesel_payment_intent,
            merchant_key_store.key.get_inner(),
            merchant_id.to_owned().into(),
        )
        .await
        .change_context(StorageError::DecryptionError)
    }

    #[cfg(feature = "v2")]
    #[instrument(skip_all)]
    async fn find_payment_intent_by_merchant_reference_id_profile_id(
        &self,
        merchant_reference_id: &common_utils::id_type::PaymentReferenceId,
        profile_id: &common_utils::id_type::ProfileId,
        merchant_key_store: &ProcessorKeyStore,
        _storage_scheme: &ProcessorStorageScheme,
    ) -> error_stack::Result<PaymentIntent, StorageError> {
        let conn = pg_connection_read(self).await?;
        let diesel_payment_intent = DieselPaymentIntent::find_by_merchant_reference_id_profile_id(
            &conn,
            merchant_reference_id,
            profile_id,
        )
        .await
        .map_err(|er| {
            let new_err = diesel_error_to_data_error(*er.current_context());
            er.change_context(new_err)
        })?;
        let merchant_id = diesel_payment_intent.merchant_id.clone();

        PaymentIntent::convert_back(
            self.get_keymanager_state()
                .attach_printable("Missing KeyManagerState")?,
            diesel_payment_intent,
            merchant_key_store.key.get_inner(),
            merchant_id.to_owned().into(),
        )
        .await
        .change_context(StorageError::DecryptionError)
    }

    #[cfg(all(feature = "v1", feature = "olap"))]
    #[instrument(skip_all)]
    async fn filter_payment_intent_by_constraints(
        &self,
        processor_merchant_id: &ProcessorMerchantId,
        filters: &PaymentIntentFetchConstraints,
        merchant_key_store: &ProcessorKeyStore,
        storage_scheme: ProcessorStorageScheme,
    ) -> error_stack::Result<Vec<PaymentIntent>, StorageError> {
        use futures::{future::try_join_all, FutureExt};

        let conn = connection::pg_connection_read(self).await?;

        use diesel_models::backend::schema::payment_intent::dsl as pi;

        // Built from backend columns, so the same condition runs on Postgres and MongoDB.
        let mut predicate = pi::processor_merchant_id
            .eq(processor_merchant_id.inner().to_owned())
            .boxed();
        let mut page = (None, None);

        match filters {
            PaymentIntentFetchConstraints::Single {
                payment_intent_id,
                profile_id,
            } => {
                predicate = predicate
                    .and(pi::payment_id.eq(payment_intent_id.to_owned()))
                    .boxed();
                if let Some(profile_ids) = profile_id {
                    predicate = predicate
                        .and(pi::profile_id.eq_any(profile_ids.clone()))
                        .boxed();
                }
            }
            PaymentIntentFetchConstraints::List(params) => {
                if let Some(customer_id) = &params.customer_id {
                    predicate = predicate
                        .and(pi::customer_id.eq(customer_id.clone()))
                        .boxed();
                }
                if let Some(profile_id) = &params.profile_id {
                    predicate = predicate
                        .and(pi::profile_id.eq_any(profile_id.clone()))
                        .boxed();
                }

                let starting_at = match (params.starting_at, &params.starting_after_id) {
                    (Some(starting_at), _) => Some(starting_at),
                    (None, Some(starting_after_id)) => Some(
                        // TODO: Fetch partial columns for this query since we only need some columns
                        self.find_payment_intent_by_payment_id_processor_merchant_id(
                            starting_after_id,
                            processor_merchant_id,
                            merchant_key_store,
                            storage_scheme,
                        )
                        .await?
                        .created_at,
                    ),
                    (None, None) => None,
                };
                if let Some(starting_at) = starting_at {
                    predicate = predicate.and(pi::created_at.ge(starting_at)).boxed();
                }

                let ending_at = match (params.ending_at, &params.ending_before_id) {
                    (Some(ending_at), _) => Some(ending_at),
                    (None, Some(ending_before_id)) => Some(
                        // TODO: Fetch partial columns for this query since we only need some columns
                        self.find_payment_intent_by_payment_id_processor_merchant_id(
                            ending_before_id,
                            processor_merchant_id,
                            merchant_key_store,
                            storage_scheme,
                        )
                        .await?
                        .created_at,
                    ),
                    (None, None) => None,
                };
                if let Some(ending_at) = ending_at {
                    predicate = predicate.and(pi::created_at.le(ending_at)).boxed();
                }

                if let Some(currency) = &params.currency {
                    predicate = predicate.and(pi::currency.eq_any(currency.clone())).boxed();
                }

                if let Some(status) = &params.status {
                    predicate = predicate.and(pi::status.eq_any(status.clone())).boxed();
                }

                page = (Some(params.limit.as_i64()), Some(params.offset.as_i64()));
            }
        }
        let keymanager_state = self
            .get_keymanager_state()
            .attach_printable("Missing KeyManagerState")?;
        DieselPaymentIntent::filter_ordered(&conn, predicate, pi::created_at.desc(), page.0, page.1)
            .await
            .map(|payment_intents| {
                try_join_all(payment_intents.into_iter().map(|diesel_payment_intent| {
                    PaymentIntent::convert_back(
                        keymanager_state,
                        diesel_payment_intent,
                        merchant_key_store.key.get_inner(),
                        merchant_key_store.merchant_id.clone().into(),
                    )
                }))
                .map(|join_result| join_result.change_context(StorageError::DecryptionError))
            })
            .map_err(|er| {
                error_stack::report!(StorageError::from(er))
                    .attach_printable("Error filtering payment records")
            })?
            .await
    }

    #[cfg(all(feature = "v1", feature = "olap"))]
    #[instrument(skip_all)]
    async fn get_filtered_payment_intents_attempt_for_platform(
        &self,
        provider_merchant_id: &ProviderMerchantId,
        filters: &PaymentIntentFetchConstraints,
    ) -> error_stack::Result<
        Vec<(
            DieselPaymentIntent,
            diesel_models::payment_attempt::PaymentAttempt,
        )>,
        StorageError,
    > {
        let conn = connection::pg_connection_read(self).await?;

        #[cfg(feature = "mongodb")]
        if conn.is_mongo() {
            let (intent, attempt) = mongo_list::platform(provider_merchant_id, filters);
            let (order, limit, offset) = match filters {
                PaymentIntentFetchConstraints::Single { .. } => (None, None, None),
                PaymentIntentFetchConstraints::List(params) => (
                    Some(mongo_list::order(&params.order, true)),
                    Some(params.limit.as_i64()),
                    Some(params.offset.as_i64()),
                ),
            };
            return DieselPaymentIntent::filter_with_active_attempts_on_mongo(
                &conn, intent, attempt, order, limit, offset,
            )
            .await
            .map_err(|er| {
                error_stack::report!(StorageError::from(er))
                    .attach_printable("Error filtering platform payment records")
            });
        }

        #[cfg(feature = "postgres")]
        {
            let mut query = diesel_models::list::into_boxed_list(
                <DieselPaymentIntent as HasTable>::table()
                    .inner_join(
                        payment_attempt_schema::table
                            .on(pa_dsl::attempt_id.eq(pi_dsl::active_attempt_id)),
                    )
                    .filter(pi_dsl::merchant_id.eq(provider_merchant_id.inner().to_owned()))
                    .filter(pa_dsl::merchant_id.eq(provider_merchant_id.inner().to_owned())),
            );

            query = match filters {
                PaymentIntentFetchConstraints::Single {
                    payment_intent_id,
                    profile_id,
                } => {
                    query = query.filter(pi_dsl::payment_id.eq(payment_intent_id.to_owned()));
                    if let Some(profile_ids) = profile_id {
                        query = query.filter(pi_dsl::profile_id.eq_any(profile_ids.clone()));
                    }
                    query
                }
                PaymentIntentFetchConstraints::List(params) => {
                    query = match params.order {
                        Order {
                            on: SortOn::Amount,
                            by: SortBy::Asc,
                        } => query.order(pi_dsl::amount.asc()),
                        Order {
                            on: SortOn::Amount,
                            by: SortBy::Desc,
                        } => query.order(pi_dsl::amount.desc()),
                        Order {
                            on: SortOn::Created,
                            by: SortBy::Asc,
                        } => query.order(pi_dsl::created_at.asc()),
                        Order {
                            on: SortOn::Created,
                            by: SortBy::Desc,
                        } => query.order(pi_dsl::created_at.desc()),
                        Order {
                            on: SortOn::Modified,
                            by: SortBy::Asc,
                        } => query.order(pi_dsl::modified_at.asc()),
                        Order {
                            on: SortOn::Modified,
                            by: SortBy::Desc,
                        } => query.order(pi_dsl::modified_at.desc()),
                        Order {
                            on: SortOn::AttemptCount,
                            by: SortBy::Asc,
                        } => query.order(pi_dsl::attempt_count.asc()),
                        Order {
                            on: SortOn::AttemptCount,
                            by: SortBy::Desc,
                        } => query.order(pi_dsl::attempt_count.desc()),
                    };

                    query =
                        diesel_models::list::apply_pagination(query, params.limit, params.offset);

                    if let Some(processor_merchant_id) = &params.processor_merchant_id {
                        query = query.filter(
                            pi_dsl::processor_merchant_id.eq_any(processor_merchant_id.clone()),
                        );
                    }
                    if let Some(customer_id) = &params.customer_id {
                        query = query.filter(pi_dsl::customer_id.eq(customer_id.clone()));
                    }
                    if let Some(merchant_order_reference_id) = &params.merchant_order_reference_id {
                        query = query.filter(
                            pi_dsl::merchant_order_reference_id
                                .eq(merchant_order_reference_id.clone()),
                        );
                    }
                    if let Some(profile_id) = &params.profile_id {
                        query = query.filter(pi_dsl::profile_id.eq_any(profile_id.clone()));
                    }
                    if let Some(starting_at) = params.starting_at {
                        query = query.filter(pi_dsl::created_at.ge(starting_at));
                    }
                    if let Some(ending_at) = params.ending_at {
                        query = query.filter(pi_dsl::created_at.le(ending_at));
                    }
                    query = match params.amount_filter {
                        Some(AmountFilter {
                            start_amount: Some(start),
                            end_amount: Some(end),
                        }) => query.filter(pi_dsl::amount.between(start, end)),
                        Some(AmountFilter {
                            start_amount: Some(start),
                            end_amount: None,
                        }) => query.filter(pi_dsl::amount.ge(start)),
                        Some(AmountFilter {
                            start_amount: None,
                            end_amount: Some(end),
                        }) => query.filter(pi_dsl::amount.le(end)),
                        _ => query,
                    };
                    if let Some(currency) = &params.currency {
                        query = query.filter(pi_dsl::currency.eq_any(currency.clone()));
                    }
                    if let Some(status) = &params.status {
                        query = query.filter(pi_dsl::status.eq_any(status.clone()));
                    }
                    if let Some(connector) = &params.connector {
                        let connectors = connector
                            .iter()
                            .map(|connector| connector.to_string())
                            .collect::<Vec<String>>();
                        query = query.filter(pa_dsl::connector.eq_any(connectors));
                    }
                    if let Some(payment_method) = &params.payment_method {
                        query = query.filter(pa_dsl::payment_method.eq_any(payment_method.clone()));
                    }
                    if let Some(payment_method_type) = &params.payment_method_type {
                        query = query.filter(
                            pa_dsl::payment_method_type.eq_any(payment_method_type.clone()),
                        );
                    }
                    if let Some(authentication_type) = &params.authentication_type {
                        query = query.filter(
                            pa_dsl::authentication_type.eq_any(authentication_type.clone()),
                        );
                    }
                    if let Some(merchant_connector_id) = &params.merchant_connector_id {
                        query = query.filter(
                            pa_dsl::merchant_connector_id.eq_any(merchant_connector_id.clone()),
                        );
                    }
                    if let Some(card_network) = &params.card_network {
                        query = query.filter(pa_dsl::card_network.eq_any(card_network.clone()));
                    }
                    if let Some(card_discovery) = &params.card_discovery {
                        query = query.filter(pa_dsl::card_discovery.eq_any(card_discovery.clone()));
                    }

                    query
                }
            };

            conn.track_get_results::<<DieselPaymentIntent as HasTable>::Table, _, (
                DieselPaymentIntent,
                diesel_models::payment_attempt::PaymentAttempt,
            )>(db_metrics::DatabaseOperation::Filter, query)
                .await
                .map_err(|er| {
                    error_stack::report!(StorageError::from(er))
                        .attach_printable("Error filtering platform payment records")
                })
        }
        #[cfg(not(feature = "postgres"))]
        Err(
            error_stack::report!(StorageError::DatabaseConnectionError).attach_printable(
                "this build has no Postgres; the query was expected to run on MongoDB",
            ),
        )
    }

    #[cfg(all(feature = "v1", feature = "olap"))]
    #[instrument(skip_all)]
    async fn get_payment_intents_attempt_count_for_platform(
        &self,
        provider_merchant_id: &ProviderMerchantId,
        filters: &PaymentIntentFetchConstraints,
    ) -> error_stack::Result<i64, StorageError> {
        let conn = connection::pg_connection_read(self).await?;

        #[cfg(feature = "mongodb")]
        if conn.is_mongo() {
            let (intent, attempt) = mongo_list::platform(provider_merchant_id, filters);
            return DieselPaymentIntent::count_with_active_attempts_on_mongo(
                &conn, intent, attempt,
            )
            .await
            .map_err(|er| {
                error_stack::report!(StorageError::from(er))
                    .attach_printable("Error counting platform payment records")
            });
        }

        #[cfg(feature = "postgres")]
        {
            let mut query = diesel_models::list::into_boxed_list(
                <DieselPaymentIntent as HasTable>::table()
                    .inner_join(
                        payment_attempt_schema::table
                            .on(pa_dsl::attempt_id.eq(pi_dsl::active_attempt_id)),
                    )
                    .count()
                    .filter(pi_dsl::merchant_id.eq(provider_merchant_id.inner().to_owned()))
                    .filter(pa_dsl::merchant_id.eq(provider_merchant_id.inner().to_owned())),
            );

            query = match filters {
                PaymentIntentFetchConstraints::Single {
                    payment_intent_id,
                    profile_id,
                } => {
                    query = query.filter(pi_dsl::payment_id.eq(payment_intent_id.to_owned()));
                    if let Some(profile_ids) = profile_id {
                        query = query.filter(pi_dsl::profile_id.eq_any(profile_ids.clone()));
                    }
                    query
                }
                PaymentIntentFetchConstraints::List(params) => {
                    if let Some(processor_merchant_id) = &params.processor_merchant_id {
                        query = query.filter(
                            pi_dsl::processor_merchant_id.eq_any(processor_merchant_id.clone()),
                        );
                    }
                    if let Some(customer_id) = &params.customer_id {
                        query = query.filter(pi_dsl::customer_id.eq(customer_id.clone()));
                    }
                    if let Some(merchant_order_reference_id) = &params.merchant_order_reference_id {
                        query = query.filter(
                            pi_dsl::merchant_order_reference_id
                                .eq(merchant_order_reference_id.clone()),
                        );
                    }
                    if let Some(profile_id) = &params.profile_id {
                        query = query.filter(pi_dsl::profile_id.eq_any(profile_id.clone()));
                    }
                    if let Some(starting_at) = params.starting_at {
                        query = query.filter(pi_dsl::created_at.ge(starting_at));
                    }
                    if let Some(ending_at) = params.ending_at {
                        query = query.filter(pi_dsl::created_at.le(ending_at));
                    }
                    query = match params.amount_filter {
                        Some(AmountFilter {
                            start_amount: Some(start),
                            end_amount: Some(end),
                        }) => query.filter(pi_dsl::amount.between(start, end)),
                        Some(AmountFilter {
                            start_amount: Some(start),
                            end_amount: None,
                        }) => query.filter(pi_dsl::amount.ge(start)),
                        Some(AmountFilter {
                            start_amount: None,
                            end_amount: Some(end),
                        }) => query.filter(pi_dsl::amount.le(end)),
                        _ => query,
                    };
                    if let Some(currency) = &params.currency {
                        query = query.filter(pi_dsl::currency.eq_any(currency.clone()));
                    }
                    if let Some(status) = &params.status {
                        query = query.filter(pi_dsl::status.eq_any(status.clone()));
                    }
                    if let Some(connector) = &params.connector {
                        let connectors = connector
                            .iter()
                            .map(|connector| connector.to_string())
                            .collect::<Vec<String>>();
                        query = query.filter(pa_dsl::connector.eq_any(connectors));
                    }
                    if let Some(payment_method) = &params.payment_method {
                        query = query.filter(pa_dsl::payment_method.eq_any(payment_method.clone()));
                    }
                    if let Some(payment_method_type) = &params.payment_method_type {
                        query = query.filter(
                            pa_dsl::payment_method_type.eq_any(payment_method_type.clone()),
                        );
                    }
                    if let Some(authentication_type) = &params.authentication_type {
                        query = query.filter(
                            pa_dsl::authentication_type.eq_any(authentication_type.clone()),
                        );
                    }
                    if let Some(merchant_connector_id) = &params.merchant_connector_id {
                        query = query.filter(
                            pa_dsl::merchant_connector_id.eq_any(merchant_connector_id.clone()),
                        );
                    }
                    if let Some(card_network) = &params.card_network {
                        query = query.filter(pa_dsl::card_network.eq_any(card_network.clone()));
                    }
                    if let Some(card_discovery) = &params.card_discovery {
                        query = query.filter(pa_dsl::card_discovery.eq_any(card_discovery.clone()));
                    }
                    query
                }
            };

            conn.track_get_result::<<DieselPaymentIntent as HasTable>::Table, _, i64>(
                db_metrics::DatabaseOperation::Count,
                query,
            )
            .await
            .map_err(|er| {
                error_stack::report!(StorageError::from(er))
                    .attach_printable("Error counting platform payment records")
            })
        }
        #[cfg(not(feature = "postgres"))]
        Err(
            error_stack::report!(StorageError::DatabaseConnectionError).attach_printable(
                "this build has no Postgres; the query was expected to run on MongoDB",
            ),
        )
    }

    #[cfg(all(feature = "v1", feature = "olap"))]
    #[instrument(skip_all)]
    async fn filter_payment_intents_by_time_range_constraints(
        &self,
        processor_merchant_id: &ProcessorMerchantId,
        time_range: &common_utils::types::TimeRange,
        merchant_key_store: &ProcessorKeyStore,
        storage_scheme: ProcessorStorageScheme,
    ) -> error_stack::Result<Vec<PaymentIntent>, StorageError> {
        // TODO: Remove this redundant function
        let payment_filters = (*time_range).into();
        self.filter_payment_intent_by_constraints(
            processor_merchant_id,
            &payment_filters,
            merchant_key_store,
            storage_scheme,
        )
        .await
    }

    #[cfg(feature = "olap")]
    #[instrument(skip_all)]
    async fn get_intent_status_with_count(
        &self,
        processor_merchant_id: &ProcessorMerchantId,
        profile_id_list: Option<Vec<common_utils::id_type::ProfileId>>,
        time_range: &common_utils::types::TimeRange,
    ) -> error_stack::Result<Vec<(common_enums::IntentStatus, i64)>, StorageError> {
        let conn = connection::pg_connection_read(self).await?;

        #[cfg(feature = "v1")]
        use diesel_models::backend::schema::payment_intent::dsl as pi;
        #[cfg(feature = "v2")]
        use diesel_models::backend::schema_v2::payment_intent::dsl as pi;

        let mut predicate = pi::processor_merchant_id
            .eq(processor_merchant_id.inner().to_owned())
            .boxed();
        if let Some(profile_id) = profile_id_list {
            predicate = predicate.and(pi::profile_id.eq_any(profile_id)).boxed();
        }
        predicate = predicate
            .and(pi::created_at.ge(time_range.start_time))
            .boxed();
        if let Some(end_time) = time_range.end_time {
            predicate = predicate.and(pi::created_at.le(end_time)).boxed();
        }
        DieselPaymentIntent::count_grouped(&conn, predicate)
            .await
            .map_err(|er| {
                error_stack::report!(StorageError::from(er))
                    .attach_printable("Error filtering payment records")
            })
    }

    #[cfg(all(feature = "v1", feature = "olap"))]
    #[instrument(skip_all)]
    async fn get_filtered_payment_intents_attempt(
        &self,
        processor_merchant_id: &ProcessorMerchantId,
        constraints: &PaymentIntentFetchConstraints,
        merchant_key_store: &ProcessorKeyStore,
        storage_scheme: ProcessorStorageScheme,
    ) -> error_stack::Result<Vec<(PaymentIntent, PaymentAttempt)>, StorageError> {
        let conn = connection::pg_connection_read(self).await?;
        let keymanager_state = self
            .get_keymanager_state()
            .attach_printable("Missing KeyManagerState")?;
        let convert = |results: Vec<(
            DieselPaymentIntent,
            diesel_models::payment_attempt::PaymentAttempt,
        )>| {
            try_join_all(results.into_iter().map(|(pi, pa)| async {
                use crate::behaviour::Conversion;

                let payment_intent = PaymentIntent::convert_back(
                    keymanager_state,
                    pi,
                    merchant_key_store.key.get_inner(),
                    processor_merchant_id.inner().to_owned().into(),
                )
                .await
                .change_context(StorageError::DecryptionError)?;

                let payment_attempt = PaymentAttempt::convert_back(
                    keymanager_state,
                    pa,
                    merchant_key_store.key.get_inner(),
                    merchant_key_store.merchant_id.clone().into(),
                )
                .await
                .change_context(StorageError::DecryptionError)?;

                Ok::<_, error_stack::Report<StorageError>>((payment_intent, payment_attempt))
            }))
        };

        #[cfg(feature = "mongodb")]
        if conn.is_mongo() {
            use diesel_models::backend::schema::{
                payment_attempt::dsl as pa, payment_intent::dsl as pi,
            };

            let intent = pi::processor_merchant_id
                .eq(processor_merchant_id.inner().to_owned())
                .boxed();
            // Ensure merchant_ids match, as different merchants can share payment/attempt IDs.
            let attempt = pa::processor_merchant_id
                .eq(processor_merchant_id.inner().to_owned())
                .boxed();
            let (intent, attempt, order, limit, offset) = match constraints {
                PaymentIntentFetchConstraints::Single {
                    payment_intent_id,
                    profile_id,
                } => (
                    mongo_list::single(intent, payment_intent_id, profile_id),
                    attempt,
                    None,
                    None,
                    None,
                ),
                PaymentIntentFetchConstraints::List(params) => {
                    let starting_at = match (params.starting_at, &params.starting_after_id) {
                        (Some(starting_at), _) => Some(starting_at),
                        (None, Some(starting_after_id)) => Some(
                            self.find_payment_intent_by_payment_id_processor_merchant_id(
                                starting_after_id,
                                processor_merchant_id,
                                merchant_key_store,
                                storage_scheme,
                            )
                            .await?
                            .created_at,
                        ),
                        (None, None) => None,
                    };
                    let ending_at = match (params.ending_at, &params.ending_before_id) {
                        (Some(ending_at), _) => Some(ending_at),
                        (None, Some(ending_before_id)) => Some(
                            self.find_payment_intent_by_payment_id_processor_merchant_id(
                                ending_before_id,
                                processor_merchant_id,
                                merchant_key_store,
                                storage_scheme,
                            )
                            .await?
                            .created_at,
                        ),
                        (None, None) => None,
                    };
                    let mut intent = intent;
                    if let Some(starting_at) = starting_at {
                        intent = intent.and(pi::created_at.ge(starting_at)).boxed();
                    }
                    if let Some(ending_at) = ending_at {
                        intent = intent.and(pi::created_at.le(ending_at)).boxed();
                    }
                    let (intent, attempt) = mongo_list::list(intent, attempt, params);
                    // `Modified` sorts by `created_at` here, as on Postgres.
                    (
                        intent,
                        attempt,
                        Some(mongo_list::order(&params.order, false)),
                        Some(params.limit.as_i64()),
                        Some(params.offset.as_i64()),
                    )
                }
            };
            let results = DieselPaymentIntent::filter_with_active_attempts_on_mongo(
                &conn, intent, attempt, order, limit, offset,
            )
            .await
            .map_err(|er| {
                error_stack::report!(StorageError::from(er))
                    .attach_printable("Error filtering payment records")
            })?;
            return convert(results).await;
        }

        #[cfg(feature = "postgres")]
        {
            let mut query = diesel_models::list::into_boxed_list(
                DieselPaymentIntent::table()
                    .filter(
                        pi_dsl::processor_merchant_id.eq(processor_merchant_id.inner().to_owned()),
                    )
                    .inner_join(
                        payment_attempt_schema::table
                            .on(pa_dsl::attempt_id.eq(pi_dsl::active_attempt_id)),
                    )
                    // Ensure merchant_ids match, as different merchants can share payment/attempt IDs.
                    .filter(
                        pa_dsl::processor_merchant_id.eq(processor_merchant_id.inner().to_owned()),
                    ),
            );

            query = match constraints {
                PaymentIntentFetchConstraints::Single {
                    payment_intent_id,
                    profile_id,
                } => {
                    query = query.filter(pi_dsl::payment_id.eq(payment_intent_id.to_owned()));
                    if let Some(profile_ids) = profile_id {
                        query = query.filter(pi_dsl::profile_id.eq_any(profile_ids.clone()));
                    }
                    query
                }
                PaymentIntentFetchConstraints::List(params) => {
                    query = match params.order {
                        Order {
                            on: SortOn::Amount,
                            by: SortBy::Asc,
                        } => query.order(pi_dsl::amount.asc()),
                        Order {
                            on: SortOn::Amount,
                            by: SortBy::Desc,
                        } => query.order(pi_dsl::amount.desc()),
                        Order {
                            on: SortOn::Created | SortOn::Modified,
                            by: SortBy::Asc,
                        } => query.order(pi_dsl::created_at.asc()),
                        Order {
                            on: SortOn::Created | SortOn::Modified,
                            by: SortBy::Desc,
                        } => query.order(pi_dsl::created_at.desc()),
                        Order {
                            on: SortOn::AttemptCount,
                            by: SortBy::Asc,
                        } => query.order(pi_dsl::attempt_count.asc()),
                        Order {
                            on: SortOn::AttemptCount,
                            by: SortBy::Desc,
                        } => query.order(pi_dsl::attempt_count.desc()),
                    };

                    if let Some(customer_id) = &params.customer_id {
                        query = query.filter(pi_dsl::customer_id.eq(customer_id.clone()));
                    }

                    if let Some(merchant_order_reference_id) = &params.merchant_order_reference_id {
                        query = query.filter(
                            pi_dsl::merchant_order_reference_id
                                .eq(merchant_order_reference_id.clone()),
                        )
                    }

                    if let Some(profile_id) = &params.profile_id {
                        query = query.filter(pi_dsl::profile_id.eq_any(profile_id.clone()));
                    }

                    query = match (params.starting_at, &params.starting_after_id) {
                        (Some(starting_at), _) => query.filter(pi_dsl::created_at.ge(starting_at)),
                        (None, Some(starting_after_id)) => {
                            // TODO: Fetch partial columns for this query since we only need some columns
                            let starting_at = self
                                .find_payment_intent_by_payment_id_processor_merchant_id(
                                    starting_after_id,
                                    processor_merchant_id,
                                    merchant_key_store,
                                    storage_scheme,
                                )
                                .await?
                                .created_at;
                            query.filter(pi_dsl::created_at.ge(starting_at))
                        }
                        (None, None) => query,
                    };

                    query = match (params.ending_at, &params.ending_before_id) {
                        (Some(ending_at), _) => query.filter(pi_dsl::created_at.le(ending_at)),
                        (None, Some(ending_before_id)) => {
                            // TODO: Fetch partial columns for this query since we only need some columns
                            let ending_at = self
                                .find_payment_intent_by_payment_id_processor_merchant_id(
                                    ending_before_id,
                                    processor_merchant_id,
                                    merchant_key_store,
                                    storage_scheme,
                                )
                                .await?
                                .created_at;
                            query.filter(pi_dsl::created_at.le(ending_at))
                        }
                        (None, None) => query,
                    };

                    query = match params.amount_filter {
                        Some(AmountFilter {
                            start_amount: Some(start),
                            end_amount: Some(end),
                        }) => query.filter(pi_dsl::amount.between(start, end)),
                        Some(AmountFilter {
                            start_amount: Some(start),
                            end_amount: None,
                        }) => query.filter(pi_dsl::amount.ge(start)),
                        Some(AmountFilter {
                            start_amount: None,
                            end_amount: Some(end),
                        }) => query.filter(pi_dsl::amount.le(end)),
                        _ => query,
                    };

                    query = match &params.currency {
                        Some(currency) => query.filter(pi_dsl::currency.eq_any(currency.clone())),
                        None => query,
                    };

                    let connectors = params
                        .connector
                        .as_ref()
                        .map(|c| c.iter().map(|c| c.to_string()).collect::<Vec<String>>());

                    query = match connectors {
                        Some(connectors) => query.filter(pa_dsl::connector.eq_any(connectors)),
                        None => query,
                    };

                    query = match &params.status {
                        Some(status) => query.filter(pi_dsl::status.eq_any(status.clone())),
                        None => query,
                    };

                    query = match &params.payment_method {
                        Some(payment_method) => {
                            query.filter(pa_dsl::payment_method.eq_any(payment_method.clone()))
                        }
                        None => query,
                    };

                    query = match &params.payment_method_type {
                        Some(payment_method_type) => query.filter(
                            pa_dsl::payment_method_type.eq_any(payment_method_type.clone()),
                        ),
                        None => query,
                    };

                    query = match &params.authentication_type {
                        Some(authentication_type) => query.filter(
                            pa_dsl::authentication_type.eq_any(authentication_type.clone()),
                        ),
                        None => query,
                    };

                    query = match &params.merchant_connector_id {
                        Some(merchant_connector_id) => query.filter(
                            pa_dsl::merchant_connector_id.eq_any(merchant_connector_id.clone()),
                        ),
                        None => query,
                    };

                    if let Some(card_network) = &params.card_network {
                        query = query.filter(pa_dsl::card_network.eq_any(card_network.clone()));
                    }

                    if let Some(card_discovery) = &params.card_discovery {
                        query = query.filter(pa_dsl::card_discovery.eq_any(card_discovery.clone()));
                    }

                    diesel_models::list::apply_pagination(query, params.limit, params.offset)
                }
            };

            conn.track_get_results::<<DieselPaymentIntent as HasTable>::Table, _, (
                DieselPaymentIntent,
                diesel_models::payment_attempt::PaymentAttempt,
            )>(db_metrics::DatabaseOperation::Filter, query)
                .await
                .async_map(convert)
                .await
                .map_err(|er| {
                    error_stack::report!(StorageError::from(er))
                        .attach_printable("Error filtering payment records")
                })?
        }
        #[cfg(not(feature = "postgres"))]
        Err(
            error_stack::report!(StorageError::DatabaseConnectionError).attach_printable(
                "this build has no Postgres; the query was expected to run on MongoDB",
            ),
        )
    }

    #[cfg(all(feature = "v2", feature = "olap"))]
    #[instrument(skip_all)]
    async fn get_filtered_payment_intents_attempt(
        &self,
        merchant_id: &ProcessorMerchantId,
        constraints: &PaymentIntentFetchConstraints,
        merchant_key_store: &ProcessorKeyStore,
        storage_scheme: ProcessorStorageScheme,
    ) -> error_stack::Result<Vec<(PaymentIntent, Option<PaymentAttempt>)>, StorageError> {
        use diesel::NullableExpressionMethods as _;
        use futures::{future::try_join_all, FutureExt};

        let conn = connection::pg_connection_read(self).await?;
        // Filtering on merchant_id for payment_attempt is not required for v2 as payment_attempt_ids are globally unique
        let mut query = diesel_models::list::into_boxed_list(
            DieselPaymentIntent::table()
                .filter(pi_dsl::merchant_id.eq(merchant_id.inner().to_owned()))
                .left_join(
                    payment_attempt_schema::table
                        .on(pi_dsl::active_attempt_id.eq(pa_dsl::id.nullable())),
                ),
        );

        query = match constraints {
            PaymentIntentFetchConstraints::List(params) => {
                query = match params.order {
                    Order {
                        on: SortOn::Amount,
                        by: SortBy::Asc,
                    } => query.order(pi_dsl::amount.asc()),
                    Order {
                        on: SortOn::Amount,
                        by: SortBy::Desc,
                    } => query.order(pi_dsl::amount.desc()),
                    Order {
                        on: SortOn::Created | SortOn::Modified,
                        by: SortBy::Asc,
                    } => query.order(pi_dsl::created_at.asc()),
                    Order {
                        on: SortOn::Created | SortOn::Modified,
                        by: SortBy::Desc,
                    } => query.order(pi_dsl::created_at.desc()),
                    Order {
                        on: SortOn::AttemptCount,
                        by: SortBy::Asc,
                    } => query.order(pi_dsl::attempt_count.asc()),
                    Order {
                        on: SortOn::AttemptCount,
                        by: SortBy::Desc,
                    } => query.order(pi_dsl::attempt_count.desc()),
                };

                if let Some(customer_id) = &params.customer_id {
                    query = query.filter(pi_dsl::customer_id.eq(customer_id.clone()));
                }

                if let Some(merchant_order_reference_id) = &params.merchant_order_reference_id {
                    query = query.filter(
                        pi_dsl::merchant_reference_id.eq(merchant_order_reference_id.clone()),
                    )
                }

                if let Some(profile_id) = &params.profile_id {
                    query = query.filter(pi_dsl::profile_id.eq(profile_id.clone()));
                }

                query = match (params.starting_at, &params.starting_after_id) {
                    (Some(starting_at), _) => query.filter(pi_dsl::created_at.ge(starting_at)),
                    (None, Some(starting_after_id)) => {
                        // TODO: Fetch partial columns for this query since we only need some columns
                        let starting_at = self
                            .find_payment_intent_by_id(
                                starting_after_id,
                                merchant_key_store,
                                storage_scheme,
                            )
                            .await?
                            .created_at;
                        query.filter(pi_dsl::created_at.ge(starting_at))
                    }
                    (None, None) => query,
                };

                query = match (params.ending_at, &params.ending_before_id) {
                    (Some(ending_at), _) => query.filter(pi_dsl::created_at.le(ending_at)),
                    (None, Some(ending_before_id)) => {
                        // TODO: Fetch partial columns for this query since we only need some columns
                        let ending_at = self
                            .find_payment_intent_by_id(
                                ending_before_id,
                                merchant_key_store,
                                storage_scheme,
                            )
                            .await?
                            .created_at;
                        query.filter(pi_dsl::created_at.le(ending_at))
                    }
                    (None, None) => query,
                };

                query = match params.amount_filter {
                    Some(AmountFilter {
                        start_amount: Some(start),
                        end_amount: Some(end),
                    }) => query.filter(pi_dsl::amount.between(start, end)),
                    Some(AmountFilter {
                        start_amount: Some(start),
                        end_amount: None,
                    }) => query.filter(pi_dsl::amount.ge(start)),
                    Some(AmountFilter {
                        start_amount: None,
                        end_amount: Some(end),
                    }) => query.filter(pi_dsl::amount.le(end)),
                    _ => query,
                };

                query = match &params.currency {
                    Some(currency) => query.filter(pi_dsl::currency.eq_any(currency.clone())),
                    None => query,
                };

                query = match &params.connector {
                    Some(connector) => query.filter(pa_dsl::connector.eq_any(connector.clone())),
                    None => query,
                };

                query = match &params.status {
                    Some(status) => query.filter(pi_dsl::status.eq_any(status.clone())),
                    None => query,
                };

                query = match &params.payment_method_type {
                    Some(payment_method_type) => query
                        .filter(pa_dsl::payment_method_type_v2.eq_any(payment_method_type.clone())),
                    None => query,
                };

                query = match &params.payment_method_subtype {
                    Some(payment_method_subtype) => query.filter(
                        pa_dsl::payment_method_subtype.eq_any(payment_method_subtype.clone()),
                    ),
                    None => query,
                };

                query = match &params.authentication_type {
                    Some(authentication_type) => query
                        .filter(pa_dsl::authentication_type.eq_any(authentication_type.clone())),
                    None => query,
                };

                query = match &params.merchant_connector_id {
                    Some(merchant_connector_id) => query.filter(
                        pa_dsl::merchant_connector_id.eq_any(merchant_connector_id.clone()),
                    ),
                    None => query,
                };

                if let Some(card_network) = &params.card_network {
                    query = query.filter(pa_dsl::card_network.eq_any(card_network.clone()));
                }

                if let Some(payment_id) = &params.payment_id {
                    query = query.filter(pi_dsl::id.eq(payment_id.clone()));
                }

                diesel_models::list::apply_pagination(query, params.limit, params.offset)
            }
        };

        let keymanager_state = self
            .get_keymanager_state()
            .attach_printable("Missing KeyManagerState")?;

        use crate::behaviour::Conversion;
        conn.track_get_results::<<DieselPaymentIntent as HasTable>::Table, _, (
            DieselPaymentIntent,
            Option<diesel_models::payment_attempt::PaymentAttempt>,
        )>(db_metrics::DatabaseOperation::Filter, query)
            .await
            .change_context(StorageError::DecryptionError)
            .async_and_then(|output| async {
                try_join_all(output.into_iter().map(
                    |(pi, pa): (_, Option<diesel_models::payment_attempt::PaymentAttempt>)| async {
                        let payment_intent = PaymentIntent::convert_back(
                            self.get_keymanager_state()
                                .attach_printable("Missing KeyManagerState")?,
                            pi,
                            merchant_key_store.key.get_inner(),
                            merchant_id.inner().to_owned().into(),
                        );
                        let payment_attempt = pa
                            .async_map(|val| {
                                PaymentAttempt::convert_back(
                                    keymanager_state,
                                    val,
                                    merchant_key_store.key.get_inner(),
                                    merchant_id.inner().to_owned().into(),
                                )
                            })
                            .map(|val| val.transpose());

                        let output = futures::try_join!(payment_intent, payment_attempt);
                        output.change_context(StorageError::DecryptionError)
                    },
                ))
                .await
            })
            .await
            .change_context(StorageError::DecryptionError)
    }

    #[cfg(all(feature = "v2", feature = "olap"))]
    #[instrument(skip_all)]
    async fn get_filtered_active_attempt_ids_for_total_count(
        &self,
        merchant_id: &ProcessorMerchantId,
        constraints: &PaymentIntentFetchConstraints,
        _storage_scheme: ProcessorStorageScheme,
    ) -> error_stack::Result<Vec<Option<String>>, StorageError> {
        let conn = connection::pg_connection_read(self).await?;
        let mut query = diesel_models::list::into_boxed_list(
            DieselPaymentIntent::table()
                .select(pi_dsl::active_attempt_id)
                .filter(pi_dsl::merchant_id.eq(merchant_id.inner().to_owned()))
                .order(pi_dsl::created_at.desc()),
        );

        query = match constraints {
            PaymentIntentFetchConstraints::List(params) => {
                if let Some(customer_id) = &params.customer_id {
                    query = query.filter(pi_dsl::customer_id.eq(customer_id.clone()));
                }
                if let Some(merchant_order_reference_id) = &params.merchant_order_reference_id {
                    query = query.filter(
                        pi_dsl::merchant_reference_id.eq(merchant_order_reference_id.clone()),
                    )
                }
                if let Some(profile_id) = &params.profile_id {
                    query = query.filter(pi_dsl::profile_id.eq(profile_id.clone()));
                }

                query = match params.starting_at {
                    Some(starting_at) => query.filter(pi_dsl::created_at.ge(starting_at)),
                    None => query,
                };

                query = match params.ending_at {
                    Some(ending_at) => query.filter(pi_dsl::created_at.le(ending_at)),
                    None => query,
                };

                query = match params.amount_filter {
                    Some(AmountFilter {
                        start_amount: Some(start),
                        end_amount: Some(end),
                    }) => query.filter(pi_dsl::amount.between(start, end)),
                    Some(AmountFilter {
                        start_amount: Some(start),
                        end_amount: None,
                    }) => query.filter(pi_dsl::amount.ge(start)),
                    Some(AmountFilter {
                        start_amount: None,
                        end_amount: Some(end),
                    }) => query.filter(pi_dsl::amount.le(end)),
                    _ => query,
                };

                query = match &params.currency {
                    Some(currency) => query.filter(pi_dsl::currency.eq_any(currency.clone())),
                    None => query,
                };

                query = match &params.status {
                    Some(status) => query.filter(pi_dsl::status.eq_any(status.clone())),
                    None => query,
                };

                if let Some(payment_id) = &params.payment_id {
                    query = query.filter(pi_dsl::id.eq(payment_id.clone()));
                }

                query
            }
        };

        conn.track_get_results::<<DieselPaymentIntent as HasTable>::Table, _, Option<String>>(
            db_metrics::DatabaseOperation::Filter,
            query,
        )
        .await
        .map_err(|er| {
            error_stack::report!(StorageError::from(er))
                .attach_printable("Error filtering payment records")
        })
    }

    #[cfg(all(feature = "v1", feature = "olap"))]
    #[instrument(skip_all)]
    async fn get_filtered_active_attempt_ids_for_total_count(
        &self,
        processor_merchant_id: &ProcessorMerchantId,
        constraints: &PaymentIntentFetchConstraints,
        _storage_scheme: ProcessorStorageScheme,
    ) -> error_stack::Result<Vec<String>, StorageError> {
        let conn = connection::pg_connection_read(self).await?;

        #[cfg(feature = "mongodb")]
        if conn.is_mongo() {
            let intent = mongo_list::active_attempt_ids(processor_merchant_id, constraints);
            return DieselPaymentIntent::active_attempt_ids_on_mongo(&conn, intent)
                .await
                .map_err(|er| {
                    error_stack::report!(StorageError::from(er))
                        .attach_printable("Error filtering payment records")
                });
        }

        #[cfg(feature = "postgres")]
        {
            let mut query = diesel_models::list::into_boxed_list(
                DieselPaymentIntent::table()
                    .select(pi_dsl::active_attempt_id)
                    .filter(
                        pi_dsl::processor_merchant_id.eq(processor_merchant_id.inner().to_owned()),
                    )
                    .order(pi_dsl::created_at.desc()),
            );

            query = match constraints {
                PaymentIntentFetchConstraints::Single {
                    payment_intent_id,
                    profile_id,
                } => {
                    query = query.filter(pi_dsl::payment_id.eq(payment_intent_id.to_owned()));
                    if let Some(profile_ids) = profile_id {
                        query = query.filter(pi_dsl::profile_id.eq_any(profile_ids.clone()));
                    }
                    query
                }
                PaymentIntentFetchConstraints::List(params) => {
                    if let Some(customer_id) = &params.customer_id {
                        query = query.filter(pi_dsl::customer_id.eq(customer_id.clone()));
                    }
                    if let Some(merchant_order_reference_id) = &params.merchant_order_reference_id {
                        query = query.filter(
                            pi_dsl::merchant_order_reference_id
                                .eq(merchant_order_reference_id.clone()),
                        )
                    }
                    if let Some(profile_id) = &params.profile_id {
                        query = query.filter(pi_dsl::profile_id.eq_any(profile_id.clone()));
                    }

                    query = match params.starting_at {
                        Some(starting_at) => query.filter(pi_dsl::created_at.ge(starting_at)),
                        None => query,
                    };

                    query = match params.ending_at {
                        Some(ending_at) => query.filter(pi_dsl::created_at.le(ending_at)),
                        None => query,
                    };

                    query = match params.amount_filter {
                        Some(AmountFilter {
                            start_amount: Some(start),
                            end_amount: Some(end),
                        }) => query.filter(pi_dsl::amount.between(start, end)),
                        Some(AmountFilter {
                            start_amount: Some(start),
                            end_amount: None,
                        }) => query.filter(pi_dsl::amount.ge(start)),
                        Some(AmountFilter {
                            start_amount: None,
                            end_amount: Some(end),
                        }) => query.filter(pi_dsl::amount.le(end)),
                        _ => query,
                    };

                    query = match &params.currency {
                        Some(currency) => query.filter(pi_dsl::currency.eq_any(currency.clone())),
                        None => query,
                    };

                    query = match &params.status {
                        Some(status) => query.filter(pi_dsl::status.eq_any(status.clone())),
                        None => query,
                    };

                    query
                }
            };

            conn.track_get_results::<<DieselPaymentIntent as HasTable>::Table, _, String>(
                db_metrics::DatabaseOperation::Filter,
                query,
            )
            .await
            .map_err(|er| {
                error_stack::report!(StorageError::from(er))
                    .attach_printable("Error filtering payment records")
            })
        }
        #[cfg(not(feature = "postgres"))]
        Err(
            error_stack::report!(StorageError::DatabaseConnectionError).attach_printable(
                "this build has no Postgres; the query was expected to run on MongoDB",
            ),
        )
    }
}

/// The payments list's conditions on intents and on their active attempts, for the MongoDB
/// join: those the Postgres join applies.
#[cfg(all(feature = "mongodb", feature = "v1", feature = "olap"))]
mod mongo_list {
    use api_models::payments::{AmountFilter, Order, SortBy, SortOn};
    use common_utils::id_type;
    use diesel_models::backend::{
        schema::{payment_attempt::dsl as pa, payment_intent::dsl as pi},
        BoxedPred, HasTable, Ordering, SortKey,
    };
    use hyperswitch_domain_models::{
        payments::payment_intent::{PaymentIntentFetchConstraints, PaymentIntentListParams},
        platform::{ProcessorMerchantId, ProviderMerchantId},
    };

    pub(super) type IntentPredicate =
        BoxedPred<<diesel_models::payment_intent::PaymentIntent as HasTable>::Table>;
    pub(super) type AttemptPredicate =
        BoxedPred<<diesel_models::payment_attempt::PaymentAttempt as HasTable>::Table>;

    pub(super) fn single(
        intent: IntentPredicate,
        payment_id: &id_type::PaymentId,
        profile_id: &Option<Vec<id_type::ProfileId>>,
    ) -> IntentPredicate {
        let mut intent = intent.and(pi::payment_id.eq(payment_id.to_owned())).boxed();
        if let Some(profile_ids) = profile_id {
            intent = intent
                .and(pi::profile_id.eq_any(profile_ids.clone()))
                .boxed();
        }
        intent
    }

    /// The list's filters but its time range, which callers resolve each their own way.
    pub(super) fn list(
        intent: IntentPredicate,
        mut attempt: AttemptPredicate,
        params: &PaymentIntentListParams,
    ) -> (IntentPredicate, AttemptPredicate) {
        let intent = intent_filters(intent, params);

        if let Some(connector) = &params.connector {
            let connectors = connector
                .iter()
                .map(|connector| connector.to_string())
                .collect::<Vec<String>>();
            attempt = attempt.and(pa::connector.eq_any(connectors)).boxed();
        }
        if let Some(payment_method) = &params.payment_method {
            attempt = attempt
                .and(pa::payment_method.eq_any(payment_method.clone()))
                .boxed();
        }
        if let Some(payment_method_type) = &params.payment_method_type {
            attempt = attempt
                .and(pa::payment_method_type.eq_any(payment_method_type.clone()))
                .boxed();
        }
        if let Some(authentication_type) = &params.authentication_type {
            attempt = attempt
                .and(pa::authentication_type.eq_any(authentication_type.clone()))
                .boxed();
        }
        if let Some(merchant_connector_id) = &params.merchant_connector_id {
            attempt = attempt
                .and(pa::merchant_connector_id.eq_any(merchant_connector_id.clone()))
                .boxed();
        }
        if let Some(card_network) = &params.card_network {
            attempt = attempt
                .and(pa::card_network.eq_any(card_network.clone()))
                .boxed();
        }
        if let Some(card_discovery) = &params.card_discovery {
            attempt = attempt
                .and(pa::card_discovery.eq_any(card_discovery.clone()))
                .boxed();
        }
        (intent, attempt)
    }

    /// The list's time range as given, without boundary payments to resolve.
    fn created_in_range(
        mut intent: IntentPredicate,
        params: &PaymentIntentListParams,
    ) -> IntentPredicate {
        if let Some(starting_at) = params.starting_at {
            intent = intent.and(pi::created_at.ge(starting_at)).boxed();
        }
        if let Some(ending_at) = params.ending_at {
            intent = intent.and(pi::created_at.le(ending_at)).boxed();
        }
        intent
    }

    /// The list's filters on intents but its time range.
    fn intent_filters(
        mut intent: IntentPredicate,
        params: &PaymentIntentListParams,
    ) -> IntentPredicate {
        if let Some(customer_id) = &params.customer_id {
            intent = intent.and(pi::customer_id.eq(customer_id.clone())).boxed();
        }
        if let Some(merchant_order_reference_id) = &params.merchant_order_reference_id {
            intent = intent
                .and(pi::merchant_order_reference_id.eq(merchant_order_reference_id.clone()))
                .boxed();
        }
        if let Some(profile_id) = &params.profile_id {
            intent = intent
                .and(pi::profile_id.eq_any(profile_id.clone()))
                .boxed();
        }
        intent = match params.amount_filter {
            Some(AmountFilter {
                start_amount: Some(start),
                end_amount: Some(end),
            }) => intent.and(pi::amount.between(start, end)).boxed(),
            Some(AmountFilter {
                start_amount: Some(start),
                end_amount: None,
            }) => intent.and(pi::amount.ge(start)).boxed(),
            Some(AmountFilter {
                start_amount: None,
                end_amount: Some(end),
            }) => intent.and(pi::amount.le(end)).boxed(),
            _ => intent,
        };
        if let Some(currency) = &params.currency {
            intent = intent.and(pi::currency.eq_any(currency.clone())).boxed();
        }
        if let Some(status) = &params.status {
            intent = intent.and(pi::status.eq_any(status.clone())).boxed();
        }
        intent
    }

    /// The conditions of the intents whose active attempts the list count takes.
    pub(super) fn active_attempt_ids(
        processor_merchant_id: &ProcessorMerchantId,
        constraints: &PaymentIntentFetchConstraints,
    ) -> IntentPredicate {
        let intent = pi::processor_merchant_id
            .eq(processor_merchant_id.inner().to_owned())
            .boxed();
        match constraints {
            PaymentIntentFetchConstraints::Single {
                payment_intent_id,
                profile_id,
            } => single(intent, payment_intent_id, profile_id),
            PaymentIntentFetchConstraints::List(params) => {
                intent_filters(created_in_range(intent, params), params)
            }
        }
    }

    /// The platform list's conditions: the provider's intents and attempts, narrowed by the
    /// filters.
    pub(super) fn platform(
        provider_merchant_id: &ProviderMerchantId,
        filters: &PaymentIntentFetchConstraints,
    ) -> (IntentPredicate, AttemptPredicate) {
        let intent = pi::merchant_id
            .eq(provider_merchant_id.inner().to_owned())
            .boxed();
        let attempt = pa::merchant_id
            .eq(provider_merchant_id.inner().to_owned())
            .boxed();
        match filters {
            PaymentIntentFetchConstraints::Single {
                payment_intent_id,
                profile_id,
            } => (single(intent, payment_intent_id, profile_id), attempt),
            PaymentIntentFetchConstraints::List(params) => {
                let intent = match &params.processor_merchant_id {
                    Some(processor_merchant_id) => intent
                        .and(pi::processor_merchant_id.eq_any(processor_merchant_id.clone()))
                        .boxed(),
                    None => intent,
                };
                list(created_in_range(intent, params), attempt, params)
            }
        }
    }

    /// The list's order. `Modified` sorts by `modified_at` where `by_modified`, else by
    /// `created_at`, as the two Postgres lists do.
    pub(super) fn order(order: &Order, by_modified: bool) -> Result<Vec<SortKey>, String> {
        match (&order.on, &order.by) {
            (SortOn::Amount, SortBy::Asc) => pi::amount.asc().mongo_sort(),
            (SortOn::Amount, SortBy::Desc) => pi::amount.desc().mongo_sort(),
            (SortOn::Modified, SortBy::Asc) if by_modified => pi::modified_at.asc().mongo_sort(),
            (SortOn::Modified, SortBy::Desc) if by_modified => pi::modified_at.desc().mongo_sort(),
            (SortOn::Created | SortOn::Modified, SortBy::Asc) => pi::created_at.asc().mongo_sort(),
            (SortOn::Created | SortOn::Modified, SortBy::Desc) => {
                pi::created_at.desc().mongo_sort()
            }
            (SortOn::AttemptCount, SortBy::Asc) => pi::attempt_count.asc().mongo_sort(),
            (SortOn::AttemptCount, SortBy::Desc) => pi::attempt_count.desc().mongo_sort(),
        }
    }
}
