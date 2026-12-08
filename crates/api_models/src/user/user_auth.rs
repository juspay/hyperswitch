use common_enums::{AuthType, SsoAuthType};
use common_types::user::user_auth::{OwnerName, Restriction};
use common_utils::id_type;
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
    MicrosoftEntraId(SsoConfig),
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

#[derive(Debug, Deserialize, Serialize)]
pub struct UpdateAuthConfigRequest {
    pub owner_name: Option<OwnerName>,
    pub org_id: Option<id_type::OrganizationId>,
    pub config: Option<AuthConfig>,
}

#[derive(Debug, Serialize)]
pub struct AuthConfigResponse {
    pub id: String,
    pub owner_name: Option<OwnerName>,
    pub org_id: Option<id_type::OrganizationId>,
    pub auth_methods: Vec<AuthType>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct GetAuthConfigByOwnerNameRequest {
    pub owner_name: OwnerName,
}

#[derive(Debug, Serialize)]
pub struct AuthConfigByOwnerNameResponse {
    pub owner_name: OwnerName,
    pub auth_methods: Vec<AuthType>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct GetSsoAuthUrlV2Request {
    pub sso_type: SsoAuthType,
    pub auth_owner_name: OwnerName,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct AuthSelectV2Request {
    pub auth_owner_name: Option<OwnerName>,
    pub auth_type: AuthType,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct AuthSelectV2QueryParam {
    pub auth_owner_name: Option<OwnerName>,
}
