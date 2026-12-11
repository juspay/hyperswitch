use async_trait::async_trait;
use common_utils::{
    crypto,
    encryption::Encryption,
    errors::{CryptoError, CustomResult},
    ext_traits::AsyncExt,
    metrics::utils::record_operation_time,
    pii::EncryptionStrategy,
    secret::PeekSecret,
    types::keymanager::{Identifier, KeyManagerState},
};
use encrypt::TypeEncryption;
use hyperswitch_masking::Secret;
use router_env::{instrument, logger};
use rustc_hash::FxHashMap;

mod encrypt {
    use async_trait::async_trait;
    use common_utils::{
        crypto,
        encryption::Encryption,
        errors::{self, CustomResult},
        ext_traits::ByteSliceExt,
        keymanager::call_encryption_service,
        secret::{ExposeSecret, PeekSecret},
        transformers::{ForeignFrom, ForeignTryFrom},
        types::keymanager::{
            BatchDecryptDataResponse, BatchEncryptDataRequest, BatchEncryptDataResponse,
            DecryptDataResponse, EncryptDataRequest, EncryptDataResponse, Identifier,
            KeyManagerState, TransientBatchDecryptDataRequest, TransientDecryptDataRequest,
        },
    };
    use error_stack::ResultExt;
    use http::Method;
    use hyperswitch_masking::Secret;
    use router_env::{instrument, logger};
    use rustc_hash::FxHashMap;

    use super::{decrypt_resolving_format_ambiguity, metrics, EncryptedJsonType};

