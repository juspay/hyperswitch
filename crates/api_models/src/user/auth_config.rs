use common_types::user::user_auth::Restriction;
use hyperswitch_masking::Secret;
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, Serialize)]
pub struct AuthConfig {
    pub auth_methods: Vec<AuthMethod>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthMethod {
    MagicLink(MagicLinkConfig),
    Okta(SsoConfig),
    Google(SsoConfig),
}

#[derive(Debug, Deserialize, Serialize)]
pub struct SsoConfig {
    pub domain: String,
    pub client_id: Secret<String>,
    pub client_secret: Secret<String>,
    pub private_key: Option<Secret<String>>,
    pub restrictions: Vec<Restriction>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct MagicLinkConfig {
    pub restrictions: Vec<Restriction>,
}
