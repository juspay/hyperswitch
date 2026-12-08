use std::collections::HashSet;

use api_models::user::user_auth as user_auth_api;
use common_types::user::user_auth::{
    AuthConfig, AuthConfigV1, AuthMethod, AuthMethodV1, AuthType, MagicLinkConfig,
    MagicLinkConfigV1, OwnerName, SsoConfig, SsoConfigV1,
};
use common_utils::{encryption::Encryption, type_name, types::keymanager::Identifier};
use error_stack::ResultExt;
use hyperswitch_domain_models::{
    type_encryption::EncryptedJsonType, user::user_auth::UserAuthenticationMethod,
};
use hyperswitch_masking::{ExposeInterface, PeekInterface, Secret, WithType};

use crate::{
    core::errors::{StorageErrorExt, UserErrors, UserResult},
    routes::SessionState,
    types::{
        domain::{self, behaviour::ReverseConversion},
        transformers::ForeignFrom,
    },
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
    fn get_auth_config(&self) -> Option<&AuthConfig>;
    fn configured_auth_types(&self) -> Vec<AuthType>;
}

impl UserAuthenticationMethodExt for UserAuthenticationMethod {
    fn get_auth_config(&self) -> Option<&AuthConfig> {
        self.config
            .as_ref()
            .map(|config| config.get_inner().peek().inner())
    }

    fn configured_auth_types(&self) -> Vec<AuthType> {
        self.get_auth_config()
            .map(|auth_config| {
                get_auth_methods(auth_config)
                    .iter()
                    .map(AuthMethod::auth_type)
                    .collect()
            })
            .unwrap_or_default()
    }
}

fn get_auth_methods(auth_config: &AuthConfig) -> &[AuthMethod] {
    match auth_config {
        AuthConfig::V1(auth_config) => &auth_config.auth_methods,
    }
}

pub async fn find_auth_config_by_owner_name(
    state: &SessionState,
    owner_name: OwnerName,
) -> UserResult<(String, AuthConfig)> {
    let auth_method = state
        .store
        .get_user_authentication_method_by_owner_name(owner_name)
        .await
        .to_not_found_response(UserErrors::AuthConfigNotFound)?;
    let auth_method = decrypt_user_authentication_method(state, auth_method).await?;

    let auth_config = auth_method
        .get_auth_config()
        .cloned()
        .ok_or(UserErrors::AuthConfigNotFound)?;

    Ok((auth_method.id, auth_config))
}

pub fn get_default_magic_link(state: &SessionState) -> AuthMethod {
    AuthMethod::V1(AuthMethodV1::MagicLink(MagicLinkConfig::V1(
        state.conf.user.default_magic_link_config.clone(),
    )))
}

pub fn get_magic_link_from_auth_config(auth_config: &AuthConfig) -> UserResult<AuthMethod> {
    get_auth_methods(auth_config)
        .iter()
        .find(|auth_method| match auth_method {
            AuthMethod::V1(AuthMethodV1::MagicLink(_)) => true,
            AuthMethod::V1(AuthMethodV1::Okta(_) | AuthMethodV1::Google(_)) => false,
        })
        .cloned()
        .ok_or(UserErrors::InvalidUserAuthMethodOperation)
        .attach_printable("Magic link is not enabled for the owner")
}

pub fn get_sso_from_auth_config(
    auth_config: &AuthConfig,
    sso_type: AuthType,
) -> UserResult<(&AuthMethod, &SsoConfigV1)> {
    get_auth_methods(auth_config)
        .iter()
        .find_map(|auth_method| {
            let AuthMethod::V1(auth_method_v1) = auth_method;
            match (auth_method_v1, sso_type) {
                (AuthMethodV1::Okta(SsoConfig::V1(sso_config)), AuthType::Okta)
                | (AuthMethodV1::Google(SsoConfig::V1(sso_config)), AuthType::Google) => {
                    Some((auth_method, sso_config))
                }
                (AuthMethodV1::MagicLink(_), _)
                | (AuthMethodV1::Okta(_), AuthType::MagicLink | AuthType::Google)
                | (AuthMethodV1::Google(_), AuthType::MagicLink | AuthType::Okta) => None,
            }
        })
        .ok_or(UserErrors::InvalidUserAuthMethodOperation)
        .attach_printable("Sso type is not enabled for the owner")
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
