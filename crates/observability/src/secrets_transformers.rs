use common_utils::errors::CustomResult;
use error_stack::ResultExt;
use external_services::chat_service::{slack::SlackConfig, xyne::XyneConfig};
use hyperswitch_interfaces::secrets_interface::{
    secret_handler::SecretsHandler,
    secret_state::{RawSecret, SecretStateContainer, SecuredSecret},
    SecretManagementInterface, SecretsManagementError,
};

use crate::{
    services::metrics::grafana::GrafanaConfig,
    settings::{
        metrics::MetricsSettings, AuthSettings, ChatSettings, Database, Settings, SlackSettings,
        XyneSettings,
    },
};

#[async_trait::async_trait]
impl SecretsHandler for Database {
    async fn convert_to_raw_secret(
        value: SecretStateContainer<Self, SecuredSecret>,
        secret_management_client: &dyn SecretManagementInterface,
    ) -> CustomResult<SecretStateContainer<Self, RawSecret>, SecretsManagementError> {
        let db = value.get_inner();
        let db_password = secret_management_client
            .get_secret(db.password.clone())
            .await?;
        Ok(value.transition_state(|db| Self {
            password: db_password,
            ..db
        }))
    }
}

#[async_trait::async_trait]
impl SecretsHandler for AuthSettings {
    async fn convert_to_raw_secret(
        value: SecretStateContainer<Self, SecuredSecret>,
        secret_management_client: &dyn SecretManagementInterface,
    ) -> CustomResult<SecretStateContainer<Self, RawSecret>, SecretsManagementError> {
        let auth = value.get_inner();
        let internal_api_key = secret_management_client
            .get_secret(auth.internal_api_key.clone())
            .await?;
        let admin_api_key = secret_management_client
            .get_secret(auth.admin_api_key.clone())
            .await?;
        Ok(value.transition_state(|_| Self {
            internal_api_key,
            admin_api_key,
        }))
    }
}

#[async_trait::async_trait]
impl SecretsHandler for ChatSettings {
    async fn convert_to_raw_secret(
        value: SecretStateContainer<Self, SecuredSecret>,
        secret_management_client: &dyn SecretManagementInterface,
    ) -> CustomResult<SecretStateContainer<Self, RawSecret>, SecretsManagementError> {
        let secured = value.get_inner();
        let slack = match &secured.slack {
            Some(settings) => Some(SlackSettings {
                client: SlackConfig {
                    bot_token: secret_management_client
                        .get_secret(settings.client.bot_token.clone())
                        .await?,
                    ..settings.client.clone()
                },
                ..settings.clone()
            }),
            None => None,
        };
        let xyne = match &secured.xyne {
            Some(settings) => Some(XyneSettings {
                client: XyneConfig {
                    app_jwt: secret_management_client
                        .get_secret(settings.client.app_jwt.clone())
                        .await?,
                    ..settings.client.clone()
                },
                ..settings.clone()
            }),
            None => None,
        };
        let destinations = secured.destinations.clone();
        Ok(value.transition_state(|_| Self {
            slack,
            xyne,
            destinations,
        }))
    }
}

#[async_trait::async_trait]
impl SecretsHandler for MetricsSettings {
    async fn convert_to_raw_secret(
        value: SecretStateContainer<Self, SecuredSecret>,
        secret_management_client: &dyn SecretManagementInterface,
    ) -> CustomResult<SecretStateContainer<Self, RawSecret>, SecretsManagementError> {
        let api_token = secret_management_client
            .get_secret(value.get_inner().grafana.api_token.clone())
            .await?;
        Ok(value.transition_state(|metrics| Self {
            grafana: GrafanaConfig {
                api_token,
                ..metrics.grafana
            },
            ..metrics
        }))
    }
}

pub async fn fetch_raw_secrets(
    conf: Settings<SecuredSecret>,
    secret_management_client: &dyn SecretManagementInterface,
) -> CustomResult<Settings<RawSecret>, SecretsManagementError> {
    let database = Database::convert_to_raw_secret(conf.database, secret_management_client)
        .await
        .attach_printable("Failed to decrypt database configuration")?;
    let auth = AuthSettings::convert_to_raw_secret(conf.auth, secret_management_client)
        .await
        .attach_printable("Failed to decrypt auth configuration")?;
    let chat = ChatSettings::convert_to_raw_secret(conf.chat, secret_management_client)
        .await
        .attach_printable("Failed to decrypt a chat destination credential")?;
    let email = conf
        .email
        .decrypt_credentials(secret_management_client)
        .await
        .attach_printable("Failed to decrypt the email credentials")?;
    let metrics = MetricsSettings::convert_to_raw_secret(conf.metrics, secret_management_client)
        .await
        .attach_printable("Failed to decrypt the Grafana API token")?;
    Ok(Settings {
        server: conf.server,
        log: conf.log,
        database,
        auth,
        proxy: conf.proxy,
        chat,
        email,
        metrics,
        secrets_management: conf.secrets_management,
    })
}
