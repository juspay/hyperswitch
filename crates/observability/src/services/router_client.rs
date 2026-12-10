//! Dedicated Router transport. No JWT decoding, caller-header forwarding or body logging.

use std::time::Duration;

use common_utils::errors::CustomResult;
use error_stack::{report, ResultExt};
use external_services::http_client::client::get_client_builder;
use hyperswitch_interfaces::types::Proxy;
use reqwest::{
    header::{HeaderMap, HeaderValue},
    Client,
};
use url::Url;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum RouterError {
    #[error("Router is unavailable")]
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

    /// Calls the Router's liveness route, which needs no credentials. It goes through the same
    /// proxy, headers and timeout as authorization calls, so a pass means those can reach it too.
    pub async fn health_check(&self) -> CustomResult<(), RouterError> {
        let url = self
            .base_url
            .join("health")
            .change_context(RouterError::Unavailable)?;
        let response = self
            .client
            .get(url)
            .send()
            .await
            .change_context(RouterError::Unavailable)?;
        let status = response.status();
        if status.is_success() {
            Ok(())
        } else {
            Err(report!(RouterError::Unavailable))
                .attach_printable(format!("Router answered with status {status}"))
        }
    }
}
