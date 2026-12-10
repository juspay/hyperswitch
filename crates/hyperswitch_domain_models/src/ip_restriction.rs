//! Evaluation of [`IpRestriction`] policies for requests authenticated with a merchant API key.
//!
//! The merchant's policy takes priority when `merchant_account.ip_restriction` holds a value;
//! otherwise `organization.ip_restriction` applies. A missing or malformed policy allows no request.
use std::{net::IpAddr, str::FromStr};

pub use common_types::ip_restriction::{IpRestriction, StoredIpRestriction};
use ip_network::IpNetwork;

/// An allowed client IP or CIDR range.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AllowedIpRange(IpNetwork);

impl FromStr for AllowedIpRange {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let value = value.trim();
        value
            .parse::<IpNetwork>()
            .or_else(|_| value.parse::<IpAddr>().map(IpNetwork::from))
            .map(Self)
            .map_err(|error| format!("Invalid allowed IP range '{value}': {error}"))
    }
}

impl AllowedIpRange {
    /// Whether the client IP belongs to this range.
    ///
    /// IPv4-mapped IPv6 addresses (`::ffff:a.b.c.d`) are matched as their IPv4 address.
    pub fn contains(&self, client_ip: IpAddr) -> bool {
        self.0.contains(client_ip.to_canonical())
    }
}

/// Parses every entry of `allowed_ips`, failing on the first invalid one.
pub fn parse_allowed_ips(allowed_ips: &[String]) -> Result<Vec<AllowedIpRange>, String> {
    allowed_ips.iter().map(|value| value.parse()).collect()
}

/// Which entity the effective IP restriction policy came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, strum::IntoStaticStr)]
#[strum(serialize_all = "snake_case")]
pub enum IpRestrictionSource {
    Merchant,
    Organization,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{parse_allowed_ips, AllowedIpRange, IpRestriction, StoredIpRestriction};

    fn policy(value: serde_json::Value) -> IpRestriction {
        serde_json::from_value(value).unwrap()
    }

    fn ips(values: &[&str]) -> Vec<String> {
        values.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn deserializes_stored_policy() {
        let allowed_ips = ips(&["203.0.113.10", "10.0.0.0/24"]);
        for (value, expected) in [
            (
                json!({ "status": "enabled", "allowed_ips": allowed_ips }),
                IpRestriction::Enabled {
                    allowed_ips: allowed_ips.clone(),
                },
            ),
            (
                json!({ "status": "shadow", "allowed_ips": allowed_ips }),
                IpRestriction::Shadow {
                    allowed_ips: allowed_ips.clone(),
                },
            ),
            (
                json!({ "status": "enabled" }),
                IpRestriction::Enabled {
                    allowed_ips: Vec::new(),
                },
            ),
            (json!({ "status": "disabled" }), IpRestriction::Disabled),
        ] {
            assert_eq!(policy(value), expected);
        }
    }

    #[test]
    fn disabled_policy_never_carries_a_list() {
        let disabled = policy(json!({ "status": "disabled", "allowed_ips": ["203.0.113.10"] }));
        assert_eq!(disabled, IpRestriction::Disabled);
        assert_eq!(
            serde_json::to_value(disabled).unwrap(),
            json!({ "status": "disabled" })
        );
    }

    #[test]
    fn malformed_stored_values_load_as_invalid() {
        for value in [
            json!({}),
            json!([]),
            json!("enabled"),
            json!({ "status": "enforce" }),
            json!({ "allowed_ips": ["203.0.113.10"] }),
            json!({ "status": "enabled", "allowed_ips": "203.0.113.10" }),
        ] {
            let stored: StoredIpRestriction = serde_json::from_value(value.clone()).unwrap();
            assert_eq!(stored, StoredIpRestriction::Invalid(value.clone()));
            // Cached copies are stored as JSON and must read back unchanged.
            assert_eq!(serde_json::to_value(&stored).unwrap(), value);
        }
        let value = json!({ "status": "enabled", "allowed_ips": ["203.0.113.10"] });
        assert_eq!(
            serde_json::from_value::<StoredIpRestriction>(value.clone()).unwrap(),
            StoredIpRestriction::Valid(policy(value))
        );
    }

    #[test]
    fn rejects_invalid_entries() {
        for value in [
            "not-an-ip",
            "10.0.0.1/24",
            "198.51.100.10/33",
            "198.51.100.10:443",
        ] {
            assert!(value.parse::<AllowedIpRange>().is_err(), "accepted {value}");
        }
        assert!(parse_allowed_ips(&ips(&["10.0.0.0/24", "bad"])).is_err());
    }

    #[test]
    fn matches_ips_and_ranges() {
        let ranges =
            parse_allowed_ips(&ips(&["203.0.113.10", "10.0.0.0/24", "2001:db8::/32"])).unwrap();
        let allowed = |ip: &str| {
            ranges
                .iter()
                .any(|range| range.contains(ip.parse().unwrap()))
        };
        for ip in [
            "203.0.113.10",
            "10.0.0.255",
            "2001:db8::1",
            "::ffff:203.0.113.10",
        ] {
            assert!(allowed(ip), "rejected {ip}");
        }
        for ip in ["203.0.113.11", "10.0.1.0", "2001:db9::1"] {
            assert!(!allowed(ip), "allowed {ip}");
        }
    }
}
