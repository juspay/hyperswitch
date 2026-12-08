//! Types related to users

pub mod theme;

use hyperswitch_masking::Secret;
use serde::{Deserialize, Serialize};

/// Versioned authentication config of an owner
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "auth_config_version", rename_all = "snake_case")]
pub enum AuthConfig {
    /// Version 1 of the authentication config
    V1(AuthConfigV1),
}

/// Version 1 of the authentication config
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AuthConfigV1 {
    /// The authentication methods available to the owner
    pub auth_methods: Vec<AuthMethod>,
}

/// Versioned authentication method
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "auth_method_version", rename_all = "snake_case")]
pub enum AuthMethod {
    /// Version 1 of the authentication method
    V1(AuthMethodV1),
}

impl AuthMethod {
    /// The type of this authentication method
    pub fn auth_type(&self) -> AuthType {
        match self {
            Self::V1(AuthMethodV1::MagicLink(_)) => AuthType::MagicLink,
            Self::V1(AuthMethodV1::Okta(_)) => AuthType::Okta,
            Self::V1(AuthMethodV1::Google(_)) => AuthType::Google,
        }
    }
}

/// Type of an authentication method
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthType {
    /// Magic link authentication
    MagicLink,
    /// Okta SSO authentication
    Okta,
    /// Google SSO authentication
    Google,
}

/// Version 1 of the authentication method
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthMethodV1 {
    /// Magic link authentication
    MagicLink(MagicLinkConfig),
    /// Okta SSO authentication
    Okta(SsoConfig),
    /// Google SSO authentication
    Google(SsoConfig),
}

/// Versioned SSO config
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "sso_config_version", rename_all = "snake_case")]
pub enum SsoConfig {
    /// Version 1 of the SSO config
    V1(SsoConfigV1),
}

/// Version 1 of the SSO config
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SsoConfigV1 {
    /// The base url of the identity provider
    pub base_url: String,
    /// The client id issued by the identity provider
    pub client_id: Secret<String>,
    /// The client secret issued by the identity provider
    pub client_secret: Secret<String>,
    /// The private key used with the identity provider
    pub private_key: Option<Secret<String>>,
    /// The restrictions applied to this authentication method
    pub restrictions: Vec<Restriction>,
}

/// Versioned magic link config
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "magic_link_config_version", rename_all = "snake_case")]
pub enum MagicLinkConfig {
    /// Version 1 of the magic link config
    V1(MagicLinkConfigV1),
}

/// Version 1 of the magic link config
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct MagicLinkConfigV1 {
    /// The restrictions applied to this authentication method
    pub restrictions: Vec<Restriction>,
}

/// Restriction applied to an authentication method
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Restriction {
    /// Restriction based on the email of the user
    Email(EmailRestriction),
    /// Restriction based on the role of the user
    Role(RoleRestriction),
}

/// Restriction based on the email of the user
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EmailRestriction {
    /// The email must contain the given value
    Contains(String),
    /// The email must not contain the given value
    NotContains(String),
}

/// Restriction based on the role of the user
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RoleRestriction {
    /// The user must not have the given role_id
    NotHasRole(String),
}
