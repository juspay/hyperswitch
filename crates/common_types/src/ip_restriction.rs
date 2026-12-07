//! IP restriction policy for requests authenticated with a merchant API key, stored in
//! `merchant_account.ip_restriction` and `organization.ip_restriction`.

#[cfg(feature = "diesel")]
use common_utils::impl_to_sql_from_sql_json;
#[cfg(feature = "diesel")]
use diesel::{sql_types::Jsonb, AsExpression, FromSqlRow};
use serde::{Deserialize, Serialize};

/// IP restriction policy, tagged by its `status`.
///
/// ```json
/// { "status": "enabled", "allowed_ips": ["203.0.113.10", "10.0.0.0/24", "2001:db8::/32"] }
/// { "status": "disabled" }
/// ```
///
/// `allowed_ips` holds client IPs or CIDR ranges, parsed when the policy is evaluated. An absent
/// list is empty, which matches no request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum IpRestriction {
    /// Requests from IPs outside `allowed_ips` are rejected.
    Enabled {
        /// Allowed client IPs or CIDR ranges.
        #[serde(default)]
        allowed_ips: Vec<String>,
    },
    /// Requests from IPs outside `allowed_ips` are logged, but allowed.
    Shadow {
        /// Allowed client IPs or CIDR ranges.
        #[serde(default)]
        allowed_ips: Vec<String>,
    },
    /// The policy is not evaluated. A stored `allowed_ips` is ignored, so that a policy can be
    /// turned off by changing only its status.
    Disabled,
}

/// Value of an `ip_restriction` column.
///
/// Any JSON loads successfully, so a malformed policy cannot break reading the merchant account or
/// organization while the restriction is turned off. It is rejected when the policy is evaluated.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "diesel", derive(AsExpression, FromSqlRow))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[serde(untagged)]
pub enum StoredIpRestriction {
    /// A well-formed policy.
    Valid(IpRestriction),
    /// Anything else, including an empty object or an unknown status.
    Invalid(serde_json::Value),
}

#[cfg(feature = "diesel")]
impl_to_sql_from_sql_json!(StoredIpRestriction);
