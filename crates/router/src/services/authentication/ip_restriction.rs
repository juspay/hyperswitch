//! IP restriction for requests authenticated with a merchant API key.
//!
//! The effective policy is the merchant's `ip_restriction` when it holds a value, otherwise the
//! organization's. The check runs only where the `api_keys.ip_restriction_enabled` Superposition
//! config is on for the merchant / organization. A missing or malformed policy then rejects the
//! request; otherwise the policy's status decides: `enabled` rejects violating requests, `shadow`
//! only logs and counts them, `disabled` skips the check.
use std::net::IpAddr;

use actix_web::http::header::HeaderMap;
use error_stack::{report, ResultExt};
use hyperswitch_domain_models::ip_restriction::{
    parse_allowed_ips, IpRestriction, IpRestrictionSource, StoredIpRestriction,
};
use router_env::logger;

use crate::{
    core::{
        configs::dimension_state,
        errors::{self, RouterResult},
        metrics,
    },
    routes::{app::SessionStateInfo, SessionState},
    types::{domain, transformers::ForeignTryFrom},
};

/// Why a request does not satisfy the IP restriction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, strum::IntoStaticStr)]
#[strum(serialize_all = "snake_case")]
enum Violation {
    /// Neither the merchant nor the organization has a policy.
    MissingPolicy,
    /// The stored policy is empty or malformed, or has an invalid `allowed_ips` entry.
    InvalidPolicy,
    /// The organization could not be fetched to read its fallback policy.
    OrganizationLookupFailed,
    /// `server.source_ip_header` is not configured.
    MissingHeaderConfig,
    /// The request does not carry the client IP header.
    MissingHeader,
    /// The client IP header is repeated or is not an IP address.
    InvalidHeader,
    /// The client IP is outside the allowed ranges.
    IpNotAllowed,
}

impl Violation {
    fn to_api_error(self) -> errors::ApiErrorResponse {
        match self {
            // Our configuration is broken: fail closed, but do not blame the caller.
            Self::OrganizationLookupFailed | Self::MissingHeaderConfig => {
                errors::ApiErrorResponse::InternalServerError
            }
            Self::MissingPolicy
            | Self::InvalidPolicy
            | Self::MissingHeader
            | Self::InvalidHeader
            | Self::IpNotAllowed => errors::ApiErrorResponse::AccessForbidden {
                resource: "from this IP address".to_string(),
            },
        }
    }
}

/// Checks the request IP against the IP restriction of the merchant that owns the API key.
///
/// Call this after the API key has been verified and its merchant account loaded.
pub(super) async fn check_api_key_ip_restriction<A>(
    state: &A,
    request_headers: &HeaderMap,
    merchant_account: &domain::MerchantAccount,
) -> RouterResult<()>
where
    A: SessionStateInfo + Sync,
{
    let session_state = state.session_state();
    if !is_check_enabled(&session_state, merchant_account).await {
        return Ok(());
    }

    let (policy_source, policy) = match resolve_policy(&session_state, merchant_account).await {
        Ok(resolved) => resolved,
        Err((policy_source, violation)) => {
            // There is no usable policy, hence no status that could relax the outcome: reject.
            record_violation(merchant_account, policy_source, true, violation, None, None);
            return Err(report!(violation.to_api_error()))
                .attach_printable("No usable API key IP restriction policy");
        }
    };
    let (is_enforced, allowed_ips) = match policy {
        IpRestriction::Enabled { allowed_ips } => (true, allowed_ips),
        IpRestriction::Shadow { allowed_ips } => (false, allowed_ips),
        IpRestriction::Disabled => {
            record_pass(policy_source, "skipped");
            return Ok(());
        }
    };

    let header_name = session_state.conf.server.source_ip_header.as_deref();
    match evaluate(&allowed_ips, request_headers, header_name) {
        Ok(()) => {
            record_pass(policy_source, "allowed");
            Ok(())
        }
        Err((violation, client_ip)) => {
            record_violation(
                merchant_account,
                Some(policy_source),
                is_enforced,
                violation,
                client_ip,
                header_name,
            );
            if is_enforced {
                Err(report!(violation.to_api_error())).attach_printable_lazy(|| {
                    let reason: &'static str = violation.into();
                    format!("API key IP restriction violated: {reason}")
                })
            } else {
                Ok(())
            }
        }
    }
}

/// Counts a request that did not violate the policy: `allowed`, or `skipped` by a disabled policy.
fn record_pass(policy_source: IpRestrictionSource, outcome: &'static str) {
    let source_name: &'static str = policy_source.into();
    metrics::API_KEY_IP_RESTRICTION_EVALUATION.add(
        1,
        router_env::metric_attributes!(("policy_source", source_name), ("outcome", outcome)),
    );
}

