use common_utils::{errors::CustomResult, ext_traits::AsyncExt};
use hyperswitch_interfaces::secrets_interface::{
    secret_handler::SecretsHandler,
    secret_state::{RawSecret, SecretStateContainer, SecuredSecret},
    SecretManagementInterface, SecretsManagementError,
};
use hyperswitch_masking::PeekInterface;

use crate::settings::{self, Settings};

#[async_trait::async_trait]
impl SecretsHandler for settings::Database {
    async fn convert_to_raw_secret(
        value: SecretStateContainer<Self, SecuredSecret>,
        secret_management_client: &dyn SecretManagementInterface,
    ) -> CustomResult<SecretStateContainer<Self, RawSecret>, SecretsManagementError> {
        let db = value.get_inner();
        let db_password = secret_management_client
            .get_secret(db.password.clone())
            .await?;
        #[cfg(feature = "mongodb")]
        let mongodb = match db.mongodb.clone() {
            Some(mongodb) => Some(storage_impl::config::MongoDatabase {
                url: secret_management_client.get_secret(mongodb.url).await?,
                ..mongodb
            }),
            None => None,
        };

        Ok(value.transition_state(|db| Self {
            password: db_password,
            #[cfg(feature = "mongodb")]
            mongodb,
            ..db
        }))
    }
}

#[async_trait::async_trait]
impl SecretsHandler for settings::Jwekey {
    async fn convert_to_raw_secret(
        value: SecretStateContainer<Self, SecuredSecret>,
        secret_management_client: &dyn SecretManagementInterface,
    ) -> CustomResult<SecretStateContainer<Self, RawSecret>, SecretsManagementError> {
        let jwekey = value.get_inner();
        let (vault_encryption_key, vault_private_key, tunnel_private_key) = tokio::try_join!(
            secret_management_client.get_secret(jwekey.vault_encryption_key.clone()),
            secret_management_client.get_secret(jwekey.vault_private_key.clone()),
            secret_management_client.get_secret(jwekey.tunnel_private_key.clone())
        )?;
        Ok(value.transition_state(|_| Self {
            vault_encryption_key,
            vault_private_key,
            tunnel_private_key,
        }))
    }
}

#[cfg(feature = "olap")]
#[async_trait::async_trait]
impl SecretsHandler for settings::ConnectorOnboarding {
    async fn convert_to_raw_secret(
        value: SecretStateContainer<Self, SecuredSecret>,
        secret_management_client: &dyn SecretManagementInterface,
    ) -> CustomResult<SecretStateContainer<Self, RawSecret>, SecretsManagementError> {
        let onboarding_config = &value.get_inner().paypal;

        let (client_id, client_secret, partner_id) = tokio::try_join!(
            secret_management_client.get_secret(onboarding_config.client_id.clone()),
            secret_management_client.get_secret(onboarding_config.client_secret.clone()),
            secret_management_client.get_secret(onboarding_config.partner_id.clone())
        )?;

        Ok(value.transition_state(|onboarding_config| Self {
            paypal: settings::PayPalOnboarding {
                client_id,
                client_secret,
                partner_id,
                ..onboarding_config.paypal
            },
        }))
    }
}

#[async_trait::async_trait]
impl SecretsHandler for settings::ForexApi {
    async fn convert_to_raw_secret(
        value: SecretStateContainer<Self, SecuredSecret>,
        secret_management_client: &dyn SecretManagementInterface,
    ) -> CustomResult<SecretStateContainer<Self, RawSecret>, SecretsManagementError> {
        let forex_api = value.get_inner();

        let (api_key, fallback_api_key) = tokio::try_join!(
            secret_management_client.get_secret(forex_api.api_key.clone()),
            secret_management_client.get_secret(forex_api.fallback_api_key.clone()),
        )?;

        Ok(value.transition_state(|forex_api| Self {
            api_key,
            fallback_api_key,
            ..forex_api
        }))
    }
}

