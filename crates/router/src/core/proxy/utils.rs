use api_models::{payment_methods::PaymentMethodId, proxy as proxy_api_models};
use common_utils::{
    crypto::{DecodeMessage, GcmAes256},
    encryption::Encryption,
    ext_traits::{BytesExt, Encode, OptionExt},
    id_type,
};
use error_stack::ResultExt;
use hyperswitch_domain_models::{payment_method_data, payment_methods};
use hyperswitch_masking::{Mask, PeekInterface};
use serde_json::Value;
use storage_impl::behaviour::Conversion;

use crate::{
    core::{
        errors::{self, RouterResult},
        payment_methods::{
            cards, fetch_payment_method_by_storage, resolve_storage_type_from_token, vault,
        },
    },
    routes::SessionState,
    types::{domain, payment_methods as pm_types},
};

pub struct ProxyRequestWrapper(pub proxy_api_models::ProxyRequest);
pub enum ProxyRecord {
    PaymentMethodRecord(Box<domain::PaymentMethod>),
    VolatilePaymentMethodRecord(Box<domain::PaymentMethod>),
    TokenizationRecord(Box<domain::Tokenization>),
}

impl ProxyRequestWrapper {
    pub async fn get_proxy_record(
        &self,
        state: &SessionState,
        provider: &domain::Provider,
    ) -> RouterResult<ProxyRecord> {
        let proxy_record = self.fetch_proxy_record(state, provider).await?;
        proxy_record.validate_ownership(provider)?;
        Ok(proxy_record)
    }

    async fn fetch_proxy_record(
        &self,
        state: &SessionState,
        provider: &domain::Provider,
    ) -> RouterResult<ProxyRecord> {
        let token = &self.0.token;

        match self.0.token_type {
            proxy_api_models::TokenType::PaymentMethodId => {
                let pm_id = PaymentMethodId {
                    payment_method_id: token.clone(),
                };
                let pm_id =
                    id_type::GlobalPaymentMethodId::generate_from_string(pm_id.payment_method_id);

                let payment_method_record = state
                    .store
                    .find_payment_method(
                        provider.get_key_store(),
                        &pm_id,
                        provider.get_account().storage_scheme,
                    )
                    .await
                    .change_context(errors::ApiErrorResponse::PaymentMethodNotFound)?;
                Ok(ProxyRecord::PaymentMethodRecord(Box::new(
                    payment_method_record,
                )))
            }
            proxy_api_models::TokenType::TokenizationId => {
                let token_id = id_type::GlobalTokenId::from_string(token.clone().as_str())
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable(
                        "Error while coneverting from string to GlobalTokenId type",
                    )?;
                let db = state.store.as_ref();

                let tokenization_record = db
                    .get_entity_id_vault_id_by_token_id(&token_id, provider.get_key_store())
                    .await
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Error while fetching tokenization record from vault")?;

                Ok(ProxyRecord::TokenizationRecord(Box::new(
                    tokenization_record,
                )))
            }
            proxy_api_models::TokenType::VolatilePaymentMethodId => {
                let pm_id = token.as_str();
                let encryption_key = provider.get_key_store().key.get_inner();

                let redis_conn = state
                    .store
                    .get_redis_conn()
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Failed to get redis connection")?;

                let response = redis_conn.get_key::<bytes::Bytes>(&pm_id.into()).await;

                let payment_method_record = match response {
                    Ok(resp) => {
                        let payment_method = resp
                            .parse_struct::<diesel_models::PaymentMethod>("PaymentMethod")
                            .change_context(errors::ApiErrorResponse::InternalServerError)
                            .attach_printable("Error getting PaymentMethod from redis")?;

                        let keymanager_state = &state.into();

                        let domain_payment_method = domain::PaymentMethod::convert_back(
                            keymanager_state,
                            payment_method,
                            provider.get_key_store().key.get_inner(),
                            provider.get_key_store().merchant_id.clone().into(),
                        )
                        .await
                        .change_context(errors::StorageError::EncryptionError)
                        .change_context(errors::ApiErrorResponse::InternalServerError)?;

                        Ok(domain_payment_method)
                    }
                    Err(err) => {
                        Err(err).change_context(errors::ApiErrorResponse::UnprocessableEntity {
                            message: "Token is invalid or expired".into(),
                        })
                    }
                }?;

                Ok(ProxyRecord::VolatilePaymentMethodRecord(Box::new(
                    payment_method_record,
                )))
            }
            proxy_api_models::TokenType::PaymentMethodToken => {
                // 1. Resolve parent token (if any) -> storage type & optional token data
                let (storage_type, card_token_data_opt) =
                    resolve_storage_type_from_token(state, token).await?;

                let pm_id = PaymentMethodId {
                    payment_method_id: token.clone(),
                };

                // 2. Fetch payment method record based on resolved storage type
                let (storage_type, payment_method) = fetch_payment_method_by_storage(
                    state,
                    provider,
                    &pm_id,
                    storage_type,
                    card_token_data_opt,
                )
                .await
                .change_context(errors::ApiErrorResponse::PaymentMethodNotFound)
                .attach_printable("Failed to fetch payment method by storage")?;

                match storage_type {
                    common_enums::enums::StorageType::Persistent => {
                        Ok(ProxyRecord::PaymentMethodRecord(Box::new(payment_method)))
                    }
                    common_enums::enums::StorageType::Volatile => Ok(
                        ProxyRecord::VolatilePaymentMethodRecord(Box::new(payment_method)),
                    ),
                }
            }
        }
    }