/// Counts and logs a violation, which is `blocked` when enforced and `would_block` otherwise.
///
/// The client IP is only logged: as a metric attribute, it would create a series per caller IP.
fn record_violation(
    merchant_account: &domain::MerchantAccount,
    policy_source: Option<IpRestrictionSource>,
    is_enforced: bool,
    violation: Violation,
    client_ip: Option<IpAddr>,
    header_name: Option<&str>,
) {
    let source_name: &'static str = match (policy_source, violation) {
        (Some(source), _) => source.into(),
        (None, Violation::MissingPolicy) => "none",
        (None, _) => "unknown",
    };
    let outcome = if is_enforced {
        "blocked"
    } else {
        "would_block"
    };
    let reason: &'static str = violation.into();
    metrics::API_KEY_IP_RESTRICTION_EVALUATION.add(
        1,
        router_env::metric_attributes!(
            ("policy_source", source_name),
            ("outcome", outcome),
            ("reason", reason),
            ("merchant_id", merchant_account.get_id().clone()),
        ),
    );
    logger::warn!(
        merchant_id = ?merchant_account.get_id(),
        organization_id = ?merchant_account.get_org_id(),
        outcome,
        policy_source = source_name,
        reason,
        client_ip = ?client_ip,
        header = ?header_name,
        "API key request violates the IP restriction"
    );
}

async fn is_check_enabled(
    session_state: &SessionState,
    merchant_account: &domain::MerchantAccount,
) -> bool {
    let merchant_id = merchant_account.get_id();
    // Both merchant dimensions name the merchant that owns the API key, so either can be targeted.
    dimension_state::Dimensions::new()
        .with_provider_merchant_id(dimension_state::ProviderMerchantId::new(
            merchant_id.clone(),
        ))
        .with_processor_merchant_id(dimension_state::ProcessorMerchantId::from(
            merchant_id.clone(),
        ))
        .with_organization_id(merchant_account.get_org_id().clone())
        .get_api_key_ip_restriction_enabled(
            session_state.store.as_ref(),
            session_state.superposition_service.as_ref(),
            Some(merchant_id),
        )
        .await
}

/// The merchant's policy when its column holds a value, otherwise the organization's.
async fn resolve_policy(
    session_state: &SessionState,
    merchant_account: &domain::MerchantAccount,
) -> Result<(IpRestrictionSource, IpRestriction), (Option<IpRestrictionSource>, Violation)> {
    if let Some(policy) = read_policy(merchant_account.ip_restriction.as_ref()) {
        let source = IpRestrictionSource::Merchant;
        return policy
            .map(|policy| (source, policy))
            .map_err(|violation| (Some(source), violation));
    }

    let organization = session_state
        .accounts_store
        .find_organization_by_org_id(merchant_account.get_org_id())
        .await
        .map_err(|error| {
            logger::error!(
                ?error,
                organization_id = ?merchant_account.get_org_id(),
                "Failed to fetch organization for API key IP restriction"
            );
            (None, Violation::OrganizationLookupFailed)
        })?;

    let source = IpRestrictionSource::Organization;
    read_policy(organization.ip_restriction.as_ref())
        .ok_or((None, Violation::MissingPolicy))?
        .map(|policy| (source, policy))
        .map_err(|violation| (Some(source), violation))
}

/// Reads a stored policy, returning `None` when the column holds no value (SQL or JSON null).
fn read_policy(stored: Option<&StoredIpRestriction>) -> Option<Result<IpRestriction, Violation>> {
    match stored? {
        StoredIpRestriction::Valid(policy) => Some(Ok(policy.clone())),
        StoredIpRestriction::Invalid(serde_json::Value::Null) => None,
        StoredIpRestriction::Invalid(_) => Some(Err(Violation::InvalidPolicy)),
    }
}

/// Checks the client IP against the allowed IPs, returning the violation and, when known, the client IP.
fn evaluate(
    allowed_ips: &[String],
    request_headers: &HeaderMap,
    header_name: Option<&str>,
) -> Result<(), (Violation, Option<IpAddr>)> {
    let allowed_ranges = parse_allowed_ips(allowed_ips).map_err(|error| {
        logger::error!(%error, "API key IP restriction policy has an invalid entry");
        (Violation::InvalidPolicy, None)
    })?;
    let client_ip =
        extract_client_ip(request_headers, header_name).map_err(|violation| (violation, None))?;
    if allowed_ranges.iter().any(|range| range.contains(client_ip)) {
        Ok(())
    } else {
        Err((Violation::IpNotAllowed, Some(client_ip)))
    }
}