#[async_trait::async_trait]
impl SecretsHandler for settings::ApiKeys {
    async fn convert_to_raw_secret(
        value: SecretStateContainer<Self, SecuredSecret>,
        secret_management_client: &dyn SecretManagementInterface,
    ) -> CustomResult<SecretStateContainer<Self, RawSecret>, SecretsManagementError> {
        let api_keys = value.get_inner();

        let hash_key = secret_management_client
            .get_secret(api_keys.hash_key.clone())
            .await?;

        #[cfg(feature = "email")]
        let expiry_reminder_days = api_keys.expiry_reminder_days.clone();

        #[cfg(feature = "partial-auth")]
        let enable_partial_auth = api_keys.enable_partial_auth;

        #[cfg(feature = "partial-auth")]
        let (checksum_auth_context, checksum_auth_key) = {
            if enable_partial_auth {
                let checksum_auth_context = secret_management_client
                    .get_secret(api_keys.checksum_auth_context.clone())
                    .await?;
                let checksum_auth_key = secret_management_client
                    .get_secret(api_keys.checksum_auth_key.clone())
                    .await?;
                (checksum_auth_context, checksum_auth_key)
            } else {
                (String::new().into(), String::new().into())
            }
        };

        Ok(value.transition_state(|_| Self {
            hash_key,
            #[cfg(feature = "email")]
            expiry_reminder_days,

            #[cfg(feature = "partial-auth")]
            checksum_auth_key,
            #[cfg(feature = "partial-auth")]
            checksum_auth_context,
            #[cfg(feature = "partial-auth")]
            enable_partial_auth,
        }))
    }
}

#[async_trait::async_trait]
impl SecretsHandler for settings::ApplePayDecryptConfig {
    async fn convert_to_raw_secret(
        value: SecretStateContainer<Self, SecuredSecret>,
        secret_management_client: &dyn SecretManagementInterface,
    ) -> CustomResult<SecretStateContainer<Self, RawSecret>, SecretsManagementError> {
        let applepay_decrypt_keys = value.get_inner();

        let (
            apple_pay_ppc,
            apple_pay_ppc_key,
            apple_pay_merchant_cert,
            apple_pay_merchant_cert_key,
        ) = tokio::try_join!(
            secret_management_client.get_secret(applepay_decrypt_keys.apple_pay_ppc.clone()),
            secret_management_client.get_secret(applepay_decrypt_keys.apple_pay_ppc_key.clone()),
            secret_management_client
                .get_secret(applepay_decrypt_keys.apple_pay_merchant_cert.clone()),
            secret_management_client
                .get_secret(applepay_decrypt_keys.apple_pay_merchant_cert_key.clone()),
        )?;

        Ok(value.transition_state(|_| Self {
            apple_pay_ppc,
            apple_pay_ppc_key,
            apple_pay_merchant_cert,
            apple_pay_merchant_cert_key,
        }))
    }
}

#[async_trait::async_trait]
impl SecretsHandler for settings::PazeDecryptConfig {
    async fn convert_to_raw_secret(
        value: SecretStateContainer<Self, SecuredSecret>,
        secret_management_client: &dyn SecretManagementInterface,
    ) -> CustomResult<SecretStateContainer<Self, RawSecret>, SecretsManagementError> {
        let paze_decrypt_keys = value.get_inner();

        let (paze_private_key, paze_private_key_passphrase) = tokio::try_join!(
            secret_management_client.get_secret(paze_decrypt_keys.paze_private_key.clone()),
            secret_management_client
                .get_secret(paze_decrypt_keys.paze_private_key_passphrase.clone()),
        )?;

        Ok(value.transition_state(|_| Self {
            paze_private_key,
            paze_private_key_passphrase,
        }))
    }
}

#[async_trait::async_trait]
impl SecretsHandler for settings::GooglePayDecryptConfig {
    async fn convert_to_raw_secret(
        value: SecretStateContainer<Self, SecuredSecret>,
        secret_management_client: &dyn SecretManagementInterface,
    ) -> CustomResult<SecretStateContainer<Self, RawSecret>, SecretsManagementError> {
        let google_pay_decrypt_keys = value.get_inner();

        // The private key is the only secret managed value here. The root signing keys are
        // Google's public certificates, the gateway id is a plain identifier, and the common
        // merchant id is sent to the SDK in the session response, so none of them are fetched.
        let google_pay_private_key = google_pay_decrypt_keys
            .google_pay_private_key
            .clone()
            .async_map(|private_key| async move {
                secret_management_client.get_secret(private_key).await
            })
            .await
            .transpose()?;

        Ok(value.transition_state(|google_pay_decrypt_keys| Self {
            google_pay_private_key,
            ..google_pay_decrypt_keys
        }))
    }
}

