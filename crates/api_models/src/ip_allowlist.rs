//! Requests and responses of the APIs with which internal users manage the IP allowlist of
//! merchant API keys, for any merchant or organization.

use std::collections::BTreeSet;

use common_types::{
    ip_range::AllowedIpRange,
    ip_restriction::{IpRestriction, IpRestrictionStatus},
};
use common_utils::{events::ApiEventMetric, id_type};
use serde::{Deserialize, Serialize};

/// The entity whose policy applies to a merchant's API keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, strum::Display)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum IpAllowlistLevel {
    Merchant,
    Organization,
}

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

/// The IP restriction policies that can apply to a merchant's API keys, after the change if the
/// request made one.
#[derive(Debug, Serialize)]
pub struct MerchantIpAllowlistResponse {
    pub merchant_id: id_type::MerchantId,
    /// The merchant's policy, or `null` if it has none.
    pub merchant_ip_restriction: Option<IpRestriction>,
    pub organization_id: id_type::OrganizationId,
    /// The policy of the merchant's organization, or `null` if it has none.
    pub organization_ip_restriction: Option<IpRestriction>,
    /// The policy that the merchant's API key requests are checked against: the merchant's if it
    /// has one, otherwise the organization's. `null` if neither has one, in which case the
    /// requests are rejected wherever the check is enabled.
    pub effective_level: Option<IpAllowlistLevel>,
}

/// The IP restriction policy of an organization, after the change if the request made one. It
/// applies to the API keys of the organization's merchants that have no policy of their own.
#[derive(Debug, Serialize)]
pub struct OrganizationIpAllowlistResponse {
    pub organization_id: id_type::OrganizationId,
    /// The organization's policy, or `null` if it has none.
    pub ip_restriction: Option<IpRestriction>,
}

impl ApiEventMetric for IpAllowlistUpdateRequest {}
impl ApiEventMetric for MerchantIpAllowlistResponse {}
impl ApiEventMetric for OrganizationIpAllowlistResponse {}
