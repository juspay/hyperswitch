use common_utils::errors::CustomResult;
use error_stack::ResultExt;
use hyperswitch_interfaces::secrets_interface::{
    secret_handler::SecretsHandler,
    secret_state::{RawSecret, SecretStateContainer, SecuredSecret},
    SecretManagementInterface, SecretsManagementError,
};

use crate::settings::{Database, Settings};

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

pub async fn fetch_raw_secrets(
    conf: Settings<SecuredSecret>,
    secret_management_client: &dyn SecretManagementInterface,
) -> CustomResult<Settings<RawSecret>, SecretsManagementError> {
    let database = Database::convert_to_raw_secret(conf.database, secret_management_client)
        .await
        .attach_printable("Failed to decrypt database configuration")?;
    Ok(Settings {
        server: conf.server,
        log: conf.log,
        database,
        secrets_management: conf.secrets_management,
    })
}