#[async_trait::async_trait]
impl SecretsHandler for settings::ApplepayMerchantConfigs {
    async fn convert_to_raw_secret(
        value: SecretStateContainer<Self, SecuredSecret>,
        secret_management_client: &dyn SecretManagementInterface,
    ) -> CustomResult<SecretStateContainer<Self, RawSecret>, SecretsManagementError> {
        let applepay_merchant_configs = value.get_inner();

        let (merchant_cert, merchant_cert_key, common_merchant_identifier) = tokio::try_join!(
            secret_management_client.get_secret(applepay_merchant_configs.merchant_cert.clone()),
            secret_management_client
                .get_secret(applepay_merchant_configs.merchant_cert_key.clone()),
            secret_management_client
                .get_secret(applepay_merchant_configs.common_merchant_identifier.clone()),
        )?;

        Ok(value.transition_state(|applepay_merchant_configs| Self {
            merchant_cert,
            merchant_cert_key,
            common_merchant_identifier,
            ..applepay_merchant_configs
        }))
    }
}

#[async_trait::async_trait]
impl SecretsHandler for settings::KeyManagerConfig {
    async fn convert_to_raw_secret(
        value: SecretStateContainer<Self, SecuredSecret>,
        _secret_management_client: &dyn SecretManagementInterface,
    ) -> CustomResult<SecretStateContainer<Self, RawSecret>, SecretsManagementError> {
        #[cfg(feature = "keymanager_mtls")]
        let keyconfig = value.get_inner();

        #[cfg(feature = "keymanager_mtls")]
        let ca = if keyconfig.enabled {
            _secret_management_client
                .get_secret(keyconfig.ca.clone())
                .await?
        } else {
            keyconfig.ca.clone()
        };

        #[cfg(feature = "keymanager_mtls")]
        let cert = if keyconfig.enabled {
            _secret_management_client
                .get_secret(keyconfig.cert.clone())
                .await?
        } else {
            keyconfig.ca.clone()
        };

        Ok(value.transition_state(|keyconfig| Self {
            #[cfg(feature = "keymanager_mtls")]
            ca,
            #[cfg(feature = "keymanager_mtls")]
            cert,
            ..keyconfig
        }))
    }
}

#[async_trait::async_trait]
impl SecretsHandler for settings::Secrets {
    async fn convert_to_raw_secret(
        value: SecretStateContainer<Self, SecuredSecret>,
        secret_management_client: &dyn SecretManagementInterface,
    ) -> CustomResult<SecretStateContainer<Self, RawSecret>, SecretsManagementError> {
        let secrets = value.get_inner();
        let (jwt_secret, admin_api_key, master_enc_key) = tokio::try_join!(
            secret_management_client.get_secret(secrets.jwt_secret.clone()),
            secret_management_client.get_secret(secrets.admin_api_key.clone()),
            secret_management_client.get_secret(secrets.master_enc_key.clone())
        )?;

        Ok(value.transition_state(|_| Self {
            jwt_secret,
            admin_api_key,
            master_enc_key,
        }))
    }
}

#[async_trait::async_trait]
impl SecretsHandler for settings::UserAuthMethodSettings {
    async fn convert_to_raw_secret(
        value: SecretStateContainer<Self, SecuredSecret>,
        secret_management_client: &dyn SecretManagementInterface,
    ) -> CustomResult<SecretStateContainer<Self, RawSecret>, SecretsManagementError> {
        let user_auth_methods = value.get_inner();

        let encryption_key = secret_management_client
            .get_secret(user_auth_methods.encryption_key.clone())
            .await?;

        Ok(value.transition_state(|_| Self { encryption_key }))
    }
}

#[async_trait::async_trait]
impl SecretsHandler for settings::SageSettings {
    async fn convert_to_raw_secret(
        value: SecretStateContainer<Self, SecuredSecret>,
        secret_management_client: &dyn SecretManagementInterface,
    ) -> CustomResult<SecretStateContainer<Self, RawSecret>, SecretsManagementError> {
        let sage_settings = value.get_inner();

        // Skip the secret fetch when disabled — costs zero.
        let infra_key = if sage_settings.enabled {
            secret_management_client
                .get_secret(sage_settings.infra_key.clone())
                .await?
        } else {
            sage_settings.infra_key.clone()
        };

        Ok(value.transition_state(|sage_settings| Self {
            infra_key,
            ..sage_settings
        }))
    }
}

