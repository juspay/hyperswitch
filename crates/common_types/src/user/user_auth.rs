//! Types related to user authentication configs

use common_enums::{AuthType, SsoAuthType};
use common_utils::errors::ValidationError;
#[cfg(feature = "diesel")]
use diesel::{sql_types::Text, AsExpression, FromSqlRow};
use error_stack::report;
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
    /// Microsoft Entra ID SSO authentication
    MicrosoftEntraId(SsoConfig),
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
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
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
    /// The domain of the email must be the given value
    Contains(String),
    /// The domain of the email must not be the given value
    NotContains(String),
}

/// Restriction based on the role of the user
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RoleRestriction {
    /// The user must not have the given role_id
    NotHasRole(String),
}

impl AuthMethod {
    /// The type of this authentication method
    pub fn auth_type(&self) -> AuthType {
        match self {
            Self::V1(AuthMethodV1::MagicLink(_)) => AuthType::MagicLink,
            Self::V1(AuthMethodV1::Okta(_)) => AuthType::Sso(SsoAuthType::Okta),
            Self::V1(AuthMethodV1::Google(_)) => AuthType::Sso(SsoAuthType::Google),
            Self::V1(AuthMethodV1::MicrosoftEntraId(_)) => {
                AuthType::Sso(SsoAuthType::MicrosoftEntraId)
            }
        }
    }
}

impl Restriction {
    /// Whether this restriction blocks a user with the given email domain and role ids
    pub fn is_restricted(&self, email_domain: &str, role_ids: &[String]) -> bool {
        match self {
            Self::Email(restriction) => restriction.is_restricted(email_domain),
            Self::Role(restriction) => restriction.is_restricted(role_ids),
        }
    }
}

impl EmailRestriction {
    /// Whether this restriction blocks the given email domain
    pub fn is_restricted(&self, email_domain: &str) -> bool {
        let is_domain =
            |value: &str| email_domain.eq_ignore_ascii_case(value.trim_start_matches('@'));
        match self {
            Self::Contains(value) => !is_domain(value),
            Self::NotContains(value) => is_domain(value),
        }
    }
}

impl RoleRestriction {
    /// Whether this restriction blocks a user with the given role ids
    pub fn is_restricted(&self, role_ids: &[String]) -> bool {
        match self {
            Self::NotHasRole(role_id) => role_ids.contains(role_id),
        }
    }
}

const OWNER_NAME_MAX_LENGTH: usize = 64;

/// Unique name of the owner of an authentication config
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Text))]
#[serde(try_from = "String")]
pub struct OwnerName(String);

impl OwnerName {
    /// Validates and lowercases the given name
    pub fn new(name: &str) -> error_stack::Result<Self, ValidationError> {
        let name = name.trim().to_ascii_lowercase();
        let has_valid_length = (1..=OWNER_NAME_MAX_LENGTH).contains(&name.len());
        let has_only_allowed_characters = name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '.' | '_'));

        (has_valid_length && has_only_allowed_characters)
            .then_some(Self(name))
            .ok_or_else(|| {
                report!(ValidationError::IncorrectValueProvided {
                    field_name: "owner_name".into(),
                })
            })
    }
}

impl std::fmt::Display for OwnerName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for OwnerName {
    type Error = error_stack::Report<ValidationError>;

    fn try_from(name: String) -> Result<Self, Self::Error> {
        Self::new(&name)
    }
}

#[cfg(feature = "diesel")]
impl diesel::serialize::ToSql<Text, diesel::pg::Pg> for OwnerName {
    fn to_sql<'b>(
        &'b self,
        out: &mut diesel::serialize::Output<'b, '_, diesel::pg::Pg>,
    ) -> diesel::serialize::Result {
        <String as diesel::serialize::ToSql<Text, diesel::pg::Pg>>::to_sql(&self.0, out)
    }
}

#[cfg(feature = "diesel")]
impl diesel::deserialize::FromSql<Text, diesel::pg::Pg> for OwnerName {
    fn from_sql(bytes: diesel::pg::PgValue<'_>) -> diesel::deserialize::Result<Self> {
        <String as diesel::deserialize::FromSql<Text, diesel::pg::Pg>>::from_sql(bytes).map(Self)
    }
}
