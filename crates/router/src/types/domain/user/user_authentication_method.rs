use std::sync::LazyLock;

use common_enums::{Owner, UserAuthType};
use diesel_models::UserAuthenticationMethod;
use hyperswitch_masking::Secret;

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

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(tag = "auth_config_version", rename_all = "snake_case")]
pub enum AuthConfig {
    V1(AuthConfigV1),
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct AuthConfigV1 {
    pub auth_methods: Vec<AuthMethod>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(tag = "auth_method_version", rename_all = "snake_case")]
pub enum AuthMethod {
    V1(AuthMethodV1),
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthMethodV1 {
    MagicLink(MagicLinkConfig),
    Okta(SSOConfig),
    Google(SSOConfig),
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(tag = "sso_config_version", rename_all = "snake_case")]
pub enum SSOConfig {
    V1(SSOConfigV1),
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct SSOConfigV1 {
    pub base_url: String,
    pub client_id: Secret<String>,
    pub client_secret: Secret<String>,
    pub private_key: Option<Secret<String>>,
    pub restrictions: Restrictions,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(tag = "magic_link_config_version", rename_all = "snake_case")]
pub enum MagicLinkConfig {
    V1(MagicLinkConfigV1),
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct MagicLinkConfigV1 {
    pub restrictions: Restrictions,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Restrictions {
    pub email: Option<EmailRestriction>,
    pub role: Option<RoleRestriction>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct EmailRestriction {
    pub allowed_domains: Option<Vec<String>>,
    pub blocked_domains: Option<Vec<String>>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct RoleRestriction {
    pub excluded_roles: Option<Vec<String>>,
}