    #[cfg_attr(feature = "deja", deja::auto(host = router_env::deja_stand_in::Host, site = "ProxyRequestWrapper::get_headers", makes))]
    pub fn get_headers(&self) -> Vec<(String, hyperswitch_masking::Maskable<String>)> {
        self.0
            .headers
            .as_map()
            .iter()
            .map(|(key, value)| (key.clone(), value.clone().into_masked()))
            .collect()
    }

    /// The connector Content-Type, parsed once for the whole proxy flow. An invalid
    /// Content-Type is rejected, and so are conflicting duplicates.
    pub fn get_content_type(
        &self,
    ) -> RouterResult<Option<common_utils::request::ConnectorContentType<'_>>> {
        self.0
            .headers
            .get("content-type")
            .map_err(|_| errors::ApiErrorResponse::InvalidRequestData {
                message: "Content-Type header is set more than once with different values".into(),
            })?
            .map(|value| {
                common_utils::request::ConnectorContentType::parse(value).ok_or_else(|| {
                    errors::ApiErrorResponse::InvalidRequestData {
                        message: "Invalid connector Content-Type header".into(),
                    }
                    .into()
                })
            })
            .transpose()
    }

    pub fn get_destination_url(&self) -> &str {
        self.0.destination_url.get_string_repr()
    }

    pub fn get_method(&self) -> common_utils::request::Method {
        self.0.method
    }

    /// The retrieval token, when the proxy was called with one. One-time wallet data
    /// (cryptogram, ECI) is stored under this token, not under the payment method ID.
    pub fn get_retrieval_token(&self) -> Option<&str> {
        match self.0.token_type {
            proxy_api_models::TokenType::PaymentMethodToken => Some(self.0.token.as_str()),
            proxy_api_models::TokenType::PaymentMethodId
            | proxy_api_models::TokenType::VolatilePaymentMethodId
            | proxy_api_models::TokenType::TokenizationId => None,
        }
    }
}

impl ProxyRecord {
    fn get_merchant_id(&self) -> &id_type::MerchantId {
        match self {
            Self::PaymentMethodRecord(payment_method)
            | Self::VolatilePaymentMethodRecord(payment_method) => &payment_method.merchant_id,
            Self::TokenizationRecord(tokenization_record) => &tokenization_record.merchant_id,
        }
    }

    fn validate_ownership(&self, provider: &domain::Provider) -> RouterResult<()> {
        if self.get_merchant_id() != provider.get_account().get_id() {
            return Err(errors::ApiErrorResponse::PaymentMethodNotFound)
                .attach_printable("Proxy token does not belong to the authenticated merchant");
        }
        Ok(())
    }

