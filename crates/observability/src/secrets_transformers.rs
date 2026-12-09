use std::collections::HashMap;

use common_utils::errors::CustomResult;
use error_stack::ResultExt;
use external_services::chat_service::{slack::SlackConfig, xyne::XyneConfig, ChatClientConfig};
use hyperswitch_interfaces::secrets_interface::{
    secret_handler::SecretsHandler,
    secret_state::{RawSecret, SecretStateContainer, SecuredSecret},
    SecretManagementInterface, SecretsManagementError,
};

use crate::settings::{AuthSettings, ChatDestination, ChatSettings, Database, Settings};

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
        let internal_api_key = secret_management_client
            .get_secret(value.get_inner().internal_api_key.clone())
            .await?;
        Ok(value.transition_state(|_| Self { internal_api_key }))
    }
}

#[async_trait::async_trait]
impl SecretsHandler for ChatSettings {
    async fn convert_to_raw_secret(
        value: SecretStateContainer<Self, SecuredSecret>,
        secret_management_client: &dyn SecretManagementInterface,
    ) -> CustomResult<SecretStateContainer<Self, RawSecret>, SecretsManagementError> {
        let secured = value.get_inner();
        let mut destinations = HashMap::with_capacity(secured.destinations.len());
        for (id, destination) in &secured.destinations {
            let client = match &destination.client {
                ChatClientConfig::Xyne(config) => ChatClientConfig::Xyne(XyneConfig {
                    app_jwt: secret_management_client
                        .get_secret(config.app_jwt.clone())
                        .await?,
                    ..config.clone()
                }),
                ChatClientConfig::Slack(config) => ChatClientConfig::Slack(SlackConfig {
                    bot_token: secret_management_client
                        .get_secret(config.bot_token.clone())
                        .await?,
                    ..config.clone()
                }),
                // Holds no credential, so there is nothing to resolve.
                ChatClientConfig::Log => ChatClientConfig::Log,
            };
            let resolved = ChatDestination {
                client,
                channel: destination.channel.clone(),
            };
            destinations.insert(id.clone(), resolved);
        }
        Ok(value.transition_state(|_| Self { destinations }))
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
    Ok(Settings {
        server: conf.server,
        log: conf.log,
        database,
        auth,
        proxy: conf.proxy,
        chat,
        secrets_management: conf.secrets_management,
    })
}
