use std::collections::HashSet;

use api_models::user::user_auth as user_auth_api;
use common_types::user::user_auth::{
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
    types::{
        domain::{self, behaviour::ReverseConversion},
        transformers::ForeignFrom,
    },
};

#[cfg_attr(feature = "deja", deja::auto(host = router_env::deja_stand_in::Host, site = "get_encryption_key"))]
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

pub async fn decrypt_user_authentication_method(
    state: &SessionState,
    auth_method: diesel_models::user_authentication_method::UserAuthenticationMethod,
) -> UserResult<UserAuthenticationMethod> {
    let encryption_key = get_encryption_key(state)?;
    let id = auth_method.id.clone();

    auth_method
        .convert(&state.into(), &encryption_key, Identifier::UserAuth(id))
        .await
        .change_context(UserErrors::InternalServerError)
        .attach_printable("Failed to decrypt user authentication method")
}

#[cfg_attr(feature = "deja", deja::auto(host = router_env::deja_stand_in::Host, site = "encrypt_auth_config", makes))]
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
    #[cfg_attr(feature = "deja", deja::auto(host = router_env::deja_stand_in::Host, site = "<UserAuthenticationMethod as UserAuthenticationMethodExt>::configured_auth_types"))]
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

pub fn has_repeated_auth_types(auth_config: &user_auth_api::AuthConfig) -> bool {
    let unique_auth_types: HashSet<AuthType> =
        auth_config.auth_methods.iter().map(get_auth_type).collect();

    unique_auth_types.len() != auth_config.auth_methods.len()
}

fn get_auth_type(auth_method: &user_auth_api::AuthMethod) -> AuthType {
    match auth_method {
        user_auth_api::AuthMethod::MagicLink(_) => AuthType::MagicLink,
        user_auth_api::AuthMethod::Okta(_) => AuthType::Okta,
        user_auth_api::AuthMethod::Google(_) => AuthType::Google,
    }
}

impl ForeignFrom<user_auth_api::AuthConfig> for AuthConfig {
    fn foreign_from(config: user_auth_api::AuthConfig) -> Self {
        Self::V1(AuthConfigV1 {
            auth_methods: config
                .auth_methods
                .into_iter()
                .map(AuthMethod::foreign_from)
                .collect(),
        })
    }
}

impl ForeignFrom<user_auth_api::AuthMethod> for AuthMethod {
    fn foreign_from(auth_method: user_auth_api::AuthMethod) -> Self {
        Self::V1(match auth_method {
            user_auth_api::AuthMethod::MagicLink(config) => {
                AuthMethodV1::MagicLink(MagicLinkConfig::V1(MagicLinkConfigV1 {
                    restrictions: config.restrictions,
                }))
            }
            user_auth_api::AuthMethod::Okta(config) => {
                AuthMethodV1::Okta(SsoConfig::foreign_from(config))
            }
            user_auth_api::AuthMethod::Google(config) => {
                AuthMethodV1::Google(SsoConfig::foreign_from(config))
            }
        })
    }
}

impl ForeignFrom<user_auth_api::SsoConfig> for SsoConfig {
    fn foreign_from(config: user_auth_api::SsoConfig) -> Self {
        Self::V1(SsoConfigV1 {
            base_url: config.domain,
            client_id: config.client_id,
            client_secret: config.client_secret,
            private_key: config.private_key,
            restrictions: config.restrictions,
        })
    }
}