    #[async_trait]
    pub trait TypeEncryption<
        T,
        V: crypto::EncodeMessage + crypto::DecodeMessage,
        S: hyperswitch_masking::Strategy<T>,
    >: Sized
    {
        async fn encrypt_via_api(
            state: &KeyManagerState,
            masked_data: Secret<T, S>,
            identifier: Identifier,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<Self, errors::CryptoError>;

        async fn decrypt_via_api(
            state: &KeyManagerState,
            encrypted_data: Encryption,
            identifier: Identifier,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<Self, errors::CryptoError>;

        async fn encrypt(
            masked_data: Secret<T, S>,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<Self, errors::CryptoError>;

        async fn decrypt(
            encrypted_data: Encryption,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<Self, errors::CryptoError>;

        async fn batch_encrypt_via_api(
            state: &KeyManagerState,
            masked_data: FxHashMap<String, Secret<T, S>>,
            identifier: Identifier,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<FxHashMap<String, Self>, errors::CryptoError>;

        async fn batch_decrypt_via_api(
            state: &KeyManagerState,
            encrypted_data: FxHashMap<String, Encryption>,
            identifier: Identifier,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<FxHashMap<String, Self>, errors::CryptoError>;

        async fn batch_encrypt(
            masked_data: FxHashMap<String, Secret<T, S>>,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<FxHashMap<String, Self>, errors::CryptoError>;

        async fn batch_decrypt(
            encrypted_data: FxHashMap<String, Encryption>,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<FxHashMap<String, Self>, errors::CryptoError>;
    }

    #[async_trait]
    impl<
            V: crypto::DecodeMessage + crypto::EncodeMessage + Send + 'static,
            S: hyperswitch_masking::Strategy<String> + Send + Sync,
        > TypeEncryption<String, V, S> for crypto::Encryptable<Secret<String, S>>
    {
        // Do not remove the `skip_all` as the key would be logged otherwise
        #[instrument(skip_all)]
        async fn encrypt_via_api(
            state: &KeyManagerState,
            masked_data: Secret<String, S>,
            identifier: Identifier,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<Self, errors::CryptoError> {
            // If encryption service is not enabled, fall back to application encryption or else call encryption service
            if !state.is_encryption_service_enabled() {
                Self::encrypt(masked_data, key, crypt_algo).await
            } else {
                let result: Result<
                    EncryptDataResponse,
                    error_stack::Report<errors::KeyManagerClientError>,
                > = call_encryption_service(
                    state,
                    Method::POST,
                    "data/encrypt",
                    EncryptDataRequest::from((masked_data.clone(), identifier)),
                )
                .await;
                match result {
                    Ok(response) => Ok(ForeignFrom::foreign_from((masked_data.clone(), response))),
                    Err(err) => {
                        logger::error!("Encryption error {:?}", err);
                        metrics::ENCRYPTION_API_FAILURES.add(1, &[]);
                        logger::info!("Fall back to Application Encryption");
                        Self::encrypt(masked_data, key, crypt_algo).await
                    }
                }
            }
        }

        // Do not remove the `skip_all` as the key would be logged otherwise
        #[instrument(skip_all)]
        async fn decrypt_via_api(
            state: &KeyManagerState,
            encrypted_data: Encryption,
            identifier: Identifier,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<Self, errors::CryptoError> {
            // If encryption service is not enabled, fall back to application encryption or else call encryption service
            if !state.is_encryption_service_enabled() {
                Self::decrypt(encrypted_data, key, crypt_algo).await
            } else {
                let result: Result<
                    DecryptDataResponse,
                    error_stack::Report<errors::KeyManagerClientError>,
                > = call_encryption_service(
                    state,
                    Method::POST,
                    "data/decrypt",
                    TransientDecryptDataRequest::from((encrypted_data.clone(), identifier)),
                )
                .await;
                let decrypted = match result {
                    Ok(decrypted_data) => {
                        ForeignTryFrom::foreign_try_from((encrypted_data.clone(), decrypted_data))
                    }
                    Err(err) => {
                        logger::error!("Decryption error {:?}", err);
                        Err(err.change_context(errors::CryptoError::DecodingFailed))
                    }
                };

                match decrypted {
                    Ok(de) => Ok(de),
                    Err(_) => {
                        metrics::DECRYPTION_API_FAILURES.add(1, &[]);
                        logger::info!("Fall back to Application Decryption");
                        Self::decrypt(encrypted_data, key, crypt_algo).await
                    }
                }
            }
        }

        // Do not remove the `skip_all` as the key would be logged otherwise
        #[instrument(skip_all)]
        async fn encrypt(
            masked_data: Secret<String, S>,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<Self, errors::CryptoError> {
            metrics::APPLICATION_ENCRYPTION_COUNT.add(1, &[]);
            let encrypted_data =
                crypt_algo.encode_message(key, masked_data.peek_secret().as_bytes())?;
            Ok(Self::new(masked_data, encrypted_data.into()))
        }

        // Do not remove the `skip_all` as the key would be logged otherwise
        #[instrument(skip_all)]
        async fn decrypt(
            encrypted_data: Encryption,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<Self, errors::CryptoError> {
            metrics::APPLICATION_DECRYPTION_COUNT.add(1, &[]);
            let original = encrypted_data.into_inner();
            let data = decrypt_resolving_format_ambiguity(original.clone(), key, &crypt_algo)?;

            let value: String = std::str::from_utf8(data.peek_secret())
                .change_context(errors::CryptoError::DecodingFailed)?
                .to_string();

            Ok(Self::new(value.into(), original))
        }

        // Do not remove the `skip_all` as the key would be logged otherwise
        #[instrument(skip_all)]
        async fn batch_encrypt_via_api(
            state: &KeyManagerState,
            masked_data: FxHashMap<String, Secret<String, S>>,
            identifier: Identifier,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<FxHashMap<String, Self>, errors::CryptoError> {
            // If encryption service is not enabled, fall back to application encryption or else call encryption service
            if !state.is_encryption_service_enabled() {
                Self::batch_encrypt(masked_data, key, crypt_algo).await
            } else {
                let result: Result<
                    BatchEncryptDataResponse,
                    error_stack::Report<errors::KeyManagerClientError>,
                > = call_encryption_service(
                    state,
                    Method::POST,
                    "data/encrypt",
                    BatchEncryptDataRequest::from((masked_data.clone(), identifier)),
                )
                .await;
                match result {
                    Ok(response) => Ok(ForeignFrom::foreign_from((masked_data, response))),
                    Err(err) => {
                        metrics::ENCRYPTION_API_FAILURES.add(1, &[]);
                        logger::error!("Encryption error {:?}", err);
                        logger::info!("Fall back to Application Encryption");
                        Self::batch_encrypt(masked_data, key, crypt_algo).await
                    }
                }
            }
        }

        // Do not remove the `skip_all` as the key would be logged otherwise
        #[instrument(skip_all)]
        async fn batch_decrypt_via_api(
            state: &KeyManagerState,
            encrypted_data: FxHashMap<String, Encryption>,
            identifier: Identifier,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<FxHashMap<String, Self>, errors::CryptoError> {
            // If encryption service is not enabled, fall back to application encryption or else call encryption service
            if !state.is_encryption_service_enabled() {
                Self::batch_decrypt(encrypted_data, key, crypt_algo).await
            } else {
                let result: Result<
                    BatchDecryptDataResponse,
                    error_stack::Report<errors::KeyManagerClientError>,
                > = call_encryption_service(
                    state,
                    Method::POST,
                    "data/decrypt",
                    TransientBatchDecryptDataRequest::from((encrypted_data.clone(), identifier)),
                )
                .await;
                let decrypted = match result {
                    Ok(decrypted_data) => {
                        ForeignTryFrom::foreign_try_from((encrypted_data.clone(), decrypted_data))
                    }
                    Err(err) => {
                        logger::error!("Decryption error {:?}", err);
                        Err(err.change_context(errors::CryptoError::DecodingFailed))
                    }
                };
                match decrypted {
                    Ok(de) => Ok(de),
                    Err(_) => {
                        metrics::DECRYPTION_API_FAILURES.add(1, &[]);
                        logger::info!("Fall back to Application Decryption");
                        Self::batch_decrypt(encrypted_data, key, crypt_algo).await
                    }
                }
            }
        }

        // Do not remove the `skip_all` as the key would be logged otherwise
        #[instrument(skip_all)]
        async fn batch_encrypt(
            masked_data: FxHashMap<String, Secret<String, S>>,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<FxHashMap<String, Self>, errors::CryptoError> {
            metrics::APPLICATION_ENCRYPTION_COUNT.add(1, &[]);
            masked_data
                .into_iter()
                .map(|(k, v)| {
                    Ok((
                        k,
                        Self::new(
                            v.clone(),
                            crypt_algo
                                .encode_message(key, v.peek_secret().as_bytes())?
                                .into(),
                        ),
                    ))
                })
                .collect()
        }

        // Do not remove the `skip_all` as the key would be logged otherwise
        #[instrument(skip_all)]
        async fn batch_decrypt(
            encrypted_data: FxHashMap<String, Encryption>,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<FxHashMap<String, Self>, errors::CryptoError> {
            metrics::APPLICATION_DECRYPTION_COUNT.add(1, &[]);
            encrypted_data
                .into_iter()
                .map(|(k, v)| {
                    let original = v.into_inner();
                    let data =
                        decrypt_resolving_format_ambiguity(original.clone(), key, &crypt_algo)?;
                    let value: String = std::str::from_utf8(data.peek_secret())
                        .change_context(errors::CryptoError::DecodingFailed)?
                        .to_string();
                    Ok((k, Self::new(value.into(), original)))
                })
                .collect()
        }
    }

    #[async_trait]
    impl<
            V: crypto::DecodeMessage + crypto::EncodeMessage + Send + 'static,
            S: hyperswitch_masking::Strategy<serde_json::Value> + Send + Sync,
        > TypeEncryption<serde_json::Value, V, S>
        for crypto::Encryptable<Secret<serde_json::Value, S>>
    {
        // Do not remove the `skip_all` as the key would be logged otherwise
        #[instrument(skip_all)]
        async fn encrypt_via_api(
            state: &KeyManagerState,
            masked_data: Secret<serde_json::Value, S>,
            identifier: Identifier,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<Self, errors::CryptoError> {
            // If encryption service is not enabled, fall back to application encryption or else call encryption service
            if !state.is_encryption_service_enabled() {
                Self::encrypt(masked_data, key, crypt_algo).await
            } else {
                let result: Result<
                    EncryptDataResponse,
                    error_stack::Report<errors::KeyManagerClientError>,
                > = call_encryption_service(
                    state,
                    Method::POST,
                    "data/encrypt",
                    EncryptDataRequest::from((masked_data.clone(), identifier)),
                )
                .await;
                match result {
                    Ok(response) => Ok(ForeignFrom::foreign_from((masked_data.clone(), response))),
                    Err(err) => {
                        logger::error!("Encryption error {:?}", err);
                        metrics::ENCRYPTION_API_FAILURES.add(1, &[]);
                        logger::info!("Fall back to Application Encryption");
                        Self::encrypt(masked_data, key, crypt_algo).await
                    }
                }
            }
        }

        // Do not remove the `skip_all` as the key would be logged otherwise
        #[instrument(skip_all)]
        async fn decrypt_via_api(
            state: &KeyManagerState,
            encrypted_data: Encryption,
            identifier: Identifier,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<Self, errors::CryptoError> {
            // If encryption service is not enabled, fall back to application encryption or else call encryption service
            if !state.is_encryption_service_enabled() {
                Self::decrypt(encrypted_data, key, crypt_algo).await
            } else {
                let result: Result<
                    DecryptDataResponse,
                    error_stack::Report<errors::KeyManagerClientError>,
                > = call_encryption_service(
                    state,
                    Method::POST,
                    "data/decrypt",
                    TransientDecryptDataRequest::from((encrypted_data.clone(), identifier)),
                )
                .await;
                let decrypted = match result {
                    Ok(decrypted_data) => {
                        ForeignTryFrom::foreign_try_from((encrypted_data.clone(), decrypted_data))
                    }
                    Err(err) => {
                        logger::error!("Decryption error {:?}", err);
                        Err(err.change_context(errors::CryptoError::EncodingFailed))
                    }
                };
                match decrypted {
                    Ok(de) => Ok(de),
                    Err(_) => {
                        metrics::DECRYPTION_API_FAILURES.add(1, &[]);
                        logger::info!("Fall back to Application Decryption");
                        Self::decrypt(encrypted_data, key, crypt_algo).await
                    }
                }
            }
        }

        // Do not remove the `skip_all` as the key would be logged otherwise
        #[instrument(skip_all)]
        async fn encrypt(
            masked_data: Secret<serde_json::Value, S>,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<Self, errors::CryptoError> {
            metrics::APPLICATION_ENCRYPTION_COUNT.add(1, &[]);
            let data = serde_json::to_vec(&masked_data.peek_secret())
                .change_context(errors::CryptoError::DecodingFailed)?;
            let encrypted_data = crypt_algo.encode_message(key, &data)?;
            Ok(Self::new(masked_data, encrypted_data.into()))
        }

        // Do not remove the `skip_all` as the key would be logged otherwise
        #[instrument(skip_all)]
        async fn decrypt(
            encrypted_data: Encryption,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<Self, errors::CryptoError> {
            metrics::APPLICATION_DECRYPTION_COUNT.add(1, &[]);
            let original = encrypted_data.into_inner();
            let data = decrypt_resolving_format_ambiguity(original.clone(), key, &crypt_algo)?;

            let value: serde_json::Value = serde_json::from_slice(data.peek_secret())
                .change_context(errors::CryptoError::DecodingFailed)?;
            Ok(Self::new(value.into(), original))
        }

        // Do not remove the `skip_all` as the key would be logged otherwise
        #[instrument(skip_all)]
        async fn batch_encrypt_via_api(
            state: &KeyManagerState,
            masked_data: FxHashMap<String, Secret<serde_json::Value, S>>,
            identifier: Identifier,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<FxHashMap<String, Self>, errors::CryptoError> {
            // If encryption service is not enabled, fall back to application encryption or else call encryption service
            if !state.is_encryption_service_enabled() {
                Self::batch_encrypt(masked_data, key, crypt_algo).await
            } else {
                let result: Result<
                    BatchEncryptDataResponse,
                    error_stack::Report<errors::KeyManagerClientError>,
                > = call_encryption_service(
                    state,
                    Method::POST,
                    "data/encrypt",
                    BatchEncryptDataRequest::from((masked_data.clone(), identifier)),
                )
                .await;
                match result {
                    Ok(response) => Ok(ForeignFrom::foreign_from((masked_data, response))),
                    Err(err) => {
                        metrics::ENCRYPTION_API_FAILURES.add(1, &[]);
                        logger::error!("Encryption error {:?}", err);
                        logger::info!("Fall back to Application Encryption");
                        Self::batch_encrypt(masked_data, key, crypt_algo).await
                    }
                }
            }
        }

        // Do not remove the `skip_all` as the key would be logged otherwise
        #[instrument(skip_all)]
        async fn batch_decrypt_via_api(
            state: &KeyManagerState,
            encrypted_data: FxHashMap<String, Encryption>,
            identifier: Identifier,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<FxHashMap<String, Self>, errors::CryptoError> {
            // If encryption service is not enabled, fall back to application encryption or else call encryption service
            if !state.is_encryption_service_enabled() {
                Self::batch_decrypt(encrypted_data, key, crypt_algo).await
            } else {
                let result: Result<
                    BatchDecryptDataResponse,
                    error_stack::Report<errors::KeyManagerClientError>,
                > = call_encryption_service(
                    state,
                    Method::POST,
                    "data/decrypt",
                    TransientBatchDecryptDataRequest::from((encrypted_data.clone(), identifier)),
                )
                .await;
                let decrypted = match result {
                    Ok(decrypted_data) => {
                        ForeignTryFrom::foreign_try_from((encrypted_data.clone(), decrypted_data))
                    }
                    Err(err) => {
                        logger::error!("Decryption error {:?}", err);
                        Err(err.change_context(errors::CryptoError::DecodingFailed))
                    }
                };
                match decrypted {
                    Ok(de) => Ok(de),
                    Err(_) => {
                        metrics::DECRYPTION_API_FAILURES.add(1, &[]);
                        logger::info!("Fall back to Application Decryption");
                        Self::batch_decrypt(encrypted_data, key, crypt_algo).await
                    }
                }
            }
        }

        // Do not remove the `skip_all` as the key would be logged otherwise
        #[instrument(skip_all)]
        async fn batch_encrypt(
            masked_data: FxHashMap<String, Secret<serde_json::Value, S>>,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<FxHashMap<String, Self>, errors::CryptoError> {
            metrics::APPLICATION_ENCRYPTION_COUNT.add(1, &[]);
            masked_data
                .into_iter()
                .map(|(k, v)| {
                    let data = serde_json::to_vec(v.peek_secret())
                        .change_context(errors::CryptoError::DecodingFailed)?;
                    Ok((
                        k,
                        Self::new(v, crypt_algo.encode_message(key, &data)?.into()),
                    ))
                })
                .collect()
        }

        // Do not remove the `skip_all` as the key would be logged otherwise
        #[instrument(skip_all)]
        async fn batch_decrypt(
            encrypted_data: FxHashMap<String, Encryption>,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<FxHashMap<String, Self>, errors::CryptoError> {
            metrics::APPLICATION_DECRYPTION_COUNT.add(1, &[]);
            encrypted_data
                .into_iter()
                .map(|(k, v)| {
                    let original = v.into_inner();
                    let data =
                        decrypt_resolving_format_ambiguity(original.clone(), key, &crypt_algo)?;

                    let value: serde_json::Value = serde_json::from_slice(data.peek_secret())
                        .change_context(errors::CryptoError::DecodingFailed)?;
                    Ok((k, Self::new(value.into(), original)))
                })
                .collect()
        }
    }

    impl<T> EncryptedJsonType<T>
    where
        T: std::fmt::Debug + Clone + serde::Serialize + serde::de::DeserializeOwned,
    {
        fn serialize_json_bytes(&self) -> CustomResult<Secret<Vec<u8>>, errors::CryptoError> {
            common_utils::ext_traits::Encode::encode_to_vec(self.inner())
                .change_context(errors::CryptoError::EncodingFailed)
                .attach_printable("Failed to JSON serialize data before encryption")
                .map(Secret::new)
        }

        fn deserialize_json_bytes<S>(
            bytes: Secret<Vec<u8>>,
        ) -> CustomResult<Secret<Self, S>, errors::ParsingError>
        where
            S: hyperswitch_masking::Strategy<Self>,
        {
            bytes
                .peek_secret()
                .as_slice()
                .parse_struct::<T>(std::any::type_name::<T>())
                .map(|result| Secret::new(Self::from(result)))
                .attach_printable("Failed to JSON deserialize data after decryption")
        }
    }

    #[async_trait]
    impl<
            T: std::fmt::Debug
                + Clone
                + serde::Serialize
                + serde::de::DeserializeOwned
                + Send
                + 'static,
            V: crypto::DecodeMessage + crypto::EncodeMessage + Send + 'static,
            S: hyperswitch_masking::Strategy<EncryptedJsonType<T>> + Send + Sync,
        > TypeEncryption<EncryptedJsonType<T>, V, S>
        for crypto::Encryptable<Secret<EncryptedJsonType<T>, S>>
    {
        // Do not remove the `skip_all` as the key would be logged otherwise
        #[instrument(skip_all)]
        async fn encrypt_via_api(
            state: &KeyManagerState,
            masked_data: Secret<EncryptedJsonType<T>, S>,
            identifier: Identifier,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<Self, errors::CryptoError> {
            let data_bytes = EncryptedJsonType::serialize_json_bytes(masked_data.peek_secret())?;
            let result: crypto::Encryptable<Secret<Vec<u8>>> =
                TypeEncryption::encrypt_via_api(state, data_bytes, identifier, key, crypt_algo)
                    .await?;
            Ok(Self::new(masked_data, result.into_encrypted()))
        }

        // Do not remove the `skip_all` as the key would be logged otherwise
        #[instrument(skip_all)]
        async fn decrypt_via_api(
            state: &KeyManagerState,
            encrypted_data: Encryption,
            identifier: Identifier,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<Self, errors::CryptoError> {
            let result: crypto::Encryptable<Secret<Vec<u8>>> =
                TypeEncryption::decrypt_via_api(state, encrypted_data, identifier, key, crypt_algo)
                    .await?;
            result
                .deserialize_inner_value(EncryptedJsonType::deserialize_json_bytes)
                .change_context(errors::CryptoError::DecodingFailed)
        }

        // Do not remove the `skip_all` as the key would be logged otherwise
        #[instrument(skip_all)]
        async fn encrypt(
            masked_data: Secret<EncryptedJsonType<T>, S>,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<Self, errors::CryptoError> {
            let data_bytes = EncryptedJsonType::serialize_json_bytes(masked_data.peek_secret())?;
            let result: crypto::Encryptable<Secret<Vec<u8>>> =
                TypeEncryption::encrypt(data_bytes, key, crypt_algo).await?;
            Ok(Self::new(masked_data, result.into_encrypted()))
        }

        // Do not remove the `skip_all` as the key would be logged otherwise
        #[instrument(skip_all)]
        async fn decrypt(
            encrypted_data: Encryption,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<Self, errors::CryptoError> {
            let result: crypto::Encryptable<Secret<Vec<u8>>> =
                TypeEncryption::decrypt(encrypted_data, key, crypt_algo).await?;
            result
                .deserialize_inner_value(EncryptedJsonType::deserialize_json_bytes)
                .change_context(errors::CryptoError::DecodingFailed)
        }

        // Do not remove the `skip_all` as the key would be logged otherwise
        #[instrument(skip_all)]
        async fn batch_encrypt_via_api(
            state: &KeyManagerState,
            masked_data: FxHashMap<String, Secret<EncryptedJsonType<T>, S>>,
            identifier: Identifier,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<FxHashMap<String, Self>, errors::CryptoError> {
            let hashmap_capacity = masked_data.len();
            let data_bytes = masked_data.iter().try_fold(
                FxHashMap::with_capacity_and_hasher(hashmap_capacity, Default::default()),
                |mut map, (key, value)| {
                    let value_bytes = EncryptedJsonType::serialize_json_bytes(value.peek_secret())?;
                    map.insert(key.to_owned(), value_bytes);
                    Ok::<_, error_stack::Report<errors::CryptoError>>(map)
                },
            )?;

            let result: FxHashMap<String, crypto::Encryptable<Secret<Vec<u8>>>> =
                TypeEncryption::batch_encrypt_via_api(
                    state, data_bytes, identifier, key, crypt_algo,
                )
                .await?;
            let result_hashmap = result.into_iter().try_fold(
                FxHashMap::with_capacity_and_hasher(hashmap_capacity, Default::default()),
                |mut map, (key, value)| {
                    let original_value = masked_data
                        .get(&key)
                        .ok_or(errors::CryptoError::EncodingFailed)
                        .attach_printable_lazy(|| {
                            format!("Failed to find {key} in input hashmap")
                        })?;
                    map.insert(
                        key,
                        Self::new(original_value.clone(), value.into_encrypted()),
                    );
                    Ok::<_, error_stack::Report<errors::CryptoError>>(map)
                },
            )?;

            Ok(result_hashmap)
        }

        // Do not remove the `skip_all` as the key would be logged otherwise
        #[instrument(skip_all)]
        async fn batch_decrypt_via_api(
            state: &KeyManagerState,
            encrypted_data: FxHashMap<String, Encryption>,
            identifier: Identifier,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<FxHashMap<String, Self>, errors::CryptoError> {
            let result: FxHashMap<String, crypto::Encryptable<Secret<Vec<u8>>>> =
                TypeEncryption::batch_decrypt_via_api(
                    state,
                    encrypted_data,
                    identifier,
                    key,
                    crypt_algo,
                )
                .await?;

            let hashmap_capacity = result.len();
            let result_hashmap = result.into_iter().try_fold(
                FxHashMap::with_capacity_and_hasher(hashmap_capacity, Default::default()),
                |mut map, (key, value)| {
                    let deserialized_value = value
                        .deserialize_inner_value(EncryptedJsonType::deserialize_json_bytes)
                        .change_context(errors::CryptoError::DecodingFailed)?;
                    map.insert(key, deserialized_value);
                    Ok::<_, error_stack::Report<errors::CryptoError>>(map)
                },
            )?;

            Ok(result_hashmap)
        }

        // Do not remove the `skip_all` as the key would be logged otherwise
        #[instrument(skip_all)]
        async fn batch_encrypt(
            masked_data: FxHashMap<String, Secret<EncryptedJsonType<T>, S>>,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<FxHashMap<String, Self>, errors::CryptoError> {
            let hashmap_capacity = masked_data.len();
            let data_bytes = masked_data.iter().try_fold(
                FxHashMap::with_capacity_and_hasher(hashmap_capacity, Default::default()),
                |mut map, (key, value)| {
                    let value_bytes = EncryptedJsonType::serialize_json_bytes(value.peek_secret())?;
                    map.insert(key.to_owned(), value_bytes);
                    Ok::<_, error_stack::Report<errors::CryptoError>>(map)
                },
            )?;

            let result: FxHashMap<String, crypto::Encryptable<Secret<Vec<u8>>>> =
                TypeEncryption::batch_encrypt(data_bytes, key, crypt_algo).await?;
            let result_hashmap = result.into_iter().try_fold(
                FxHashMap::with_capacity_and_hasher(hashmap_capacity, Default::default()),
                |mut map, (key, value)| {
                    let original_value = masked_data
                        .get(&key)
                        .ok_or(errors::CryptoError::EncodingFailed)
                        .attach_printable_lazy(|| {
                            format!("Failed to find {key} in input hashmap")
                        })?;
                    map.insert(
                        key,
                        Self::new(original_value.clone(), value.into_encrypted()),
                    );
                    Ok::<_, error_stack::Report<errors::CryptoError>>(map)
                },
            )?;

            Ok(result_hashmap)
        }

        // Do not remove the `skip_all` as the key would be logged otherwise
        #[instrument(skip_all)]
        async fn batch_decrypt(
            encrypted_data: FxHashMap<String, Encryption>,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<FxHashMap<String, Self>, errors::CryptoError> {
            let result: FxHashMap<String, crypto::Encryptable<Secret<Vec<u8>>>> =
                TypeEncryption::batch_decrypt(encrypted_data, key, crypt_algo).await?;

            let hashmap_capacity = result.len();
            let result_hashmap = result.into_iter().try_fold(
                FxHashMap::with_capacity_and_hasher(hashmap_capacity, Default::default()),
                |mut map, (key, value)| {
                    let deserialized_value = value
                        .deserialize_inner_value(EncryptedJsonType::deserialize_json_bytes)
                        .change_context(errors::CryptoError::DecodingFailed)?;
                    map.insert(key, deserialized_value);
                    Ok::<_, error_stack::Report<errors::CryptoError>>(map)
                },
            )?;

            Ok(result_hashmap)
        }
    }

    #[async_trait]
    impl<
            V: crypto::DecodeMessage + crypto::EncodeMessage + Send + 'static,
            S: hyperswitch_masking::Strategy<Vec<u8>> + Send + Sync,
        > TypeEncryption<Vec<u8>, V, S> for crypto::Encryptable<Secret<Vec<u8>, S>>
    {
        // Do not remove the `skip_all` as the key would be logged otherwise
        #[instrument(skip_all)]
        async fn encrypt_via_api(
            state: &KeyManagerState,
            masked_data: Secret<Vec<u8>, S>,
            identifier: Identifier,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<Self, errors::CryptoError> {
            // If encryption service is not enabled, fall back to application encryption or else call encryption service
            if !state.is_encryption_service_enabled() {
                Self::encrypt(masked_data, key, crypt_algo).await
            } else {
                let result: Result<
                    EncryptDataResponse,
                    error_stack::Report<errors::KeyManagerClientError>,
                > = call_encryption_service(
                    state,
                    Method::POST,
                    "data/encrypt",
                    EncryptDataRequest::from((masked_data.clone(), identifier)),
                )
                .await;
                match result {
                    Ok(response) => Ok(ForeignFrom::foreign_from((masked_data.clone(), response))),
                    Err(err) => {
                        logger::error!("Encryption error {:?}", err);
                        metrics::ENCRYPTION_API_FAILURES.add(1, &[]);
                        logger::info!("Fall back to Application Encryption");
                        Self::encrypt(masked_data, key, crypt_algo).await
                    }
                }
            }
        }

        // Do not remove the `skip_all` as the key would be logged otherwise
        #[instrument(skip_all)]
        async fn decrypt_via_api(
            state: &KeyManagerState,
            encrypted_data: Encryption,
            identifier: Identifier,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<Self, errors::CryptoError> {
            // If encryption service is not enabled, fall back to application encryption or else call encryption service
            if !state.is_encryption_service_enabled() {
                Self::decrypt(encrypted_data, key, crypt_algo).await
            } else {
                let result: Result<
                    DecryptDataResponse,
                    error_stack::Report<errors::KeyManagerClientError>,
                > = call_encryption_service(
                    state,
                    Method::POST,
                    "data/decrypt",
                    TransientDecryptDataRequest::from((encrypted_data.clone(), identifier)),
                )
                .await;
                let decrypted = match result {
                    Ok(decrypted_data) => {
                        ForeignTryFrom::foreign_try_from((encrypted_data.clone(), decrypted_data))
                    }
                    Err(err) => {
                        logger::error!("Decryption error {:?}", err);
                        Err(err.change_context(errors::CryptoError::DecodingFailed))
                    }
                };
                match decrypted {
                    Ok(de) => Ok(de),
                    Err(_) => {
                        metrics::DECRYPTION_API_FAILURES.add(1, &[]);
                        logger::info!("Fall back to Application Decryption");
                        Self::decrypt(encrypted_data, key, crypt_algo).await
                    }
                }
            }
        }

        // Do not remove the `skip_all` as the key would be logged otherwise
        #[instrument(skip_all)]
        async fn encrypt(
            masked_data: Secret<Vec<u8>, S>,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<Self, errors::CryptoError> {
            metrics::APPLICATION_ENCRYPTION_COUNT.add(1, &[]);
            let encrypted_data = crypt_algo.encode_message(key, masked_data.peek_secret())?;
            Ok(Self::new(masked_data, encrypted_data.into()))
        }

        // Do not remove the `skip_all` as the key would be logged otherwise
        #[instrument(skip_all)]
        async fn decrypt(
            encrypted_data: Encryption,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<Self, errors::CryptoError> {
            metrics::APPLICATION_DECRYPTION_COUNT.add(1, &[]);
            let original = encrypted_data.into_inner();
            let data = decrypt_resolving_format_ambiguity(original.clone(), key, &crypt_algo)?;
            Ok(Self::new(data.expose_secret().into(), original))
        }

        // Do not remove the `skip_all` as the key would be logged otherwise
        #[instrument(skip_all)]
        async fn batch_encrypt_via_api(
            state: &KeyManagerState,
            masked_data: FxHashMap<String, Secret<Vec<u8>, S>>,
            identifier: Identifier,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<FxHashMap<String, Self>, errors::CryptoError> {
            // If encryption service is not enabled, fall back to application encryption or else call encryption service
            if !state.is_encryption_service_enabled() {
                Self::batch_encrypt(masked_data, key, crypt_algo).await
            } else {
                let result: Result<
                    BatchEncryptDataResponse,
                    error_stack::Report<errors::KeyManagerClientError>,
                > = call_encryption_service(
                    state,
                    Method::POST,
                    "data/encrypt",
                    BatchEncryptDataRequest::from((masked_data.clone(), identifier)),
                )
                .await;
                match result {
                    Ok(response) => Ok(ForeignFrom::foreign_from((masked_data, response))),
                    Err(err) => {
                        metrics::ENCRYPTION_API_FAILURES.add(1, &[]);
                        logger::error!("Encryption error {:?}", err);
                        logger::info!("Fall back to Application Encryption");
                        Self::batch_encrypt(masked_data, key, crypt_algo).await
                    }
                }
            }
        }

        // Do not remove the `skip_all` as the key would be logged otherwise
        #[instrument(skip_all)]
        async fn batch_decrypt_via_api(
            state: &KeyManagerState,
            encrypted_data: FxHashMap<String, Encryption>,
            identifier: Identifier,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<FxHashMap<String, Self>, errors::CryptoError> {
            // If encryption service is not enabled, fall back to application encryption or else call encryption service
            if !state.is_encryption_service_enabled() {
                Self::batch_decrypt(encrypted_data, key, crypt_algo).await
            } else {
                let result: Result<
                    BatchDecryptDataResponse,
                    error_stack::Report<errors::KeyManagerClientError>,
                > = call_encryption_service(
                    state,
                    Method::POST,
                    "data/decrypt",
                    TransientBatchDecryptDataRequest::from((encrypted_data.clone(), identifier)),
                )
                .await;
                let decrypted = match result {
                    Ok(response) => {
                        ForeignTryFrom::foreign_try_from((encrypted_data.clone(), response))
                    }
                    Err(err) => {
                        logger::error!("Decryption error {:?}", err);
                        Err(err.change_context(errors::CryptoError::DecodingFailed))
                    }
                };
                match decrypted {
                    Ok(de) => Ok(de),
                    Err(_) => {
                        metrics::DECRYPTION_API_FAILURES.add(1, &[]);
                        logger::info!("Fall back to Application Decryption");
                        Self::batch_decrypt(encrypted_data, key, crypt_algo).await
                    }
                }
            }
        }

        // Do not remove the `skip_all` as the key would be logged otherwise
        #[instrument(skip_all)]
        async fn batch_encrypt(
            masked_data: FxHashMap<String, Secret<Vec<u8>, S>>,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<FxHashMap<String, Self>, errors::CryptoError> {
            metrics::APPLICATION_ENCRYPTION_COUNT.add(1, &[]);
            masked_data
                .into_iter()
                .map(|(k, v)| {
                    Ok((
                        k,
                        Self::new(
                            v.clone(),
                            crypt_algo.encode_message(key, v.peek_secret())?.into(),
                        ),
                    ))
                })
                .collect()
        }

        // Do not remove the `skip_all` as the key would be logged otherwise
        #[instrument(skip_all)]
        async fn batch_decrypt(
            encrypted_data: FxHashMap<String, Encryption>,
            key: &[u8],
            crypt_algo: V,
        ) -> CustomResult<FxHashMap<String, Self>, errors::CryptoError> {
            metrics::APPLICATION_DECRYPTION_COUNT.add(1, &[]);
            encrypted_data
                .into_iter()
                .map(|(k, v)| {
                    let original = v.into_inner();
                    let data =
                        decrypt_resolving_format_ambiguity(original.clone(), key, &crypt_algo)?;
                    Ok((k, Self::new(data.expose_secret().into(), original)))
                })
                .collect()
        }
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct EncryptedJsonType<T>(T);

impl<T> EncryptedJsonType<T> {
    pub fn inner(&self) -> &T {
        &self.0
    }

    pub fn into_inner(self) -> T {
        self.0
    }
}

impl<T> From<T> for EncryptedJsonType<T> {
    fn from(value: T) -> Self {
        Self(value)
    }
}

impl<T> std::ops::Deref for EncryptedJsonType<T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        self.inner()
    }
}

/// Type alias for `Option<Encryptable<Secret<EncryptedJsonType<T>>>>`
pub type OptionalEncryptableJsonType<T> = Option<crypto::Encryptable<Secret<EncryptedJsonType<T>>>>;

pub trait Lift<U> {
    type SelfWrapper<T>;
    type OtherWrapper<T, E>;

    fn lift<Func, E, V>(self, func: Func) -> Self::OtherWrapper<V, E>
    where
        Func: Fn(Self::SelfWrapper<U>) -> Self::OtherWrapper<V, E>;
}

impl<U> Lift<U> for Option<U> {
    type SelfWrapper<T> = Option<T>;
    type OtherWrapper<T, E> = CustomResult<Option<T>, E>;

    fn lift<Func, E, V>(self, func: Func) -> Self::OtherWrapper<V, E>
    where
        Func: Fn(Self::SelfWrapper<U>) -> Self::OtherWrapper<V, E>,
    {
        func(self)
    }
}

#[async_trait]
pub trait AsyncLift<U> {
    type SelfWrapper<T>;
    type OtherWrapper<T, E>;

    async fn async_lift<Func, F, E, V>(self, func: Func) -> Self::OtherWrapper<V, E>
    where
        Func: Fn(Self::SelfWrapper<U>) -> F + Send + Sync,
        F: futures::Future<Output = Self::OtherWrapper<V, E>> + Send;
}

#[async_trait]
impl<U, V: Lift<U> + Lift<U, SelfWrapper<U> = V> + Send> AsyncLift<U> for V {
    type SelfWrapper<T> = <V as Lift<U>>::SelfWrapper<T>;
    type OtherWrapper<T, E> = <V as Lift<U>>::OtherWrapper<T, E>;

    async fn async_lift<Func, F, E, W>(self, func: Func) -> Self::OtherWrapper<W, E>
    where
        Func: Fn(Self::SelfWrapper<U>) -> F + Send + Sync,
        F: futures::Future<Output = Self::OtherWrapper<W, E>> + Send,
    {
        func(self).await
    }
}

#[inline]
async fn encrypt<E: Clone, S>(
    state: &KeyManagerState,
    table_name: &str,
    inner: Secret<E, S>,
    identifier: Identifier,
    key: &[u8],
) -> CustomResult<crypto::Encryptable<Secret<E, S>>, CryptoError>
where
    S: hyperswitch_masking::Strategy<E>,
    crypto::Encryptable<Secret<E, S>>: TypeEncryption<E, crypto::GcmAes256, S>,
{
    record_operation_time(
        crypto::Encryptable::encrypt_via_api(state, inner, identifier, key, crypto::GcmAes256),
        &metrics::ENCRYPTION_TIME,
        router_env::metric_attributes!(("table", table_name.to_owned())),
    )
    .await
}

#[inline]
async fn encrypt_locally<E: Clone, S>(
    table_name: &str,
    inner: Secret<E, S>,
    key: &[u8],
) -> CustomResult<crypto::Encryptable<Secret<E, S>>, CryptoError>
where
    S: hyperswitch_masking::Strategy<E>,
    crypto::Encryptable<Secret<E, S>>: TypeEncryption<E, crypto::GcmAes256, S>,
{
    record_operation_time(
        crypto::Encryptable::encrypt(inner, key, crypto::GcmAes256),
        &metrics::ENCRYPTION_TIME,
        router_env::metric_attributes!(("table", table_name.to_owned())),
    )
    .await
}

#[inline]
async fn batch_encrypt<E: Clone, S>(
    state: &KeyManagerState,
    table_name: &str,
    inner: FxHashMap<String, Secret<E, S>>,
    identifier: Identifier,
    key: &[u8],
) -> CustomResult<FxHashMap<String, crypto::Encryptable<Secret<E, S>>>, CryptoError>
where
    S: hyperswitch_masking::Strategy<E>,
    crypto::Encryptable<Secret<E, S>>: TypeEncryption<E, crypto::GcmAes256, S>,
{
    if !inner.is_empty() {
        record_operation_time(
            crypto::Encryptable::batch_encrypt_via_api(
                state,
                inner,
                identifier,
                key,
                crypto::GcmAes256,
            ),
            &metrics::ENCRYPTION_TIME,
            router_env::metric_attributes!(("table", table_name.to_owned())),
        )
        .await
    } else {
        Ok(FxHashMap::default())
    }
}

#[inline]
async fn encrypt_optional<E: Clone, S>(
    state: &KeyManagerState,
    table_name: &str,
    inner: Option<Secret<E, S>>,
    identifier: Identifier,
    key: &[u8],
) -> CustomResult<Option<crypto::Encryptable<Secret<E, S>>>, CryptoError>
where
    Secret<E, S>: Send,
    S: hyperswitch_masking::Strategy<E>,
    crypto::Encryptable<Secret<E, S>>: TypeEncryption<E, crypto::GcmAes256, S>,
{
    inner
        .async_map(|f| encrypt(state, table_name, f, identifier, key))
        .await
        .transpose()
}

#[inline]
async fn decrypt_optional<T: Clone, S: hyperswitch_masking::Strategy<T>>(
    state: &KeyManagerState,
    table_name: &str,
    inner: Option<Encryption>,
    identifier: Identifier,
    key: &[u8],
) -> CustomResult<Option<crypto::Encryptable<Secret<T, S>>>, CryptoError>
where
    crypto::Encryptable<Secret<T, S>>: TypeEncryption<T, crypto::GcmAes256, S>,
{
    inner
        .async_map(|item| decrypt(state, table_name, item, identifier, key))
        .await
        .transpose()
}

#[inline]
async fn decrypt<T: Clone, S: hyperswitch_masking::Strategy<T>>(
    state: &KeyManagerState,
    table_name: &str,
    inner: Encryption,
    identifier: Identifier,
    key: &[u8],
) -> CustomResult<crypto::Encryptable<Secret<T, S>>, CryptoError>
where
    crypto::Encryptable<Secret<T, S>>: TypeEncryption<T, crypto::GcmAes256, S>,
{
    record_operation_time(
        crypto::Encryptable::decrypt_via_api(state, inner, identifier, key, crypto::GcmAes256),
        &metrics::DECRYPTION_TIME,
        router_env::metric_attributes!(("table", table_name.to_owned())),
    )
    .await
}

#[inline]
async fn decrypt_locally<T: Clone, S: hyperswitch_masking::Strategy<T>>(
    table_name: &str,
    inner: Encryption,
    key: &[u8],
) -> CustomResult<crypto::Encryptable<Secret<T, S>>, CryptoError>
where
    crypto::Encryptable<Secret<T, S>>: TypeEncryption<T, crypto::GcmAes256, S>,
{
    record_operation_time(
        crypto::Encryptable::decrypt(inner, key, crypto::GcmAes256),
        &metrics::DECRYPTION_TIME,
        router_env::metric_attributes!(("table", table_name.to_owned())),
    )
    .await
}

#[inline]
async fn batch_decrypt<E: Clone, S>(
    state: &KeyManagerState,
    table_name: &str,
    inner: FxHashMap<String, Encryption>,
    identifier: Identifier,
    key: &[u8],
) -> CustomResult<FxHashMap<String, crypto::Encryptable<Secret<E, S>>>, CryptoError>
where
    S: hyperswitch_masking::Strategy<E>,
    crypto::Encryptable<Secret<E, S>>: TypeEncryption<E, crypto::GcmAes256, S>,
{
    if !inner.is_empty() {
        record_operation_time(
            crypto::Encryptable::batch_decrypt_via_api(
                state,
                inner,
                identifier,
                key,
                crypto::GcmAes256,
            ),
            &metrics::DECRYPTION_TIME,
            router_env::metric_attributes!(("table", table_name.to_owned())),
        )
        .await
    } else {
        Ok(FxHashMap::default())
    }
}

pub enum CryptoOperation<T: Clone, S: hyperswitch_masking::Strategy<T>> {
    Encrypt(Secret<T, S>),
    EncryptOptional(Option<Secret<T, S>>),
    EncryptLocally(Secret<T, S>),
    Decrypt(Encryption),
    DecryptOptional(Option<Encryption>),
    DecryptLocally(Encryption),
    BatchEncrypt(FxHashMap<String, Secret<T, S>>),
    BatchDecrypt(FxHashMap<String, Encryption>),
}

#[derive(router_derive::TryGetEnumVariant)]
#[error(CryptoError::EncodingFailed)]
pub enum CryptoOutput<T: Clone, S: hyperswitch_masking::Strategy<T>> {
    Operation(crypto::Encryptable<Secret<T, S>>),
    OptionalOperation(Option<crypto::Encryptable<Secret<T, S>>>),
    BatchOperation(FxHashMap<String, crypto::Encryptable<Secret<T, S>>>),
}

/// What deja needs of a value that is encrypted or decrypted here: to write it into a
/// recording and read it back. Nothing when deja is compiled out.
#[cfg(feature = "deja")]
pub trait DejaCryptoValue: serde::Serialize + serde::de::DeserializeOwned + 'static {}
#[cfg(feature = "deja")]
impl<T> DejaCryptoValue for T where T: serde::Serialize + serde::de::DeserializeOwned + 'static {}
#[cfg(not(feature = "deja"))]
pub trait DejaCryptoValue {}
#[cfg(not(feature = "deja"))]
impl<T> DejaCryptoValue for T {}

/// deja: the one place every field is encrypted and decrypted, recorded as one call.
///
/// A recording holds stand-ins, and real cryptography cannot turn a stand-in ciphertext back
/// into a stand-in plaintext. So replay answers this call from the recording, by the operation
/// and its data; the key is not part of what is matched, as replay has its own. A call the
/// recording has no answer for runs for real.
#[cfg(feature = "deja")]
mod deja_crypto {
    use common_utils::{
        crypto::Encryptable, encryption::Encryption, errors::CryptoError, secret::PeekSecret,
    };
    use error_stack::report;
    use hyperswitch_masking::{Secret, Strategy};
    use router_env::deja_stand_in::{capture, capture_secret};
    use serde_json::{json, Value};

    use super::{CryptoOperation, CryptoOutput, DejaCryptoValue, Identifier};
    use crate::type_encryption::EncryptionStrategy;

    pub(super) const BOUNDARY: &str = "crypto";
    pub(super) const COMPONENT: &str = "hyperswitch_domain_models::type_encryption";
    pub(super) const OPERATION: &str = "crypto_operation";

    pub(super) fn args<T, S>(
        table_name: &str,
        operation: &CryptoOperation<T, S>,
        identifier: &Identifier,
    ) -> Value
    where
        T: Clone + DejaCryptoValue,
        S: Strategy<T>,
    {
        let (name, data) = match operation {
            CryptoOperation::Encrypt(data) => ("Encrypt", capture_secret(data.peek_secret())),
            CryptoOperation::EncryptOptional(data) => (
                "EncryptOptional",
                data.as_ref()
                    .map_or(Value::Null, |data| capture_secret(data.peek_secret())),
            ),
            CryptoOperation::EncryptLocally(data) => {
                ("EncryptLocally", capture_secret(data.peek_secret()))
            }
            CryptoOperation::Decrypt(data) => ("Decrypt", capture(data)),
            CryptoOperation::DecryptOptional(data) => ("DecryptOptional", capture(data)),
            CryptoOperation::DecryptLocally(data) => ("DecryptLocally", capture(data)),
            CryptoOperation::BatchEncrypt(data) => (
                "BatchEncrypt",
                Value::Object(
                    data.iter()
                        .map(|(name, data)| (name.clone(), capture_secret(data.peek_secret())))
                        .collect(),
                ),
            ),
            CryptoOperation::BatchDecrypt(data) => ("BatchDecrypt", capture(data)),
        };
        json!({ "table": table_name, "operation": name, "data": data, "identifier": identifier })
    }

    fn encryptable<T, S>(value: &Encryptable<Secret<T, S>>) -> Value
    where
        T: Clone + DejaCryptoValue,
        S: Strategy<T>,
    {
        json!({
            "inner": capture_secret(value.get_inner().peek_secret()),
            "encrypted": capture(&value.clone().into_encrypted()),
        })
    }

    fn rebuilt<T, S>(mut recorded: Value) -> Option<Encryptable<Secret<T, S>>>
    where
        T: Clone + DejaCryptoValue,
        S: Strategy<T>,
    {
        let inner: T = deja::canonical::from_value(recorded.get_mut("inner")?.take()).ok()?;
        let inner: Secret<T, S> = Secret::new(inner);
        let encrypted: Secret<Vec<u8>, EncryptionStrategy> =
            deja::canonical::from_value(recorded.get_mut("encrypted")?.take()).ok()?;
        Some(Encryptable::new(inner, encrypted))
    }

    pub(super) fn result<T, S>(
        out: &error_stack::Result<CryptoOutput<T, S>, CryptoError>,
    ) -> (Value, bool)
    where
        T: Clone + DejaCryptoValue,
        S: Strategy<T>,
    {
        match out {
            Ok(CryptoOutput::Operation(value)) => (json!({ "one": encryptable(value) }), false),
            Ok(CryptoOutput::OptionalOperation(value)) => (
                json!({ "optional": value.as_ref().map(encryptable) }),
                false,
            ),
            Ok(CryptoOutput::BatchOperation(values)) => {
                let values: serde_json::Map<String, Value> = values
                    .iter()
                    .map(|(name, value)| (name.clone(), encryptable(value)))
                    .collect();
                (json!({ "batch": values }), false)
            }
            Err(error) => (json!({ "error": error.current_context() }), true),
        }
    }

    /// The outcome a recording holds as `recorded`, or `None` when it does not read back.
    pub(super) fn recorded_result<T, S>(
        mut recorded: Value,
    ) -> Option<error_stack::Result<CryptoOutput<T, S>, CryptoError>>
    where
        T: Clone + DejaCryptoValue,
        S: Strategy<T>,
    {
        let fields = recorded.as_object_mut()?;
        if let Some(one) = fields.remove("one") {
            return Some(Ok(CryptoOutput::Operation(rebuilt(one)?)));
        }
        if let Some(optional) = fields.remove("optional") {
            return Some(Ok(CryptoOutput::OptionalOperation(match optional {
                Value::Null => None,
                value => Some(rebuilt(value)?),
            })));
        }
        if let Some(Value::Object(batch)) = fields.remove("batch") {
            let values = batch
                .into_iter()
                .map(|(name, value)| Some((name, rebuilt(value)?)))
                .collect::<Option<_>>()?;
            return Some(Ok(CryptoOutput::BatchOperation(values)));
        }
        let error: CryptoError = serde_json::from_value(fields.remove("error")?).ok()?;
        Some(Err(report!(error)))
    }

    // `Encryption` is only named here so a change to what is captured shows up as an error.
    #[allow(dead_code)]
    fn captures_ciphertext(value: &Encryption) -> Value {
        capture(value)
    }
}

// Do not remove the `skip_all` as the key would be logged otherwise
#[instrument(skip_all, fields(table = table_name))]
pub async fn crypto_operation<T, S>(
    state: &KeyManagerState,
    table_name: &str,
    operation: CryptoOperation<T, S>,
    identifier: Identifier,
    key: &[u8],
) -> CustomResult<CryptoOutput<T, S>, CryptoError>
where
    T: Clone + Send + DejaCryptoValue,
    S: hyperswitch_masking::Strategy<T>,
    Secret<T, S>: Send,
    crypto::Encryptable<Secret<T, S>>: TypeEncryption<T, crypto::GcmAes256, S>,
{
    #[cfg(feature = "deja")]
    if deja::__private::observation_is_active() {
        let caller = std::panic::Location::caller();
        let spec = || {
            deja::__private::BoundarySpec::new(
                deja_crypto::BOUNDARY,
                deja_crypto::COMPONENT,
                deja_crypto::OPERATION,
            )
        };
        let args = deja_crypto::args(table_name, &operation, &identifier);
        if matches!(
            deja::__private::runtime_mode(),
            deja::__private::RuntimeMode::Replay
        ) {
            let deja::__private::SubstitutePeek { recorded, token } =
                deja::__private::substitute_peek_boundary(caller, &spec(), &args, None);
            let answer = recorded.and_then(deja_crypto::recorded_result::<T, S>);
            if let Some(token) = token {
                deja::__private::substitute_observe_boundary(
                    token,
                    if answer.is_some() {
                        deja::__private::SubstituteOutcome::Substituted
                    } else {
                        deja::__private::SubstituteOutcome::Synthesized
                    },
                );
            }
            if let Some(answer) = answer {
                return answer;
            }
        } else {
            return deja::__private::record_boundary_async_lazy(
                caller,
                spec(),
                None,
                move || args,
                run_crypto_operation(state, table_name, operation, identifier, key),
                deja_crypto::result::<T, S>,
            )
            .await;
        }
    }
    run_crypto_operation(state, table_name, operation, identifier, key).await
}

async fn run_crypto_operation<T, S>(
    state: &KeyManagerState,
    table_name: &str,
    operation: CryptoOperation<T, S>,
    identifier: Identifier,
    key: &[u8],
) -> CustomResult<CryptoOutput<T, S>, CryptoError>
where
    T: Clone + Send,
    S: hyperswitch_masking::Strategy<T>,
    Secret<T, S>: Send,
    crypto::Encryptable<Secret<T, S>>: TypeEncryption<T, crypto::GcmAes256, S>,
{
    match operation {
        CryptoOperation::Encrypt(data) => {
            let data = encrypt(state, table_name, data, identifier, key).await?;
            Ok(CryptoOutput::Operation(data))
        }
        CryptoOperation::EncryptOptional(data) => {
            let data = encrypt_optional(state, table_name, data, identifier, key).await?;
            Ok(CryptoOutput::OptionalOperation(data))
        }
        CryptoOperation::EncryptLocally(data) => {
            let data = encrypt_locally(table_name, data, key).await?;
            Ok(CryptoOutput::Operation(data))
        }
        CryptoOperation::Decrypt(data) => {
            let data = decrypt(state, table_name, data, identifier, key).await?;
            Ok(CryptoOutput::Operation(data))
        }
        CryptoOperation::DecryptOptional(data) => {
            let data = decrypt_optional(state, table_name, data, identifier, key).await?;
            Ok(CryptoOutput::OptionalOperation(data))
        }
        CryptoOperation::DecryptLocally(data) => {
            let data = decrypt_locally(table_name, data, key).await?;
            Ok(CryptoOutput::Operation(data))
        }
        CryptoOperation::BatchEncrypt(data) => {
            let data = batch_encrypt(state, table_name, data, identifier, key).await?;
            Ok(CryptoOutput::BatchOperation(data))
        }
        CryptoOperation::BatchDecrypt(data) => {
            let data = batch_decrypt(state, table_name, data, identifier, key).await?;
            Ok(CryptoOutput::BatchOperation(data))
        }
    }
}

#[inline]
fn obtain_data_to_decrypt_locally<S>(
    encrypted_data: Secret<Vec<u8>, S>,
) -> CustomResult<Secret<Vec<u8>, S>, CryptoError>
where
    S: hyperswitch_masking::Strategy<Vec<u8>>,
{
    use base64::Engine;
    use common_utils::consts::BASE64_ENGINE;
    use error_stack::ResultExt;

    if let Some((_version, base64_encoded_data)) =
        split_version_prefix(encrypted_data.peek_secret())
    {
        // Data encrypted by encryption service.
        // Split data at colon (to remove version prefix), base64 decode and then proceed with decryption.
        router_env::logger::debug!("Attempting to decrypt data encrypted by encryption service");
        BASE64_ENGINE
            .decode(base64_encoded_data)
            .change_context(CryptoError::DecodingFailed)
            .attach_printable("base64 decoding encrypted data failed")
            .map(Secret::new)
    } else {
        // Data encrypted by hyperswitch locally, proceed with decryption directly.
        router_env::logger::debug!("Attempting to decrypt data encrypted locally");
        Ok(encrypted_data)
    }
}

/// Tries the remote-tagged format first, then retries as bare local ciphertext — local
/// ciphertext occasionally collides with the version-prefix pattern by chance.
#[inline]
fn decrypt_resolving_format_ambiguity<V: crypto::DecodeMessage>(
    original: Secret<Vec<u8>, EncryptionStrategy>,
    key: &[u8],
    crypt_algo: &V,
) -> CustomResult<Secret<Vec<u8>>, CryptoError> {
    // The plaintext is a secret from the moment it exists.
    if split_version_prefix(original.peek_secret()).is_some() {
        let remote_format_attempt = obtain_data_to_decrypt_locally(original.clone())
            .and_then(|stripped| crypt_algo.decode_message(key, stripped));

        match remote_format_attempt {
            Ok(data) => Ok(Secret::new(data)),
            Err(first_err) => match crypt_algo.decode_message(key, original) {
                Ok(data) => {
                    metrics::LOCAL_DECRYPT_PREFIX_COLLISION_RECOVERED.add(1, &[]);
                    logger::info!("Recovered from a version-prefix collision on local ciphertext");
                    Ok(Secret::new(data))
                }
                Err(_) => Err(first_err),
            },
        }
    } else {
        // No prefix match at all means there was never a second interpretation to try — this
        // *is* the local-format attempt. Decode directly: no retry, no extra clone.
        crypt_algo.decode_message(key, original).map(Secret::new)
    }
}

#[inline]
/// Attempt to split a version prefix (e.g., "v1:", "v2:") from encrypted bytes.
/// Only checks the first few bytes to avoid false positives from ':' appearing in encrypted data.
/// Returns (version_prefix, data_after_colon) if a valid version prefix is found, `None` otherwise.
fn split_version_prefix(encrypted_bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    // Only check first 5 bytes for version pattern
    const MAX_PREFIX_LEN: usize = 5;

    // A valid version prefix must start with 'v'
    if encrypted_bytes.first() != Some(&b'v') {
        return None;
    }

    // Search limit to find the ':' is bounded by input length,
    // so all get() calls with indices < search_limit should succeed
    let search_limit = MAX_PREFIX_LEN.min(encrypted_bytes.len());

    for index in 1..search_limit {
        match encrypted_bytes.get(index) {
            // Checking for index > 1 to ensure at least one digit exists between 'v' and ':'
            Some(&b':') if index > 1 => {
                let prefix = encrypted_bytes.get(..index)?;
                let rest = encrypted_bytes.get(index + 1..)?;
                return Some((prefix, rest));
            }

            Some(&b) if b.is_ascii_digit() => continue,

            // Invalid character in version prefix
            _ => return None,
        }
    }

    // No colon found within the search limit
    None
}

pub(crate) mod metrics {
    use router_env::{counter_metric, global_meter, histogram_metric_f64};

    global_meter!(GLOBAL_METER, "ROUTER_API");

    // Encryption and Decryption metrics
    histogram_metric_f64!(ENCRYPTION_TIME, GLOBAL_METER);
    histogram_metric_f64!(DECRYPTION_TIME, GLOBAL_METER);
    counter_metric!(ENCRYPTION_API_FAILURES, GLOBAL_METER);
    counter_metric!(DECRYPTION_API_FAILURES, GLOBAL_METER);
    counter_metric!(APPLICATION_ENCRYPTION_COUNT, GLOBAL_METER);
    counter_metric!(APPLICATION_DECRYPTION_COUNT, GLOBAL_METER);
    // A version-prefix collision on local ciphertext was recovered via retry.
    counter_metric!(LOCAL_DECRYPT_PREFIX_COLLISION_RECOVERED, GLOBAL_METER);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Scripted `DecodeMessage`: succeeds only for the exact bytes in `accepts`. Stands in for
    /// real AES-GCM ciphertext, which we can't hand-construct (nonce isn't controllable here).
    /// Counts calls so tests can assert the retry doesn't fire when it structurally can't help.
    struct FixedInputDecoder {
        accepts: Vec<u8>,
        plaintext: Vec<u8>,
        calls: std::cell::Cell<u32>,
    }

    impl crypto::DecodeMessage for FixedInputDecoder {
        fn decode_message(
            &self,
            _secret: &[u8],
            msg: Secret<Vec<u8>, EncryptionStrategy>,
        ) -> CustomResult<Vec<u8>, CryptoError> {
            self.calls.set(self.calls.get() + 1);
            if msg.peek_secret() == self.accepts.as_slice() {
                Ok(self.plaintext.clone())
            } else {
                Err(CryptoError::DecodingFailed.into())
            }
        }
    }

    #[test]
    fn test_decrypt_resolving_format_ambiguity_recovers_from_prefix_collision() {
        // Starts with "v0:" (matches split_version_prefix) followed by non-base64 bytes, so the
        // remote-format attempt fails and must fall back to decrypting `original` as-is.
        let original: Secret<Vec<u8>, EncryptionStrategy> =
            Secret::new(b"v0:\x01\x02\x03not-valid-base64!!".to_vec());
        let decoder = FixedInputDecoder {
            accepts: original.peek_secret().clone(),
            plaintext: b"real plaintext".to_vec(),
            calls: std::cell::Cell::new(0),
        };

        let result = decrypt_resolving_format_ambiguity(original, b"irrelevant-key", &decoder);

        assert_eq!(result.unwrap(), b"real plaintext".to_vec());
        assert_eq!(decoder.calls.get(), 1, "stripped bytes never validly base64-decode here, so only the retry call should ever reach decode_message");
    }

    #[test]
    fn test_decrypt_resolving_format_ambiguity_propagates_error_when_both_attempts_fail() {
        // Neither interpretation succeeds here — the retry must not mask real corruption.
        let original: Secret<Vec<u8>, EncryptionStrategy> =
            Secret::new(b"v0:\x01\x02\x03not-valid-base64!!".to_vec());
        let decoder = FixedInputDecoder {
            accepts: b"something-else-entirely".to_vec(),
            plaintext: b"unreachable".to_vec(),
            calls: std::cell::Cell::new(0),
        };

        let result = decrypt_resolving_format_ambiguity(original, b"irrelevant-key", &decoder);

        assert!(result.is_err());
        assert_eq!(
            decoder.calls.get(),
            1,
            "same reasoning as the recovery test — only the retry call reaches decode_message"
        );
    }

    #[test]
    fn test_decrypt_resolving_format_ambiguity_skips_retry_without_a_prefix_match() {
        // No "v<digit>:" prefix at all — this *is* the local-format attempt already, so a
        // failure here must not trigger a second, byte-identical decode_message call.
        let original: Secret<Vec<u8>, EncryptionStrategy> =
            Secret::new(b"not-tagged-at-all".to_vec());
        let decoder = FixedInputDecoder {
            accepts: b"never-matches".to_vec(),
            plaintext: b"unreachable".to_vec(),
            calls: std::cell::Cell::new(0),
        };

        let result = decrypt_resolving_format_ambiguity(original, b"irrelevant-key", &decoder);

        assert!(result.is_err());
        assert_eq!(
            decoder.calls.get(),
            1,
            "no prefix matched, so decode_message must be called exactly once, not retried"
        );
    }

    #[test]
    fn test_split_version_prefix_valid_minimal() {
        let input = b"v1:data";
        let result = split_version_prefix(input);
        assert_eq!(result, Some((&b"v1"[..], &b"data"[..])));
    }

    #[test]
    fn test_split_version_prefix_valid_multiple_digits() {
        let input = b"v12:data";
        let result = split_version_prefix(input);
        assert_eq!(result, Some((&b"v12"[..], &b"data"[..])));

        let input = b"v123:data";
        let result = split_version_prefix(input);
        assert_eq!(result, Some((&b"v123"[..], &b"data"[..])));
    }

    #[test]
    fn test_split_version_prefix_valid_empty_data() {
        let input = b"v1:";
        let result = split_version_prefix(input);
        assert_eq!(result, Some((&b"v1"[..], &b""[..])));
    }

    #[test]
    fn test_split_version_prefix_valid_single_char_data() {
        let input = b"v1:x";
        let result = split_version_prefix(input);
        assert_eq!(result, Some((&b"v1"[..], &b"x"[..])));
    }

    #[test]
    fn test_split_version_prefix_valid_at_boundary() {
        // "v99:" is 4 bytes total, within the 5-byte limit
        let input = b"v99:data";
        let result = split_version_prefix(input);
        assert_eq!(result, Some((&b"v99"[..], &b"data"[..])));
    }

    #[test]
    fn test_split_version_prefix_valid_long_data() {
        let input = b"v1:this_is_a_very_long_piece_of_data";
        let result = split_version_prefix(input);
        assert_eq!(
            result,
            Some((&b"v1"[..], &b"this_is_a_very_long_piece_of_data"[..]))
        );
    }

    #[test]
    fn test_split_version_prefix_invalid_no_digits() {
        // "v:" has no digits between 'v' and ':'
        let input = b"v:data";
        let result = split_version_prefix(input);
        assert_eq!(result, None);
    }

    #[test]
    fn test_split_version_prefix_invalid_non_digit() {
        let input = b"vx:data";
        let result = split_version_prefix(input);
        assert_eq!(result, None);
    }

    #[test]
    fn test_split_version_prefix_invalid_digit_then_non_digit() {
        let input = b"v1x:data";
        let result = split_version_prefix(input);
        assert_eq!(result, None);
    }

    #[test]
    fn test_split_version_prefix_invalid_missing_colon() {
        let input = b"v1";
        let result = split_version_prefix(input);
        assert_eq!(result, None);

        let input = b"v123";
        let result = split_version_prefix(input);
        assert_eq!(result, None);
    }

    #[test]
    fn test_split_version_prefix_invalid_no_v_prefix() {
        let input = b"x1:data";
        let result = split_version_prefix(input);
        assert_eq!(result, None);

        let input = b"1:data";
        let result = split_version_prefix(input);
        assert_eq!(result, None);
    }

    #[test]
    fn test_split_version_prefix_invalid_uppercase_v() {
        let input = b"V1:data";
        let result = split_version_prefix(input);
        assert_eq!(result, None);
    }

    #[test]
    fn test_split_version_prefix_invalid_empty_input() {
        let input = b"";
        let result = split_version_prefix(input);
        assert_eq!(result, None);
    }

    #[test]
    fn test_split_version_prefix_invalid_just_v() {
        let input = b"v";
        let result = split_version_prefix(input);
        assert_eq!(result, None);
    }

    #[test]
    fn test_split_version_prefix_invalid_exceeds_limit() {
        // "v999:" is 5 bytes, which equals MAX_PREFIX_LEN
        // The search_limit will be 5, so the loop goes from 1..5 (indices 1,2,3,4)
        // Index 4 would be ':', but we need to check if this is found
        let input = b"v999:data";
        let result = split_version_prefix(input);
        assert_eq!(result, Some((&b"v999"[..], &b"data"[..])));

        // "v9999:" is 6 bytes, exceeds MAX_PREFIX_LEN of 5
        // The search_limit will be 5, loop from 1..5 (indices 1,2,3,4)
        // Index 4 is '9', not ':', so no colon found within limit
        let input = b"v9999:data";
        let result = split_version_prefix(input);
        assert_eq!(result, None);
    }

    #[test]
    fn test_split_version_prefix_binary_data_after_colon() {
        let input = b"v1:\x00\x01\x02\xff";
        let result = split_version_prefix(input);
        assert_eq!(result, Some((&b"v1"[..], &b"\x00\x01\x02\xff"[..])));
    }

    #[test]
    fn test_split_version_prefix_special_chars_in_data() {
        let input = b"v2:data!@#$%^&*()";
        let result = split_version_prefix(input);
        assert_eq!(result, Some((&b"v2"[..], &b"data!@#$%^&*()"[..])));
    }

    #[test]
    fn test_split_version_prefix_colon_in_data() {
        // Colon after the first colon should be part of data
        let input = b"v1:data:more:colons";
        let result = split_version_prefix(input);
        assert_eq!(result, Some((&b"v1"[..], &b"data:more:colons"[..])));
    }

    #[test]
    fn test_split_version_prefix_zero_version() {
        let input = b"v0:data";
        let result = split_version_prefix(input);
        assert_eq!(result, Some((&b"v0"[..], &b"data"[..])));
    }

    #[test]
    fn test_split_version_prefix_leading_zeros() {
        let input = b"v01:data";
        let result = split_version_prefix(input);
        assert_eq!(result, Some((&b"v01"[..], &b"data"[..])));

        let input = b"v001:data";
        let result = split_version_prefix(input);
        assert_eq!(result, Some((&b"v001"[..], &b"data"[..])));
    }
}
