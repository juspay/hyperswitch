//! Validated value types. Constructors reject malformed values, so the ranking code never has to
//! re-check them, and a full card number cannot be stored in any of them (see [`CardBin`]).

use serde::{Deserialize, Serialize};

use crate::error::ValidationError;

/// Connector identifier as used in config and routing (for example `stripe_test`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ConnectorName(String);

impl ConnectorName {
    pub fn new(value: &str) -> Result<Self, ValidationError> {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Err(ValidationError::EmptyConnector);
        }
        Ok(Self(trimmed.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// ISO 4217 currency code, normalised to upper case.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct CurrencyCode(String);

impl CurrencyCode {
    pub fn new(value: &str) -> Result<Self, ValidationError> {
        let trimmed = value.trim();
        if trimmed.len() == 3 && trimmed.chars().all(|c| c.is_ascii_alphabetic()) {
            Ok(Self(trimmed.to_ascii_uppercase()))
        } else {
            Err(ValidationError::InvalidCurrency(value.to_owned()))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Card network (for example `Visa`, `RuPay`). Compared case-insensitively.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct CardNetwork(String);

impl CardNetwork {
    pub fn new(value: &str) -> Result<Self, ValidationError> {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Err(ValidationError::EmptyCardNetwork);
        }
        Ok(Self(trimmed.to_ascii_uppercase()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Bank identification number of the card being paid with: 6 to 8 digits.
///
/// The 8-digit cap is the PII guard: a full card number (12 to 19 digits) cannot be stored here,
/// so it cannot reach the decision trace or the logs built from it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct CardBin(String);

impl CardBin {
    pub fn new(value: &str) -> Result<Self, ValidationError> {
        if is_digits_with_len(value, 6..=8) {
            Ok(Self(value.to_owned()))
        } else {
            // Do not echo the rejected value: it may be a full card number.
            Err(ValidationError::InvalidCardBin(format!(
                "<{} characters>",
                value.chars().count()
            )))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// BIN prefix used in a fee rule: 1 to 8 digits.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct BinPrefix(String);

impl BinPrefix {
    pub fn new(value: &str) -> Result<Self, ValidationError> {
        if is_digits_with_len(value, 1..=8) {
            Ok(Self(value.to_owned()))
        } else {
            Err(ValidationError::InvalidBinPrefix(value.to_owned()))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Number of digits; a longer prefix is a more specific match.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Always false: the constructor rejects empty prefixes.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn matches(&self, bin: &CardBin) -> bool {
        bin.as_str().starts_with(self.as_str())
    }
}

fn is_digits_with_len(value: &str, len: std::ops::RangeInclusive<usize>) -> bool {
    len.contains(&value.len()) && value.chars().all(|c| c.is_ascii_digit())
}

macro_rules! string_conversions {
    ($($ty:ty),+) => {$(
        impl TryFrom<String> for $ty {
            type Error = ValidationError;
            fn try_from(value: String) -> Result<Self, Self::Error> {
                Self::new(&value)
            }
        }

        impl From<$ty> for String {
            fn from(value: $ty) -> Self {
                value.0
            }
        }

        impl std::fmt::Display for $ty {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }
    )+};
}

string_conversions!(ConnectorName, CurrencyCode, CardNetwork, CardBin, BinPrefix);
