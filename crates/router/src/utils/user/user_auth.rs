use api_models::user::auth_config as auth_config_api;
use common_types::user::{
    AuthConfig, AuthConfigV1, AuthMethod, AuthMethodV1, AuthType, MagicLinkConfig,
    MagicLinkConfigV1, SsoConfig, SsoConfigV1,
};
use common_utils::{encryption::Encryption, type_name, types::keymanager::Identifier};
use error_stack::ResultExt;
use hyperswitch_domain_models::{
    type_encryption::EncryptedJsonType, user::user_auth::UserAuthenticationMethod,
};
use hyperswitch_masking::{ExposeInterface, PeekInterface, Secret, WithType};

use crate::{
    core::errors::{UserErrors, UserResult},
    routes::SessionState,
    types::{domain, transformers::ForeignFrom},
};

pub fn get_encryption_key(state: &SessionState) -> UserResult<Secret<Vec<u8>>> {
    hex::decode(
        state
            .conf
            .user_auth_methods
            .get_inner()
            .encryption_key
            .clone()
            .expose(),
    )
    .map(Secret::new)
    .change_context(UserErrors::InternalServerError)
    .attach_printable("Failed to decode DEK")
}

pub async fn encrypt_auth_config(
    state: &SessionState,
    auth_config: AuthConfig,
    id: String,
) -> UserResult<Encryption> {
    let encryption_key = get_encryption_key(state)?;

    domain::types::crypto_operation::<EncryptedJsonType<AuthConfig>, WithType>(
        &state.into(),
        type_name!(diesel_models::user_authentication_method::UserAuthenticationMethod),
        domain::types::CryptoOperation::Encrypt(Secret::new(auth_config.into())),
        Identifier::UserAuth(id),
        encryption_key.peek(),
    )
    .await
    .and_then(|value| value.try_into_operation())
    .change_context(UserErrors::InternalServerError)
    .attach_printable("Failed to encrypt auth config")
    .map(Into::into)
}

pub trait UserAuthenticationMethodExt {
    fn configured_auth_types(&self) -> Vec<AuthType>;
}

impl UserAuthenticationMethodExt for UserAuthenticationMethod {
    fn configured_auth_types(&self) -> Vec<AuthType> {
        self.config
            .as_ref()
            .map(|config| match config.get_inner().peek().inner() {
                AuthConfig::V1(config) => config
                    .auth_methods
                    .iter()
                    .map(AuthMethod::auth_type)
                    .collect(),
            })
            .unwrap_or_default()
    }
}

pub fn find_repeated_auth_type(auth_config: &auth_config_api::AuthConfig) -> Option<AuthType> {
    let auth_types: Vec<AuthType> = auth_config.auth_methods.iter().map(get_auth_type).collect();

    auth_types.iter().copied().find(|auth_type| {
        auth_types
            .iter()
            .filter(|other_auth_type| *other_auth_type == auth_type)
            .count()
            > 1
    })
}

fn get_auth_type(auth_method: &auth_config_api::AuthMethod) -> AuthType {
    match auth_method {
        auth_config_api::AuthMethod::MagicLink(_) => AuthType::MagicLink,
        auth_config_api::AuthMethod::Okta(_) => AuthType::Okta,
        auth_config_api::AuthMethod::Google(_) => AuthType::Google,
    }
}

impl ForeignFrom<auth_config_api::AuthConfig> for AuthConfig {
    fn foreign_from(config: auth_config_api::AuthConfig) -> Self {
        Self::V1(AuthConfigV1 {
            auth_methods: config
                .auth_methods
                .into_iter()
                .map(AuthMethod::foreign_from)
                .collect(),
        })
    }
}

impl ForeignFrom<auth_config_api::AuthMethod> for AuthMethod {
    fn foreign_from(auth_method: auth_config_api::AuthMethod) -> Self {
        Self::V1(match auth_method {
            auth_config_api::AuthMethod::MagicLink(config) => {
                AuthMethodV1::MagicLink(MagicLinkConfig::V1(MagicLinkConfigV1 {
                    restrictions: config.restrictions,
                }))
            }
            auth_config_api::AuthMethod::Okta(config) => {
                AuthMethodV1::Okta(SsoConfig::foreign_from(config))
            }
            auth_config_api::AuthMethod::Google(config) => {
                AuthMethodV1::Google(SsoConfig::foreign_from(config))
            }
        })
    }
}

impl ForeignFrom<auth_config_api::SsoConfig> for SsoConfig {
    fn foreign_from(config: auth_config_api::SsoConfig) -> Self {
        Self::V1(SsoConfigV1 {
            base_url: config.domain,
            client_id: config.client_id,
            client_secret: config.client_secret,
            private_key: config.private_key,
            restrictions: config.restrictions,
        })
    }
}
