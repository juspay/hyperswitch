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

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::{
        net::TcpListener,
        sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        },
    };

    use actix_web::{web, App, HttpRequest, HttpResponse, HttpServer};
    use hyperswitch_masking::Secret;

    use super::*;

    #[test]
    fn invalid_tenant_header_fails_client_initialization() {
        assert!(matches!(
            RouterClient::new(
                "http://router.invalid".parse().unwrap(),
                "public\r\nx-injected: value",
                &Proxy::default(),
            ),
            Err(RouterError::Unavailable)
        ));
    }

    #[actix_web::test]
    async fn configured_http_proxy_preserves_api_paths_and_credentials() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy = Proxy {
            http_url: Some(format!("http://{}", listener.local_addr().unwrap())),
            ..Proxy::default()
        };
        let calls = Arc::new(AtomicUsize::new(0));
        let observed = calls.clone();
        let server = HttpServer::new(move || {
            let calls = calls.clone();
            App::new().default_service(web::to(move |request: HttpRequest, body: web::Bytes| {
                let calls = calls.clone();
                async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    assert_eq!(request.headers().get("x-tenant-id").unwrap(), "public");
                    assert_eq!(
                        request.headers().get("user-agent").unwrap(),
                        "hyperswitch-observability"
                    );
                    assert!(request.headers().get("cookie").is_none());
                    match request.uri().path() {
                        "/api/user/internal/authorize" => {
                            assert_eq!(request.method(), "POST");
                            let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
                            assert_eq!(body.get("token").unwrap(), "signed.token.value");
                            assert_eq!(body.get("permission").unwrap(), "MerchantMonitoringRead");
                            HttpResponse::Ok().finish()
                        }
                        _ => panic!("unexpected Router path"),
                    }
                }
            }))
        })
        .workers(1)
        .listen(listener)
        .unwrap()
        .run();
        let handle = server.handle();
        actix_web::rt::spawn(server);
        let client = RouterClient::new(
            "http://router.invalid/api".parse().unwrap(),
            "public",
            &proxy,
        )
        .unwrap();
        assert_eq!(
            client
                .authorize_token(
                    &Secret::new("signed.token.value".into()),
                    "MerchantMonitoringRead"
                )
                .await,
            Ok(())
        );
        assert_eq!(observed.load(Ordering::SeqCst), 1);
        handle.stop(true).await;
    }

    #[test]
    fn invalid_proxy_configuration_fails_closed() {
        let proxy = Proxy {
            https_url: Some("http://[".into()),
            ..Proxy::default()
        };
        assert!(matches!(
            RouterClient::new(
                "https://app.hyperswitch.io/api/".parse().unwrap(),
                "public",
                &proxy
            ),
            Err(RouterError::Unavailable)
        ));
    }

    #[test]
    fn router_endpoints_preserve_the_configured_base_path() {
        for (base, expected) in [
            ("http://router:80", "http://router/"),
            ("http://router:80/", "http://router/"),
            (
                "https://app.hyperswitch.io/api",
                "https://app.hyperswitch.io/api/",
            ),
            (
                "https://app.hyperswitch.io/api/",
                "https://app.hyperswitch.io/api/",
            ),
        ] {
            let client = RouterClient::new(
                Url::parse(base).expect("valid base URL"),
                "public",
                &Proxy::default(),
            )
            .expect("HTTP client builds");
            for endpoint in ["user/internal/authorize", "user"] {
                assert_eq!(
                    client
                        .base_url
                        .join(endpoint)
                        .expect("valid endpoint")
                        .as_str(),
                    format!("{expected}{endpoint}"),
                );
            }
        }
    }
}
