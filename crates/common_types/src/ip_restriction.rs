//! IP restriction policy for requests authenticated with a merchant API key, stored in
//! `merchant_account.ip_restriction` and `organization.ip_restriction`.

#[cfg(feature = "diesel")]
use common_utils::impl_to_sql_from_sql_json;
use common_utils::pii;
#[cfg(feature = "diesel")]
use diesel::{sql_types::Jsonb, AsExpression, FromSqlRow};
use hyperswitch_masking::Secret;
use serde::{Deserialize, Serialize};

/// IP restriction policy. The default is a `shadow` policy with no entries.
///
/// ```json
/// { "status": "enabled", "allowed_ips": ["203.0.113.10", "10.0.0.0/24", "2001:db8::/32"] }
/// ```
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "diesel", derive(AsExpression, FromSqlRow))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
pub struct IpRestriction {
    /// Whether the policy is enforced.
    pub status: IpRestrictionStatus,
    /// Allowed client IPs or CIDR ranges. An empty list matches no request.
    #[serde(default)]
    pub allowed_ips: Vec<Secret<String, pii::IpAddress>>,
}

#[cfg(feature = "diesel")]
impl_to_sql_from_sql_json!(IpRestriction);

impl IpRestriction {
    /// Whether requests that violate the policy are rejected.
    pub fn is_enforced(&self) -> bool {
        match self.status {
            IpRestrictionStatus::Enabled => true,
            IpRestrictionStatus::Shadow | IpRestrictionStatus::Disabled => false,
        }
    }
}

/// How an IP restriction policy is applied. The default is `shadow`, so that a new policy only logs
/// requests from other IPs until it is enabled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IpRestrictionStatus {
    /// Requests from other IPs are rejected.
    Enabled,
    /// Requests from other IPs are logged, but allowed.
    #[default]
    Shadow,
    /// The client IP is not checked.
    Disabled,
}
