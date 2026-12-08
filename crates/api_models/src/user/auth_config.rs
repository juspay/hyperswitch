//! Auth config of an owner, as the update auth config API accepts it.
//!
//! These types are not versioned: the router converts them to the versioned
//! types in `common_types::user` that are stored. Responses return only the
//! configured `common_types::user::AuthType`s, never these configs.

use hyperswitch_masking::Secret;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AuthConfig {
    pub auth_methods: Vec<AuthMethod>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthMethod {
    MagicLink(MagicLinkConfig),
    Okta(SSOConfig),
    Google(SSOConfig),
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SSOConfig {
    pub domain: String,
    pub client_id: Secret<String>,
    pub client_secret: Secret<String>,
    /// Empty when the method uses no private key.
    pub private_key: Secret<String>,
    pub restrictions: Vec<Restriction>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct MagicLinkConfig {
    pub restrictions: Vec<Restriction>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Restriction {
    Email(EmailRestriction),
    RoleRestriction(RoleRestriction),
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EmailRestriction {
    Contains(String),
    NotContains(String),
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RoleRestriction {
    NotHasRole(String),
}