    fn get_vault_id(&self) -> RouterResult<payment_methods::VaultId> {
        match self {
            Self::PaymentMethodRecord(payment_method) => payment_method
                .locker_id
                .clone()
                .get_required_value("vault_id")
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Locker id not present in Payment Method Entry"),
            Self::TokenizationRecord(tokenization_record) => Ok(
                payment_methods::VaultId::generate(tokenization_record.locker_id.clone()),
            ),
            Self::VolatilePaymentMethodRecord(payment_method) => payment_method
                .locker_id
                .clone()
                .get_required_value("vault_id")
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Locker id not present in Volatile Payment Method Entry"),
        }
    }

    fn get_customer_id(&self) -> RouterResult<Option<id_type::GlobalCustomerId>> {
        match self {
            Self::PaymentMethodRecord(payment_method) => {
                let customer_id = payment_method
                    .customer_id
                    .clone()
                    .get_required_value("customer_id")
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Customer id not present in Payment Method Entry")?;
                Ok(Some(customer_id))
            }
            Self::TokenizationRecord(tokenization_record) => {
                Ok(Some(tokenization_record.customer_id.clone()))
            }
            Self::VolatilePaymentMethodRecord(payment_method) => {
                Ok(payment_method.customer_id.clone())
            }
        }
    }

    pub async fn get_vault_data(
        &self,
        state: &SessionState,
        platform: domain::Platform,
        retrieval_token: Option<&str>,
    ) -> RouterResult<Value> {
        match self {
            Self::PaymentMethodRecord(payment_method) => {
                let customer_id = self
                    .get_customer_id()?
                    .get_required_value("customer_id")
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Locker id not present in Payment Method Entry")?;
                let vault_resp = vault::retrieve_payment_method_from_vault_internal(
                    state,
                    &platform,
                    &self.get_vault_id()?,
                    &customer_id,
                    payment_method.payment_method_type,
                )
                .await
                .change_context(errors::ApiErrorResponse::InternalServerError)
                .attach_printable("Error while fetching data from vault")?;

                let mut vault_data = vault_resp.data;

                // If vault data is card, try to retrieve CVC from redis and attach it
                if vault_data.get_card().is_some() {
                    let payment_method_id_str =
                        payment_method.get_id().get_string_repr().to_string();
                    let key_store = platform.get_provider().get_key_store();

                    match vault::retrieve_cvc_from_payment_token(
                        state,
                        &payment_method_id_str,
                        key_store,
                        vault::CvcReadMode::ReadAndDelete,
                    )
                    .await
                    {
                        Ok(card_cvc) => {
                            vault_data.set_card_cvc(card_cvc);
                        }
                        Err(err) => {
                            router_env::logger::warn!(
                                "Failed to retrieve CVC from redis: {:?}",
                                err
                            );
                        }
                    }
                }

                vault_data_with_wallet_cryptogram(
                    state,
                    &vault_data,
                    retrieval_token,
                    platform.get_provider().get_key_store(),
                )
                .await
            }
            Self::TokenizationRecord(_) => {
                let customer_id = self
                    .get_customer_id()?
                    .get_required_value("customer_id")
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Locker id not present in Tokenization Record")?;
                let vault_request = pm_types::VaultRetrieveRequest {
                    entity_id: customer_id,
                    vault_id: self.get_vault_id()?,
                };

                let vault_data = vault::retrieve_value_from_vault(state, vault_request)
                    .await
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Failed to retrieve vault data")?;

                Ok(vault_data.get("data").cloned().unwrap_or(Value::Null))
            }
            Self::VolatilePaymentMethodRecord(payment_method) => {
                //retrieve from redis
                let vault_id = self.get_vault_id()?;
                let key_store = platform.get_provider().get_key_store();
                let encryption_key = key_store.key.get_inner();

                let redis_conn = state
                    .store
                    .get_redis_conn()
                    .change_context(errors::ApiErrorResponse::InternalServerError)
                    .attach_printable("Failed to get redis connection")?;

                let response = redis_conn
                    .get_and_deserialize_key::<Encryption>(
                        &vault_id.get_string_repr().into(),
                        "Vec<u8>",
                    )
                    .await;

                match response {
                    Ok(resp) => {
                        let decrypted_payload: domain::PaymentMethodVaultingData = cards::decrypt_generic_data(state, Some(resp), key_store)
                            .await
                            .change_context(errors::ApiErrorResponse::InternalServerError)
                            .attach_printable("Failed to decrypt volatile payment method vault data")?.get_required_value("PaymentMethodVaultingData")
                            .change_context(errors::ApiErrorResponse::InternalServerError)
                            .attach_printable("Failed to get required decrypted volatile payment method vault data")?;

                        let mut vault_data = decrypted_payload.clone();

                        // If vault data is card, try to retrieve CVC from redis and attach it
                        if vault_data.get_card().is_some() {
                            let payment_method_id_str =
                                payment_method.get_id().get_string_repr().to_string();
                            let key_store = platform.get_provider().get_key_store();

                            match vault::retrieve_cvc_from_payment_token(
                                state,
                                &payment_method_id_str,
                                key_store,
                                vault::CvcReadMode::ReadAndDelete,
                            )
                            .await
                            {
                                Ok(card_cvc) => {
                                    vault_data.set_card_cvc(card_cvc);
                                }
                                Err(err) => {
                                    router_env::logger::warn!(
                                        "Failed to retrieve CVC from redis: {:?}",
                                        err
                                    );
                                }
                            }
                        }

                        vault_data_with_wallet_cryptogram(
                            state,
                            &vault_data,
                            retrieval_token,
                            platform.get_provider().get_key_store(),
                        )
                        .await
                    }
                    Err(err) => {
                        Err(err).change_context(errors::ApiErrorResponse::UnprocessableEntity {
                            message: "Token is invalid or expired".into(),
                        })
                    }
                }
            }
        }
    }
}

