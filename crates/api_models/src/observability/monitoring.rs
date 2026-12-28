use hyperswitch_masking::Secret;
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GrafanaAuthRequest {
    pub token: Secret<String>,
}

#[derive(Debug, Serialize)]
pub struct GrafanaAuthResponse {
    pub grafana_login: String,
}

#[derive(Debug, Serialize)]
pub struct GrafanaSessionResponse {
    pub embed_url: String,
}
