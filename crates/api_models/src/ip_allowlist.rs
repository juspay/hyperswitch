//! Requests and responses of the APIs with which internal users manage the IP allowlist of
//! merchant API keys, for any merchant or organization.

use std::collections::BTreeSet;

use common_types::{
    ip_range::AllowedIpRange,
    ip_restriction::{IpRestriction, IpRestrictionStatus},
};
use common_utils::{events::ApiEventMetric, id_type, pii};
use hyperswitch_masking::Secret;
use serde::{Deserialize, Serialize};

/// A change to the IP restriction policy. A policy that does not exist yet is created in `shadow`
/// unless `status` is given.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct IpAllowlistUpdateRequest {
    /// The new status, or `null` to keep the current one.
    #[serde(default)]
    pub status: Option<IpRestrictionStatus>,
    /// IP addresses or CIDR ranges to add, none of which may already be in the allowlist. An entry
    /// listed twice (`10.0.0.1` and `10.0.0.1/32` are the same entry) counts once.
    #[serde(default)]
    pub add_ips: BTreeSet<AllowedIpRange>,
    /// IP addresses or CIDR ranges to remove, each of which must be in the allowlist. They are
    /// removed before `add_ips` are added.
    #[serde(default)]
    pub remove_ips: BTreeSet<AllowedIpRange>,
}

/// The IP restriction policy of a merchant or an organization, after the change if the request
/// made one.
#[derive(Debug, Serialize)]
pub struct IpAllowlistResponse {
    pub scope: IpAllowlistScope,
    /// The status of the policy, or `null` if there is no policy.
    pub status: Option<IpRestrictionStatus>,
    pub allowed_ips: Vec<Secret<String, pii::IpAddress>>,
}

impl IpAllowlistResponse {
    pub fn new(scope: IpAllowlistScope, policy: Option<IpRestriction>) -> Self {
        Self {
            scope,
            status: policy.as_ref().map(|policy| policy.status),
            allowed_ips: policy.map(|policy| policy.allowed_ips).unwrap_or_default(),
        }
    }
}

/// The owner of an IP restriction policy. A merchant's API keys are checked against the merchant's
/// policy if it has one, otherwise against its organization's.
#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IpAllowlistScope {
    Merchant {
        merchant_id: id_type::MerchantId,
        organization_id: id_type::OrganizationId,
    },
    Organization {
        organization_id: id_type::OrganizationId,
    },
}

impl ApiEventMetric for IpAllowlistUpdateRequest {}
impl ApiEventMetric for IpAllowlistResponse {}
