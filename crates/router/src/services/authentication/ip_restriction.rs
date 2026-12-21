//! IP restriction for requests authenticated with a merchant API key.
//!
//! The effective policy is the merchant's `ip_restriction` when it holds a value, otherwise the
//! organization's. The check runs only where the `api_keys.ip_restriction_enabled` Superposition
//! config is on for the merchant / organization. Requests are rejected if there is no policy;
//! otherwise its status decides: `enabled` rejects violating requests, `shadow` only logs and counts
//! them, `disabled` skips the check.
use std::net::IpAddr;

use actix_web::http::header::HeaderMap;
use common_types::ip_restriction::{IpRestriction, IpRestrictionStatus};
use common_utils::{
    errors::{CustomResult, ErrorSwitch, ReportSwitchExt},
    id_type, pii,
    secret::PeekInterface,
};
use error_stack::{report, Report, ResultExt};
use hyperswitch_domain_models::ip_range::AllowedIpRange;
use hyperswitch_masking::Secret;
use router_env::logger;

use crate::{
    core::{
        configs::dimension_state,
        errors::{self, RouterResult},
        metrics,
    },
    routes::SessionState,
    types::{domain, transformers::ForeignTryFrom},
};

/// Checks the request IP against the IP restriction of the merchant that owns the API key.
///
/// Call this after the API key has been verified. Both the config that turns the check on and the
/// policy are those of the API key's owner, whichever merchant the request acts on.
pub(super) async fn check_api_key_ip_restriction(
    state: &SessionState,
    request_headers: &HeaderMap,
    api_key_owner: &domain::MerchantAccount,
) -> RouterResult<()> {
    if is_check_enabled(state, api_key_owner).await {
        let resolved = ResolvedPolicy::fetch(state, api_key_owner).await;
        let decision = match resolved.policy {
            Ok(policy) => {
                Decision::evaluate(&policy, request_headers, state.conf.source_ip_header())
            }
            // Without a usable policy, there is no status that could relax the decision.
            Err(violation) => Decision::Blocked(violation),
        };
        decision.record(api_key_owner, resolved.source);
        decision.into_result()
    } else {
        Ok(())
    }
}

async fn is_check_enabled(state: &SessionState, api_key_owner: &domain::MerchantAccount) -> bool {
    // The owner is the provider, except for a connected merchant's own key: its provider is the
    // platform merchant, but the check is still enabled by the connected merchant's id.
    let provider_merchant_id =
        dimension_state::ProviderMerchantId::new(api_key_owner.get_id().clone());

    dimension_state::Dimensions::new()
        .with_provider_merchant_id(provider_merchant_id)
        .with_organization_id(api_key_owner.get_org_id().clone())
        .get_api_key_ip_restriction_enabled(
            state.store.as_ref(),
            state.superposition_service.as_ref(),
            Some(api_key_owner.get_id()),
        )
        .await
}

/// Why a request does not satisfy the IP restriction. The variant name is the metric's `reason`.
#[derive(Debug, strum::IntoStaticStr, thiserror::Error)]
#[strum(serialize_all = "snake_case")]
enum Violation {
    #[error("Neither the merchant nor the organization has an IP restriction policy")]
    MissingPolicy,
    #[error("The IP restriction policy has an invalid `allowed_ips` entry")]
    InvalidPolicy,
    #[error("Failed to fetch the organization to read its IP restriction policy")]
    OrganizationLookupFailed,
    #[error("Client IP header is not configured")]
    MissingHeaderConfig,
    #[error("Client IP header is missing")]
    MissingHeader,
    #[error("Client IP header is repeated or is not an IP address")]
    InvalidHeader,
    #[error("Client IP is outside the allowed ranges")]
    IpNotAllowed,
}

impl ErrorSwitch<errors::ApiErrorResponse> for Violation {
    fn switch(&self) -> errors::ApiErrorResponse {
        match self {
            // The caller cannot fix our configuration or stored policy: fail closed with a 5xx.
            Self::MissingPolicy
            | Self::InvalidPolicy
            | Self::OrganizationLookupFailed
            | Self::MissingHeaderConfig => errors::ApiErrorResponse::InternalServerError,
            Self::MissingHeader | Self::InvalidHeader | Self::IpNotAllowed => {
                errors::ApiErrorResponse::AccessForbidden {
                    resource: "from this IP address".to_string(),
                }
            }
        }
    }
}

/// What to do with a request. The variant name is the metric's `outcome`.
#[derive(Debug, strum::IntoStaticStr)]
#[strum(serialize_all = "snake_case")]
enum Decision {
    /// The client IP is allowed.
    Allowed,
    /// The policy is disabled, so the client IP was not checked.
    Skipped,
    /// The request violates a policy in shadow mode, so it is let through.
    WouldBlock(Report<Violation>),
    /// The request is rejected.
    Blocked(Report<Violation>),
}

