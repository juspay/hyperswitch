//! IP addresses and CIDR ranges that requests may come from.

use std::{fmt, net::IpAddr, str::FromStr};

use ip_network::IpNetwork;

/// An allowed source IP or CIDR range.
///
/// Two values are equal when they cover the same range: `10.0.0.1` equals `10.0.0.1/32`. Written
/// in CIDR notation.
#[derive(
    Clone,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    serde_with::DeserializeFromStr,
    serde_with::SerializeDisplay,
)]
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

impl fmt::Display for AllowedIpRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

impl AllowedIpRange {
    /// Whether the source IP belongs to this allowed range.
    ///
    /// An IPv4-mapped IPv6 address (`::ffff:a.b.c.d`) also matches as its IPv4 address.
    pub fn contains(&self, source_ip: IpAddr) -> bool {
        self.0.contains(source_ip) || self.0.contains(source_ip.to_canonical())
    }
}

#[cfg(test)]
mod tests {
    use ip_network::IpNetwork;

    use super::AllowedIpRange;

    #[test]
    fn parses_ip_addresses_and_cidr_ranges() {
        for (value, expected) in [
            ("198.51.100.10", "198.51.100.10/32"),
            (" 198.51.100.10 ", "198.51.100.10/32"),
            ("2001:db8::10", "2001:db8::10/128"),
            ("195.35.90.0/25", "195.35.90.0/25"),
            ("2001:db8::/64", "2001:db8::/64"),
        ] {
            let range = value.parse::<AllowedIpRange>().unwrap();
            assert_eq!(range.0, expected.parse::<IpNetwork>().unwrap());
        }
    }

    #[test]
    fn rejects_invalid_ips_and_cidr_ranges() {
        for value in [
            "invalid",
            "198.51.100.10:46532",
            "198.51.100.10/33",
            "198.51.100.10/24",
            "2001:db8::1/64",
        ] {
            assert!(value.parse::<AllowedIpRange>().is_err(), "accepted {value}");
        }
    }

    #[test]
    fn matches_ipv4_mapped_addresses() {
        let range = "203.0.113.0/24".parse::<AllowedIpRange>().unwrap();
        for (ip, expected) in [
            ("203.0.113.10", true),
            ("::ffff:203.0.113.10", true),
            ("::ffff:198.51.100.10", false),
        ] {
            assert_eq!(range.contains(ip.parse().unwrap()), expected, "{ip}");
        }
    }
}