#[async_trait::async_trait]
impl SecretsHandler for settings::NetworkTokenizationService {
    async fn convert_to_raw_secret(
        value: SecretStateContainer<Self, SecuredSecret>,
        secret_management_client: &dyn SecretManagementInterface,
    ) -> CustomResult<SecretStateContainer<Self, RawSecret>, SecretsManagementError> {
        let network_tokenization = value.get_inner();
        let token_service_api_key = secret_management_client
            .get_secret(network_tokenization.token_service_api_key.clone())
            .await?;
        let public_key = secret_management_client
            .get_secret(network_tokenization.public_key.clone())
            .await?;
        let private_key = secret_management_client
            .get_secret(network_tokenization.private_key.clone())
            .await?;
        let webhook_source_verification_key = secret_management_client
            .get_secret(network_tokenization.webhook_source_verification_key.clone())
            .await?;

        Ok(value.transition_state(|network_tokenization| Self {
            public_key,
            private_key,
            token_service_api_key,
            webhook_source_verification_key,
            ..network_tokenization
        }))
    }
}

#[async_trait::async_trait]
impl SecretsHandler for settings::OfferEngineConfig {
    async fn convert_to_raw_secret(
        value: SecretStateContainer<Self, SecuredSecret>,
        secret_management_client: &dyn SecretManagementInterface,
    ) -> CustomResult<SecretStateContainer<Self, RawSecret>, SecretsManagementError> {
        let offer_engine = value.get_inner();
        let api_key = match offer_engine.api_key.clone() {
            Some(api_key) => Some(secret_management_client.get_secret(api_key).await?),
            None => None,
        };

        Ok(value.transition_state(|offer_engine| Self {
            api_key,
            ..offer_engine
        }))
    }
}

#[async_trait::async_trait]
impl SecretsHandler for settings::OidcSettings {
    async fn convert_to_raw_secret(
        value: SecretStateContainer<Self, SecuredSecret>,
        secret_management_client: &dyn SecretManagementInterface,
    ) -> CustomResult<SecretStateContainer<Self, RawSecret>, SecretsManagementError> {
        let oidc_settings = value.get_inner();

        let mut decrypted_keys = std::collections::HashMap::new();
        for (key_id, oidc_key) in &oidc_settings.key {
            let private_key = secret_management_client
                .get_secret(oidc_key.private_key.clone())
                .await?;
            decrypted_keys.insert(
                key_id.clone(),
                settings::OidcKey {
                    kid: oidc_key.kid.clone(),
                    private_key,
                },
            );
        }

        let mut decrypted_clients = std::collections::HashMap::new();
        for (client_key, oidc_client) in &oidc_settings.client {
            let client_secret = secret_management_client
                .get_secret(oidc_client.client_secret.clone())
                .await?;
            decrypted_clients.insert(
                client_key.clone(),
                settings::OidcClient {
                    client_id: oidc_client.client_id.clone(),
                    client_secret,
                    redirect_uri: oidc_client.redirect_uri.clone(),
                },
            );
        }

        Ok(value.transition_state(|_| Self {
            key: decrypted_keys,
            client: decrypted_clients,
        }))
    }
}

impl settings::JuspayAccountUpdaterConfig {
    async fn convert_to_raw_secret(
        self,
        secret_management_client: &dyn SecretManagementInterface,
    ) -> CustomResult<Self, SecretsManagementError> {
        let (api_key, euler_encryption_public_key, au_decryption_pvt_key) = tokio::try_join!(
            secret_management_client.get_secret(self.api_key.clone()),
            secret_management_client.get_secret(self.euler_encryption_public_key.clone()),
            secret_management_client.get_secret(self.au_decryption_pvt_key.clone()),
        )?;

        Ok(Self {
            api_key,
            euler_encryption_public_key,
            au_decryption_pvt_key,
            ..self
        })
    }
}

#[async_trait::async_trait]
impl SecretsHandler for settings::AccountUpdaterConfig {
    async fn convert_to_raw_secret(
        value: SecretStateContainer<Self, SecuredSecret>,
        secret_management_client: &dyn SecretManagementInterface,
    ) -> CustomResult<SecretStateContainer<Self, RawSecret>, SecretsManagementError> {
        let Self::Juspay(juspay) = value.get_inner().clone();

        let juspay = juspay
            .convert_to_raw_secret(secret_management_client)
            .await?;

        Ok(value.transition_state(|_| Self::Juspay(juspay)))
    }
}

