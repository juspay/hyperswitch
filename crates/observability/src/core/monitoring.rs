use actix_web::{
    cookie::{Cookie, SameSite},
    http::header::{HeaderValue, SET_COOKIE},
};
use api_models::observability::monitoring::{
    GrafanaAuthRequest, GrafanaAuthResponse, GrafanaSessionResponse,
};
use error_stack::{report, ResultExt};
use hyperswitch_masking::{PeekInterface, Secret};

use crate::{
    domain::monitoring::generate_grafana_login,
    errors::ObservabilityAppError,
    routes::AppState,
    services::auth::{self, Permission},
    types::{ApplicationResponse, ObservabilityResponse},
};

const GRAFANA_TOKEN_COOKIE: &str = "grafana_token";
const GRAFANA_COOKIE_PATH: &str = "/api/observability-plane/grafana";

pub async fn authorize_grafana_user(
    state: AppState,
    request: GrafanaAuthRequest,
) -> ObservabilityResponse<GrafanaAuthResponse> {
    auth::authorize_token(&state, &request.token, Permission::MerchantMonitoringRead).await?;
    let email = auth::get_user_email(&state, &request.token).await?;
    let grafana_login = generate_grafana_login(&email).ok_or_else(|| {
        report!(ObservabilityAppError::InternalServerError)
            .attach_printable("Router returned an email that cannot name a Grafana login")
    })?;
    Ok(ApplicationResponse::json(GrafanaAuthResponse {
        grafana_login,
    }))
}

pub async fn create_grafana_session(
    state: AppState,
    id: String,
    token: Secret<String>,
) -> ObservabilityResponse<GrafanaSessionResponse> {
    let email = auth::get_user_email(&state, &token).await?;
    generate_grafana_login(&email).ok_or_else(|| {
        report!(ObservabilityAppError::InternalServerError)
            .attach_printable("Router returned an email that cannot name a Grafana login")
    })?;
    let embed_url = state
        .conf
        .monitoring
        .destinations
        .get(&id)
        .ok_or_else(|| report!(ObservabilityAppError::MonitoringDestinationNotFound))?
        .to_string();
    let cookie = Cookie::build(GRAFANA_TOKEN_COOKIE, token.peek().clone())
        .path(GRAFANA_COOKIE_PATH)
        .secure(true)
        .http_only(true)
        .same_site(SameSite::Strict)
        .finish();
    let mut cookie_header = HeaderValue::from_str(&cookie.to_string())
        .change_context(ObservabilityAppError::InternalServerError)
        .attach_printable("Failed to build the Grafana session cookie")?;
    cookie_header.set_sensitive(true);
    Ok(ApplicationResponse::JsonWithHeaders {
        data: GrafanaSessionResponse { embed_url },
        headers: vec![(SET_COOKIE, cookie_header)],
    })
}