/// Reads the client IP from the configured header, which the edge proxy must set.
fn extract_client_ip(
    request_headers: &HeaderMap,
    header_name: Option<&str>,
) -> Result<IpAddr, Violation> {
    let header_name = header_name
        .filter(|name| !name.is_empty())
        .ok_or(Violation::MissingHeaderConfig)?;
    let mut values = request_headers.get_all(header_name);
    let value = values.next().ok_or(Violation::MissingHeader)?;
    // A repeated header means something other than the edge proxy set it.
    if values.next().is_some() {
        return Err(Violation::InvalidHeader);
    }
    IpAddr::foreign_try_from(value).map_err(|_| Violation::InvalidHeader)
}

#[cfg(test)]
mod tests {
    use actix_web::http::header::{HeaderMap, HeaderName, HeaderValue};
    use hyperswitch_domain_models::ip_restriction::IpRestriction;
    use serde_json::json;

    use super::{evaluate, read_policy, Violation};

    const HEADER: &str = "x-client-ip";

    fn ips(values: &[&str]) -> Vec<String> {
        values.iter().map(ToString::to_string).collect()
    }

    fn headers(values: &[&str]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for value in values {
            headers.append(
                HeaderName::from_static(HEADER),
                HeaderValue::from_str(value).unwrap(),
            );
        }
        headers
    }

    fn violation(
        allowed_ips: &[String],
        headers: &HeaderMap,
        header: Option<&str>,
    ) -> Option<Violation> {
        evaluate(allowed_ips, headers, header)
            .err()
            .map(|(violation, _)| violation)
    }

    #[test]
    fn allows_listed_ip() {
        let allowed_ips = ips(&["203.0.113.10", "10.0.0.0/24"]);
        for ip in ["203.0.113.10", "10.0.0.7", "10.0.0.7:443"] {
            assert_eq!(
                violation(&allowed_ips, &headers(&[ip]), Some(HEADER)),
                None,
                "{ip}"
            );
        }
    }

    #[test]
    fn rejects_unlisted_ip() {
        let allowed_ips = ips(&["203.0.113.10"]);
        assert_eq!(
            evaluate(&allowed_ips, &headers(&["198.51.100.1"]), Some(HEADER)),
            Err((
                Violation::IpNotAllowed,
                Some("198.51.100.1".parse().unwrap())
            ))
        );
    }

    #[test]
    fn only_null_counts_as_no_policy() {
        let read = |value| read_policy(Some(&serde_json::from_value(value).unwrap()));
        assert_eq!(read_policy(None), None);
        assert_eq!(read(json!(null)), None);
        for value in [json!({}), json!({ "status": "enforce" })] {
            assert_eq!(read(value), Some(Err(Violation::InvalidPolicy)));
        }
        let value = json!({ "status": "enabled", "allowed_ips": ["203.0.113.10"] });
        assert_eq!(
            read(value),
            Some(Ok(IpRestriction::Enabled {
                allowed_ips: ips(&["203.0.113.10"])
            }))
        );
    }

    #[test]
    fn empty_list_allows_nothing() {
        let allowed_ips = ips(&[]);
        assert_eq!(
            violation(&allowed_ips, &headers(&["203.0.113.10"]), Some(HEADER)),
            Some(Violation::IpNotAllowed)
        );
    }

    #[test]
    fn invalid_entry_fails_the_policy() {
        let allowed_ips = ips(&["203.0.113.10", "10.0.0.1/24"]);
        assert_eq!(
            violation(&allowed_ips, &headers(&["203.0.113.10"]), Some(HEADER)),
            Some(Violation::InvalidPolicy)
        );
    }

    #[test]
    fn rejects_missing_or_ambiguous_client_ip() {
        let allowed_ips = ips(&["203.0.113.10"]);
        for (headers, header_name, expected) in [
            (
                headers(&["203.0.113.10"]),
                None,
                Violation::MissingHeaderConfig,
            ),
            (
                headers(&["203.0.113.10"]),
                Some(""),
                Violation::MissingHeaderConfig,
            ),
            (headers(&[]), Some(HEADER), Violation::MissingHeader),
            (
                headers(&["203.0.113.10", "203.0.113.10"]),
                Some(HEADER),
                Violation::InvalidHeader,
            ),
            (
                headers(&["203.0.113.10, 198.51.100.1"]),
                Some(HEADER),
                Violation::InvalidHeader,
            ),
            (
                headers(&["not-an-ip"]),
                Some(HEADER),
                Violation::InvalidHeader,
            ),
        ] {
            assert_eq!(
                violation(&allowed_ips, &headers, header_name),
                Some(expected)
            );
        }
    }
}