impl Decision {
    fn evaluate(
        policy: &IpRestriction,
        request_headers: &HeaderMap,
        header_name: Option<&str>,
    ) -> Self {
        match policy.status {
            IpRestrictionStatus::Disabled => Self::Skipped,
            IpRestrictionStatus::Enabled | IpRestrictionStatus::Shadow => {
                match verify_client_ip(&policy.allowed_ips, request_headers, header_name) {
                    Ok(()) => Self::Allowed,
                    Err(violation) if policy.is_enforced() => Self::Blocked(violation),
                    Err(violation) => Self::WouldBlock(violation),
                }
            }
        }
    }

    /// Counts the decision, and logs the violation if there is one.
    fn record(&self, api_key_owner: &domain::MerchantAccount, policy_source: PolicySource) {
        let outcome: &'static str = self.into();
        let policy_source: &'static str = policy_source.into();
        match self {
            Self::Allowed | Self::Skipped => metrics::API_KEY_IP_RESTRICTION_EVALUATION.add(
                1,
                router_env::metric_attributes!(
                    ("policy_source", policy_source),
                    ("outcome", outcome)
                ),
            ),
            Self::WouldBlock(violation) | Self::Blocked(violation) => {
                let reason: &'static str = violation.current_context().into();
                metrics::API_KEY_IP_RESTRICTION_EVALUATION.add(
                    1,
                    router_env::metric_attributes!(
                        ("policy_source", policy_source),
                        ("outcome", outcome),
                        ("reason", reason),
                        ("merchant_id", api_key_owner.get_id().clone()),
                    ),
                );
                logger::warn!(
                    merchant_id = ?api_key_owner.get_id(),
                    organization_id = ?api_key_owner.get_org_id(),
                    policy_source,
                    outcome,
                    reason,
                    error = ?violation,
                    "API key request violates the IP restriction"
                );
            }
        }
    }

    fn into_result(self) -> RouterResult<()> {
        match self {
            Self::Allowed | Self::Skipped | Self::WouldBlock(_) => Ok(()),
            Self::Blocked(violation) => Err(violation).switch(),
        }
    }
}

/// The entity whose policy applies. The variant name is the metric's `policy_source`.
#[derive(Clone, Copy, Debug, strum::IntoStaticStr)]
#[strum(serialize_all = "snake_case")]
enum PolicySource {
    Merchant,
    Organization,
}

/// The policy that applies to an API key, and where it was read from.
struct ResolvedPolicy {
    source: PolicySource,
    policy: CustomResult<IpRestriction, Violation>,
}

impl ResolvedPolicy {
    /// Takes the merchant's policy if it has one, otherwise the organization's.
    async fn fetch(state: &SessionState, api_key_owner: &domain::MerchantAccount) -> Self {
        match api_key_owner.ip_restriction.clone() {
            Some(policy) => Self {
                source: PolicySource::Merchant,
                policy: Ok(policy),
            },
            None => Self {
                source: PolicySource::Organization,
                policy: fetch_organization_policy(state, api_key_owner.get_org_id()).await,
            },
        }
    }
}

async fn fetch_organization_policy(
    state: &SessionState,
    organization_id: &id_type::OrganizationId,
) -> CustomResult<IpRestriction, Violation> {
    state
        .accounts_store
        .find_organization_by_org_id(organization_id)
        .await
        .change_context(Violation::OrganizationLookupFailed)?
        .ip_restriction
        .ok_or_else(|| report!(Violation::MissingPolicy))
}

/// Checks that the client IP, read from the configured header, is one of the allowed IPs.
fn verify_client_ip(
    allowed_ips: &[Secret<String, pii::IpAddress>],
    request_headers: &HeaderMap,
    header_name: Option<&str>,
) -> CustomResult<(), Violation> {
    let allowed_ranges = parse_allowed_ips(allowed_ips)?;
    let client_ip = extract_client_ip(request_headers, header_name)?;

    if allowed_ranges.iter().any(|range| range.contains(client_ip)) {
        Ok(())
    } else {
        Err(report!(Violation::IpNotAllowed))
    }
}

/// Parses every entry, so that one invalid entry makes the whole policy invalid.
fn parse_allowed_ips(
    allowed_ips: &[Secret<String, pii::IpAddress>],
) -> CustomResult<Vec<AllowedIpRange>, Violation> {
    allowed_ips
        .iter()
        .enumerate()
        .map(|(index, value)| {
            // The parsing error holds the unmasked entry, so only its position is reported.
            value.peek().parse::<AllowedIpRange>().map_err(|_| {
                report!(Violation::InvalidPolicy).attach_printable(format!(
                    "`allowed_ips[{index}]` is not an IP address or CIDR range"
                ))
            })
        })
        .collect()
}

/// Reads the client IP from the configured header, which the edge proxy must set.
fn extract_client_ip(
    request_headers: &HeaderMap,
    header_name: Option<&str>,
) -> CustomResult<IpAddr, Violation> {
    let header_name = header_name
        .filter(|name| !name.is_empty())
        .ok_or(Violation::MissingHeaderConfig)?;
    let mut values = request_headers.get_all(header_name);
    let value = values.next().ok_or(Violation::MissingHeader)?;
    // A repeated header means something other than the edge proxy set it.
    if values.next().is_some() {
        Err(report!(Violation::InvalidHeader)).attach_printable("Client IP header is repeated")
    } else {
        IpAddr::foreign_try_from(value).change_context(Violation::InvalidHeader)
    }
}
