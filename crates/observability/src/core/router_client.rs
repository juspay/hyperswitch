//! Dedicated Router transport. No JWT decoding, caller-header forwarding or body logging.

use std::time::Duration;

use external_services::http_client::client::get_client_builder;
use hyperswitch_interfaces::types::Proxy;
use reqwest::{
    header::{HeaderMap, HeaderValue},
    Client, Response,
};
use url::Url;

mod authorize_token;

#[derive(Debug, PartialEq, Eq)]
pub enum RouterError {
    InvalidCredential,
    PermissionDenied,
    Unavailable,
}

/// Shared connection pool, constructed once in application state.
#[derive(Clone)]
pub struct RouterClient {
    client: Client,
    base_url: Url,
}

impl RouterClient {
    pub fn new(mut base_url: Url, tenant_id: &str, proxy: &Proxy) -> Result<Self, RouterError> {
        // Treat the configured path as a directory so /api works with or without a trailing slash.
        if !base_url.path().ends_with('/') {
            base_url.set_path(&format!("{}/", base_url.path()));
        }
        let mut builder = get_client_builder(proxy).map_err(|_| RouterError::Unavailable)?;
        if !proxy.has_proxy_config() {
            // With no explicit proxy, retain direct transport rather than inheriting environment proxies.
            builder = builder.no_proxy();
        }
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-tenant-id",
            HeaderValue::from_str(tenant_id).map_err(|_| RouterError::Unavailable)?,
        );
        Ok(Self {
            client: builder
                .default_headers(headers)
                // Public Router ingress requires a User-Agent on service-to-service requests.
                .user_agent("hyperswitch-observability")
                .timeout(Duration::from_secs(3))
                .build()
                .map_err(|_| RouterError::Unavailable)?,
            base_url,
        })
    }
}

async fn read_bounded(mut response: Response) -> Result<Vec<u8>, RouterError> {
    const LIMIT: usize = 64 * 1024;
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| RouterError::Unavailable)?
    {
        if chunk.len() > LIMIT - body.len() {
            return Err(RouterError::Unavailable);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}
