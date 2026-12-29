//! DNS-resolution guard for outbound destinations (webhook URLs, proxy destinations and other
//! public-internet requests), preventing SSRF via domain names that resolve to non-public addresses.

use std::{
    collections::HashSet,
    io,
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use common_utils::{
    errors::{CustomResult, ValidationError},
    fp_utils::when,
    outbound_url::{is_global_ip, SafeOutboundUrl},
};
use error_stack::{Report, ResultExt};
use hyperswitch_interfaces::{errors::HttpClientError, types::Proxy};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use router_env::logger;
use url::Host;

use super::metrics;

const DNS_LOOKUP_TIMEOUT: Duration = Duration::from_secs(2);

const ENVIRONMENT_PROXY_VARIABLES: [&str; 6] = [
    "HTTP_PROXY",
    "http_proxy",
    "HTTPS_PROXY",
    "https_proxy",
    "ALL_PROXY",
    "all_proxy",
];

fn invalid_dns_destination() -> ValidationError {
    ValidationError::InvalidValue {
        message: "URL hostname must resolve to publicly routable IP addresses".to_string(),
    }
}

/// DNS resolver that rejects hostnames resolving to non-public addresses at connection time, so
/// the validated address is the connected address.
#[derive(Debug, Clone, Default)]
pub struct GlobalOnlyResolver {
    proxy_hosts: Arc<HashSet<String>>,
}

impl GlobalOnlyResolver {
    /// A resolver that lets the hostnames of the configured proxies through unchecked.
    pub fn new(proxy_config: &Proxy) -> Self {
        let configured_proxies = [&proxy_config.http_url, &proxy_config.https_url]
            .into_iter()
            .flatten()
            .cloned();
        let environment_proxies = ENVIRONMENT_PROXY_VARIABLES
            .into_iter()
            .filter_map(|variable| std::env::var(variable).ok());
        let proxy_hosts = configured_proxies
            .chain(environment_proxies)
            .filter_map(|proxy_url| proxy_hostname(&proxy_url))
            .collect();
        Self {
            proxy_hosts: Arc::new(proxy_hosts),
        }
    }
}

fn proxy_hostname(proxy_url: &str) -> Option<String> {
    let proxy_url_with_scheme = match proxy_url.contains("://") {
        true => proxy_url.to_owned(),
        false => format!("http://{proxy_url}"),
    };
    url::Url::parse(&proxy_url_with_scheme)
        .ok()
        .and_then(|parsed| parsed.host_str().map(str::to_ascii_lowercase))
}

impl Resolve for GlobalOnlyResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_owned();
        let is_proxy_host = self.proxy_hosts.contains(&host.to_ascii_lowercase());
        Box::pin(async move {
            let addresses = lookup_addresses(&host).await?;
            // The proxy's own address is not filtered: reaching the destinations behind it is
            // controlled by the proxy's security groups, so the is_global check is skipped here.
            if !is_proxy_host {
                ensure_public(&host, &addresses)?;
            }
            let resolved: Addrs = Box::new(addresses.into_iter());
            Ok(resolved)
        })
    }
}

/// The [`HttpClientError::DestinationNotAllowed`] raised by [`GlobalOnlyResolver`], if it is one of
/// the failure's causes.
pub fn find_destination_not_allowed(
    error: &(dyn std::error::Error + 'static),
) -> Option<HttpClientError> {
    std::iter::successors(Some(error), |err| err.source())
        .filter_map(|err| err.downcast_ref::<HttpClientError>())
        .find(|err| matches!(err, HttpClientError::DestinationNotAllowed(_)))
        .cloned()
}

/// Rejects a URL whose host is an IP literal that is not publicly routable. Connections to IP
/// literals never reach the DNS resolver, so they are checked here instead.
pub fn ensure_public_url_host(url: &url::Url) -> Result<(), HttpClientError> {
    let literal = match url.host() {
        Some(Host::Ipv4(address)) => Some(IpAddr::V4(address)),
        Some(Host::Ipv6(address)) => Some(IpAddr::V6(address)),
        Some(Host::Domain(_)) | None => None,
    };
    literal.map_or(Ok(()), |address| {
        ensure_public(&address.to_string(), &[SocketAddr::new(address, 0)])
    })
}

fn ensure_public(host: &str, addresses: &[SocketAddr]) -> Result<(), HttpClientError> {
    when(contains_non_global(addresses), || report_blocked(host))
}

fn report_blocked(host: &str) -> Result<(), HttpClientError> {
    metrics::OUTBOUND_DESTINATION_BLOCKED
        .add(1, router_env::metric_attributes!(("host", host.to_owned())));
    logger::warn!(
        host,
        "outbound destination resolves to a non-public address"
    );
    Err(HttpClientError::DestinationNotAllowed(host.to_owned()))
}

async fn lookup_addresses(host: &str) -> io::Result<Vec<SocketAddr>> {
    let resolved = tokio::time::timeout(DNS_LOOKUP_TIMEOUT, tokio::net::lookup_host((host, 0)))
        .await
        .map_err(|error| {
            io::Error::new(
                io::ErrorKind::TimedOut,
                format!("DNS lookup for {host} timed out: {error}"),
            )
        })??;
    let addresses: Vec<SocketAddr> = resolved.collect();
    when(addresses.is_empty(), || {
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            "DNS lookup returned no addresses",
        ))
    })?;
    Ok(addresses)
}

fn contains_non_global(addresses: &[SocketAddr]) -> bool {
    addresses.iter().any(|address| !is_global_ip(address.ip()))
}

/// Validate proxy bypass rules and resolve hostnames before using a merchant-supplied URL as an
/// outbound destination.
pub async fn validate_destination(
    url: &SafeOutboundUrl,
    bypass_proxy_hosts: Option<&str>,
) -> CustomResult<(), ValidationError> {
    let outcome: CustomResult<(), ValidationError> = async {
        url.validate_proxy_bypass_hosts(bypass_proxy_hosts)?;

        // IP literals were validated during parsing; only domain names need DNS resolution.
        match url.host() {
            Some(Host::Domain(host)) => {
                let addresses = lookup_addresses(host)
                    .await
                    .change_context(invalid_dns_destination())?;

                when(contains_non_global(&addresses), || {
                    Err(Report::new(invalid_dns_destination()))
                })
            }
            _ => Ok(()),
        }
    }
    .await;

    outcome.inspect_err(|error| {
        logger::warn!(
            destination = url.get_string_repr(),
            ?error,
            "rejected outbound destination"
        );
    })
}
