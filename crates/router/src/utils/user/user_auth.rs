use std::collections::HashSet;

use api_models::user::user_auth as user_auth_api;
use common_enums::{AuthType, SsoAuthType};
use common_types::user::user_auth::{
    AuthConfig, AuthConfigV1, AuthMethod, AuthMethodV1, MagicLinkConfig, MagicLinkConfigV1,
    SsoConfig, SsoConfigV1,
};
use common_utils::{
    encryption::Encryption,
    secret::{ExposeSecret, PeekSecret},
    type_name,
    types::keymanager::Identifier,
};
use error_stack::ResultExt;
use hyperswitch_domain_models::{
    type_encryption::EncryptedJsonType, user::user_auth::UserAuthenticationMethod,
};
use hyperswitch_masking::{Secret, WithType};

use crate::{
    core::errors::{UserErrors, UserResult},
    db::user_role::ListUserRolesByUserIdPayload,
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
            .expose_secret(),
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
        encryption_key.peek_secret(),
    )
    .await
    .and_then(|value| value.try_into_operation())
    .change_context(UserErrors::InternalServerError)
    .attach_printable("Failed to encrypt auth config")
    .map(Into::into)
}

pub trait UserAuthenticationMethodExt {
    fn get_auth_method(&self, auth_type: AuthType) -> UserResult<&AuthMethod>;
    fn configured_auth_types(&self) -> Vec<AuthType>;
}

impl UserAuthenticationMethodExt for UserAuthenticationMethod {
    fn get_auth_method(&self, auth_type: AuthType) -> UserResult<&AuthMethod> {
        self.config
            .as_ref()
            .map(|config| config.get_inner().peek_secret().inner())
            .and_then(|auth_config| match auth_config {
                AuthConfig::V1(auth_config) => auth_config
                    .auth_methods
                    .iter()
                    .find(|auth_method| auth_method.auth_type() == auth_type),
            })
            .ok_or(UserErrors::InvalidUserAuthMethodOperation.into())
    }

    fn configured_auth_types(&self) -> Vec<AuthType> {
        self.config
            .as_ref()
            .map(|config| config.get_inner().peek_secret().inner())
            .map(|auth_config| match auth_config {
                AuthConfig::V1(auth_config) => auth_config
                    .auth_methods
                    .iter()
                    .map(AuthMethod::auth_type)
                    .collect::<Vec<_>>(),
            })
            .unwrap_or_default()
    }
}

pub async fn get_role_ids_for_user(state: &SessionState, user_id: &str) -> UserResult<Vec<String>> {
    state
        .global_store
        .list_user_roles_by_user_id(ListUserRolesByUserIdPayload {
            user_id,
            tenant_id: &state.tenant.tenant_id,
            org_id: None,
            merchant_id: None,
            profile_id: None,
            entity_id: None,
            version: None,
            status: None,
            limit: None,
        })
        .await
        .change_context(UserErrors::InternalServerError)
        .map(|user_roles| {
            user_roles
                .into_iter()
                .map(|user_role| user_role.role_id)
                .collect()
        })
}

pub fn get_default_magic_link(state: &SessionState) -> AuthMethod {
    AuthMethod::V1(AuthMethodV1::MagicLink(MagicLinkConfig::V1(
        state.conf.user.default_magic_link_config.clone(),
    )))
}

pub fn has_repeated_auth_types(auth_config: &user_auth_api::AuthConfig) -> bool {
    let unique_auth_types: HashSet<AuthType> =
        auth_config.auth_methods.iter().map(get_auth_type).collect();

    unique_auth_types.len() != auth_config.auth_methods.len()
}

fn get_auth_type(auth_method: &user_auth_api::AuthMethod) -> AuthType {
    match auth_method {
        user_auth_api::AuthMethod::MagicLink(_) => AuthType::MagicLink,
        user_auth_api::AuthMethod::Okta(_) => AuthType::Sso(SsoAuthType::Okta),
        user_auth_api::AuthMethod::Google(_) => AuthType::Sso(SsoAuthType::Google),
        user_auth_api::AuthMethod::MicrosoftEntraId(_) => {
            AuthType::Sso(SsoAuthType::MicrosoftEntraId)
        }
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
            user_auth_api::AuthMethod::MicrosoftEntraId(config) => {
                AuthMethodV1::MicrosoftEntraId(SsoConfig::foreign_from(config))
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
