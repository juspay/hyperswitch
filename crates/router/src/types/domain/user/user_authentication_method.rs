use std::sync::LazyLock;

use api_models::user::auth_config as auth_config_api;
use common_enums::{Owner, UserAuthType};
use common_types::user::{
    AuthConfig, AuthConfigV1, AuthMethod, AuthMethodV1, EmailRestriction, MagicLinkConfig,
    MagicLinkConfigV1, Restriction, RoleRestriction, SsoConfig, SsoConfigV1,
};
use diesel_models::UserAuthenticationMethod;
use error_stack::{report, ResultExt};
use hyperswitch_masking::PeekInterface;
use router_env::logger;

use crate::{
    core::errors::{UserErrors, UserResult},
    types::transformers::ForeignFrom,
};

/// Longest `owner_name` the column holds.
const OWNER_NAME_MAX_LENGTH: usize = 64;

pub static DEFAULT_USER_AUTH_METHOD: LazyLock<UserAuthenticationMethod> =
    LazyLock::new(|| UserAuthenticationMethod {
        id: String::from("hyperswitch_default"),
        auth_id: String::from("hyperswitch"),
        owner_id: String::from("hyperswitch"),
        owner_type: Owner::Tenant,
        auth_type: UserAuthType::Password,
        private_config: None,
        public_config: None,
        allow_signup: true,
        created_at: common_utils::date_time::now(),
        last_modified_at: common_utils::date_time::now(),
        email_domain: String::from("hyperswitch"),
        org_id: None,
        config: None,
        owner_name: None,
    });

pub trait AuthConfigExt: Sized {
    fn from_stored_value(value: serde_json::Value) -> UserResult<Self>;

    fn auth_methods(&self) -> &[AuthMethod];
}

impl AuthConfigExt for AuthConfig {
    fn from_stored_value(mut value: serde_json::Value) -> UserResult<Self> {
        if let Some(entries) = value
            .get_mut("auth_methods")
            .and_then(serde_json::Value::as_array_mut)
        {
            let stored_count = entries.len();
            entries.retain(|entry| serde_json::from_value::<AuthMethod>(entry.clone()).is_ok());

            let skipped = stored_count.saturating_sub(entries.len());
            if skipped > 0 {
                logger::warn!(
                    skipped,
                    "Skipped unrecognised entries in stored auth config"
                );
            }
        }

        serde_json::from_value(value)
            .change_context(UserErrors::InternalServerError)
            .attach_printable("Failed to parse stored auth config")
    }

    fn auth_methods(&self) -> &[AuthMethod] {
        match self {
            Self::V1(config) => &config.auth_methods,
        }
    }
}

/// Rejects a config that lists the same auth method more than once.
pub fn validate_unique_auth_methods(auth_config: &AuthConfig) -> UserResult<()> {
    let mut seen = Vec::new();
    for auth_type in auth_config.auth_methods().iter().map(AuthMethod::auth_type) {
        if seen.contains(&auth_type) {
            return Err(report!(UserErrors::InvalidAuthMethodOperationWithMessage(
                format!("Auth method {auth_type:?} is listed more than once")
            )));
        }
        seen.push(auth_type);
    }

    Ok(())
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
                    restrictions: config
                        .restrictions
                        .into_iter()
                        .map(Restriction::foreign_from)
                        .collect(),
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

impl ForeignFrom<auth_config_api::SSOConfig> for SsoConfig {
    fn foreign_from(config: auth_config_api::SSOConfig) -> Self {
        Self::V1(SsoConfigV1 {
            base_url: config.domain,
            client_id: config.client_id,
            client_secret: config.client_secret,
            // The API always sends a private key; an empty one means the method uses none.
            private_key: Some(config.private_key)
                .filter(|private_key| !private_key.peek().is_empty()),
            restrictions: config
                .restrictions
                .into_iter()
                .map(Restriction::foreign_from)
                .collect(),
        })
    }
}

impl ForeignFrom<auth_config_api::Restriction> for Restriction {
    fn foreign_from(restriction: auth_config_api::Restriction) -> Self {
        match restriction {
            auth_config_api::Restriction::Email(auth_config_api::EmailRestriction::Contains(
                value,
            )) => Self::Email(EmailRestriction::Contains(value)),
            auth_config_api::Restriction::Email(
                auth_config_api::EmailRestriction::NotContains(value),
            ) => Self::Email(EmailRestriction::NotContains(value)),
            auth_config_api::Restriction::RoleRestriction(
                auth_config_api::RoleRestriction::NotHasRole(role_id),
            ) => Self::Role(RoleRestriction::NotHasRole(role_id)),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnerName(String);

impl OwnerName {
    pub fn new(name: &str) -> UserResult<Self> {
        let name = name.trim().to_ascii_lowercase();
        let is_valid = !name.is_empty()
            && name.len() <= OWNER_NAME_MAX_LENGTH
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');

        if is_valid {
            Ok(Self(name))
        } else {
            Err(report!(UserErrors::InvalidAuthMethodOperationWithMessage(
                format!(
                    "Invalid owner name: use 1-{OWNER_NAME_MAX_LENGTH} characters from a-z, 0-9 and -"
                )
            )))
        }
    }

    pub fn get_inner(&self) -> &str {
        &self.0
    }

    pub fn into_inner(self) -> String {
        self.0
    }
}