/// # Panics
///
/// Will panic even if kms decryption fails for at least one field
pub(crate) async fn fetch_raw_secrets(
    conf: Settings<SecuredSecret>,
    secret_management_client: &dyn SecretManagementInterface,
) -> CustomResult<Settings<RawSecret>, SecretsManagementError> {
    #[cfg(feature = "olap")]
    let opensearch = conf
        .opensearch
        .decrypt_credentials(secret_management_client)
        .await?;
    let micro_services = conf
        .micro_services
        .decrypt_credentials(secret_management_client)
        .await?;
    let redis = conf.redis;
    let primary_password = redis
        .primary_password
        .async_map(|secret| async move {
            secret_management_client
                .get_secret(secret)
                .await
                .map_err(|error| error.attach_printable("redis.primary_password"))
        })
        .await
        .transpose()?;
    let redis = redis_interface::RedisSettings {
        primary_password,
        ..redis
    };
    let internal_merchant_id_profile_id_auth = conf
        .internal_merchant_id_profile_id_auth
        .decrypt_credentials(secret_management_client)
        .await?;
    #[cfg(feature = "email")]
    let email = conf
        .email
        .decrypt_credentials(secret_management_client)
        .await?;
    #[allow(clippy::expect_used)]
    let master_database =
        settings::Database::convert_to_raw_secret(conf.master_database, secret_management_client)
            .await
            .expect("Failed to decrypt master database configuration");

    #[allow(clippy::expect_used)]
    let accounts_database = if let Some(accounts_database) = conf.accounts_database {
        Some(
            settings::Database::convert_to_raw_secret(accounts_database, secret_management_client)
                .await
                .expect("Failed to decrypt accounts database configuration"),
        )
    } else {
        None
    };

    #[allow(clippy::expect_used)]
    let global_database = if let Some(global_database) = conf.global_database {
        Some(
            settings::Database::convert_to_raw_secret(global_database, secret_management_client)
                .await
                .expect("Failed to decrypt global database configuration"),
        )
    } else {
        None
    };

    #[cfg(feature = "olap")]
    #[allow(clippy::expect_used)]
    let analytics =
        analytics::AnalyticsConfig::convert_to_raw_secret(conf.analytics, secret_management_client)
            .await
            .expect("Failed to decrypt analytics configuration");

    #[cfg(feature = "olap")]
    #[allow(clippy::expect_used)]
    let replica_database =
        settings::Database::convert_to_raw_secret(conf.replica_database, secret_management_client)
            .await
            .expect("Failed to decrypt replica database configuration");

    #[allow(clippy::expect_used)]
    let secrets = settings::Secrets::convert_to_raw_secret(conf.secrets, secret_management_client)
        .await
        .expect("Failed to decrypt secrets");

    #[allow(clippy::expect_used)]
    let forex_api =
        settings::ForexApi::convert_to_raw_secret(conf.forex_api, secret_management_client)
            .await
            .expect("Failed to decrypt forex api configs");

    #[allow(clippy::expect_used)]
    let jwekey = settings::Jwekey::convert_to_raw_secret(conf.jwekey, secret_management_client)
        .await
        .expect("Failed to decrypt jwekey configs");

    #[allow(clippy::expect_used)]
    let api_keys =
        settings::ApiKeys::convert_to_raw_secret(conf.api_keys, secret_management_client)
            .await
            .expect("Failed to decrypt api_keys configs");

    #[cfg(feature = "olap")]
    #[allow(clippy::expect_used)]
    let connector_onboarding = settings::ConnectorOnboarding::convert_to_raw_secret(
        conf.connector_onboarding,
        secret_management_client,
    )
    .await
    .expect("Failed to decrypt connector_onboarding configs");

    #[allow(clippy::expect_used)]
    let applepay_decrypt_keys = settings::ApplePayDecryptConfig::convert_to_raw_secret(
        conf.applepay_decrypt_keys,
        secret_management_client,
    )
    .await
    .expect("Failed to decrypt applepay decrypt configs");

    #[allow(clippy::expect_used)]
    let paze_decrypt_keys = if let Some(paze_keys) = conf.paze_decrypt_keys {
        Some(
            settings::PazeDecryptConfig::convert_to_raw_secret(paze_keys, secret_management_client)
                .await
                .expect("Failed to decrypt paze decrypt configs"),
        )
    } else {
        None
    };

    #[allow(clippy::expect_used)]
    let google_pay_decrypt_keys = if let Some(google_pay_keys) = conf.google_pay_decrypt_keys {
        Some(
            settings::GooglePayDecryptConfig::convert_to_raw_secret(
                google_pay_keys,
                secret_management_client,
            )
            .await
            .expect("Failed to decrypt google pay decrypt configs"),
        )
    } else {
        None
    };

    #[allow(clippy::expect_used)]
    let applepay_merchant_configs = settings::ApplepayMerchantConfigs::convert_to_raw_secret(
        conf.applepay_merchant_configs,
        secret_management_client,
    )
    .await
    .expect("Failed to decrypt applepay merchant configs");

    #[allow(clippy::expect_used)]
    let payment_method_auth = settings::PaymentMethodAuth::convert_to_raw_secret(
        conf.payment_method_auth,
        secret_management_client,
    )
    .await
    .expect("Failed to decrypt payment method auth configs");

    #[allow(clippy::expect_used)]
    let key_manager = settings::KeyManagerConfig::convert_to_raw_secret(
        conf.key_manager,
        secret_management_client,
    )
    .await
    .expect("Failed to decrypt keymanager configs");

    #[allow(clippy::expect_used)]
    let user_auth_methods = settings::UserAuthMethodSettings::convert_to_raw_secret(
        conf.user_auth_methods,
        secret_management_client,
    )
    .await
    .expect("Failed to decrypt user_auth_methods configs");

    #[allow(clippy::expect_used)]
    let network_tokenization_service = conf
        .network_tokenization_service
        .async_map(|network_tokenization_service| async {
            settings::NetworkTokenizationService::convert_to_raw_secret(
                network_tokenization_service,
                secret_management_client,
            )
            .await
            .expect("Failed to decrypt network tokenization service configs")
        })
        .await;

    #[allow(clippy::expect_used)]
    let offer_engine = conf
        .offer_engine
        .async_map(|offer_engine| async {
            settings::OfferEngineConfig::convert_to_raw_secret(
                offer_engine,
                secret_management_client,
            )
            .await
            .expect("Failed to decrypt offer engine configs")
        })
        .await;

    #[allow(clippy::expect_used)]
    let sage = settings::SageSettings::convert_to_raw_secret(conf.sage, secret_management_client)
        .await
        .expect("Failed to decrypt sage configs");

    #[allow(clippy::expect_used)]
    let superposition =
        external_services::superposition::SuperpositionClientConfig::convert_to_raw_secret(
            conf.superposition,
            secret_management_client,
        )
        .await
        .expect("Failed to decrypt superposition config");

    #[allow(clippy::expect_used)]
    let oidc = settings::OidcSettings::convert_to_raw_secret(conf.oidc, secret_management_client)
        .await
        .expect("Failed to decrypt oidc configs");

    #[allow(clippy::expect_used)]
    let account_updater = if let Some(account_updater) = conf.account_updater {
        Some(
            settings::AccountUpdaterConfig::convert_to_raw_secret(
                account_updater,
                secret_management_client,
            )
            .await
            .expect("Failed to decrypt account updater configuration"),
        )
    } else {
        None
    };

    #[allow(clippy::expect_used)]
    let open_router = {
        let mut open_router = conf.open_router;
        if !open_router.admin_secret.peek().is_empty() {
            open_router.admin_secret = secret_management_client
                .get_secret(open_router.admin_secret)
                .await
                .expect("Failed to decrypt open router admin secret");
        }
        open_router
    };

    Ok(Settings {
        server: conf.server,
        application_source: conf.application_source,
        sage,
        master_database,
        accounts_database,
        global_database,
        redis,
        cache: conf.cache,
        log: conf.log,
        #[cfg(feature = "deja")]
        deja: conf.deja,
        #[cfg(feature = "kv_store")]
        drainer: conf.drainer,
        encryption_management: conf.encryption_management,
        secrets_management: conf.secrets_management,
        proxy: conf.proxy,
        env: conf.env,
        key_manager,
        #[cfg(feature = "olap")]
        replica_database,
        secrets,
        fallback_merchant_ids_api_key_auth: conf.fallback_merchant_ids_api_key_auth,
        locker: conf.locker,
        connectors: conf.connectors,
        forex_api,
        refund: conf.refund,
        eph_key: conf.eph_key,
        scheduler: conf.scheduler,
        jwekey,
        webhooks: conf.webhooks,
        incoming_webhooks: conf.incoming_webhooks,
        webhook_token: conf.webhook_token,
        pm_filters: conf.pm_filters,
        customer_acceptance_support: conf.customer_acceptance_support,
        payout_method_filters: conf.payout_method_filters,
        bank_config: conf.bank_config,
        api_keys,
        file_storage: conf.file_storage,
        tokenization: conf.tokenization,
        connector_customer: conf.connector_customer,
        #[cfg(feature = "dummy_connector")]
        dummy_connector: conf.dummy_connector,
        #[cfg(feature = "email")]
        email,
        user: conf.user,
        oidc,
        mandates: conf.mandates,
        zero_mandates: conf.zero_mandates,
        installments: conf.installments,
        installment_config: conf.installment_config,
        network_transaction_id_supported_connectors: conf
            .network_transaction_id_supported_connectors,
        card_only_mit_supported_connectors: conf.card_only_mit_supported_connectors,
        notify_iframe_exit_and_redirect: conf.notify_iframe_exit_and_redirect,
        list_dispute_supported_connectors: conf.list_dispute_supported_connectors,
        required_fields: conf.required_fields,
        delayed_session_response: conf.delayed_session_response,
        webhook_source_verification_call: conf.webhook_source_verification_call,
        billing_connectors_payment_sync: conf.billing_connectors_payment_sync,
        billing_connectors_invoice_sync: conf.billing_connectors_invoice_sync,
        billing_connectors_invoice_record_back: conf.billing_connectors_invoice_record_back,
        billing_connectors_dispute_record_back: conf.billing_connectors_dispute_record_back,
        payment_method_auth,
        connector_request_reference_id_config: conf.connector_request_reference_id_config,
        #[cfg(feature = "payouts")]
        payouts: conf.payouts,
        applepay_decrypt_keys,
        paze_decrypt_keys,
        google_pay_decrypt_keys,
        multiple_api_version_supported_connectors: conf.multiple_api_version_supported_connectors,
        applepay_merchant_configs,
        lock_settings: conf.lock_settings,
        temp_locker_enable_config: conf.temp_locker_enable_config,
        generic_link: conf.generic_link,
        payment_link: conf.payment_link,
        #[cfg(feature = "olap")]
        analytics,
        #[cfg(feature = "olap")]
        opensearch,
        #[cfg(feature = "kv_store")]
        kv_config: conf.kv_config,
        #[cfg(feature = "frm")]
        frm: conf.frm,
        #[cfg(feature = "olap")]
        report_download_config: conf.report_download_config,
        events: conf.events,
        #[cfg(feature = "olap")]
        connector_onboarding,
        cors: conf.cors,
        unmasked_headers: conf.unmasked_headers,
        saved_payment_methods: conf.saved_payment_methods,
        multitenancy: conf.multitenancy,
        user_auth_methods,
        decision: conf.decision,
        locker_based_open_banking_connectors: conf.locker_based_open_banking_connectors,
        grpc_client: conf.grpc_client,
        crm: conf.crm,
        cell_information: conf.cell_information,
        network_tokenization_supported_card_networks: conf
            .network_tokenization_supported_card_networks,
        alt_id_required_card_networks_and_connector: conf
            .alt_id_required_card_networks_and_connector,
        network_tokenization_service,
        network_tokenization_supported_connectors: conf.network_tokenization_supported_connectors,
        theme: conf.theme,
        platform: conf.platform,
        l2_l3_data_config: conf.l2_l3_data_config,
        authentication_providers: conf.authentication_providers,
        open_router,
        #[cfg(feature = "v2")]
        revenue_recovery: conf.revenue_recovery,
        merchant_advice_codes: conf.merchant_advice_codes,
        debit_routing_config: conf.debit_routing_config,
        clone_connector_allowlist: conf.clone_connector_allowlist,
        merchant_id_auth: conf.merchant_id_auth,
        internal_merchant_id_profile_id_auth,
        infra_values: conf.infra_values,
        enhancement: conf.enhancement,
        proxy_status_mapping: conf.proxy_status_mapping,
        health_check: conf.health_check,
        trace_header: conf.trace_header,
        internal_services: conf.internal_services,
        micro_services,
        superposition,
        offer_engine,
        comparison_service: conf.comparison_service,
        authentication_service_enabled_connectors: conf.authentication_service_enabled_connectors,
        save_payment_method_on_session: conf.save_payment_method_on_session,
        account_updater,
        agentic_payments: conf.agentic_payments,
        untrusted_input: conf.untrusted_input,
    })
}