/// Vault data exposed to proxy placeholders. Placeholders resolve by field name anywhere in the JSON
#[derive(Debug, serde::Serialize)]
struct ProxyVaultData<'a> {
    #[serde(flatten)]
    vault_data: &'a domain::PaymentMethodVaultingData,
    #[serde(flatten)]
    wallet_cryptogram: Option<ProxyWalletCryptogram>,
}

/// One-time wallet data, present only when the proxy was called with the retrieval token.
#[derive(Debug, serde::Serialize)]
struct ProxyWalletCryptogram {
    cryptogram: hyperswitch_masking::Secret<String>,
    eci: Option<String>,
}

/// Serializes vault data for placeholder lookup. When the proxy was called with a retrieval token
async fn vault_data_with_wallet_cryptogram(
    state: &SessionState,
    vault_data: &domain::PaymentMethodVaultingData,
    retrieval_token: Option<&str>,
    key_store: &domain::MerchantKeyStore,
) -> RouterResult<Value> {
    let wallet_cryptogram = match (vault_data, retrieval_token) {
        (
            domain::PaymentMethodVaultingData::Wallet(
                payment_method_data::WalletDetail::ApplePayDecryptedData { .. },
            ),
            Some(token),
        ) => vault::consume_wallet_cryptogram::<common_types::payments::ApplePayCryptogramData>(
            state, token, key_store,
        )
        .await?
        .map(|data| ProxyWalletCryptogram {
            cryptogram: data.online_payment_cryptogram,
            eci: data.eci_indicator,
        }),
        (
            domain::PaymentMethodVaultingData::Wallet(
                payment_method_data::WalletDetail::GooglePayDecryptedData { .. },
            ),
            Some(token),
        ) => vault::consume_wallet_cryptogram::<vault::GooglePayCryptogramData>(
            state, token, key_store,
        )
        .await?
        .map(|data| ProxyWalletCryptogram {
            cryptogram: data.cryptogram,
            eci: data.eci_indicator,
        }),
        _ => None,
    };

    ProxyVaultData {
        vault_data,
        wallet_cryptogram,
    }
    .encode_to_value()
    .change_context(errors::ApiErrorResponse::InternalServerError)
    .attach_printable("Failed to serialize vault data")
}

pub fn contains_token(s: &str) -> bool {
    s.contains("{{") && s.contains("$") && s.contains("}}")
}
