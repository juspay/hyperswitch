pub mod validate;
use std::ops::Deref;

use common_utils::{date_time, errors};
use error_stack::report;
use hyperswitch_masking::{PeekInterface, StrongSecret};
use serde::{de, Deserialize, Serialize};
use time::{Date, Duration, PrimitiveDateTime, Time};

pub use crate::validate::{
    CardBin, CardNumber, CardNumberStrategy, CardNumberValidationErr, NetworkToken,
};

/// The furthest that any timezone is behind UTC (UTC-12). A day ends there 12 hours after it ends in
/// UTC, so a card must stay valid until then to not be rejected early in the cardholder's timezone.
const MAX_OFFSET_BEHIND_UTC: Duration = Duration::hours(12);

#[derive(Serialize)]
pub struct CardSecurityCode(StrongSecret<u16>);

impl TryFrom<u16> for CardSecurityCode {
    type Error = error_stack::Report<errors::ValidationError>;
    fn try_from(csc: u16) -> Result<Self, Self::Error> {
        if (0..=9999).contains(&csc) {
            Ok(Self(StrongSecret::new(csc)))
        } else {
            Err(report!(errors::ValidationError::InvalidValue {
                message: "invalid card security code".to_string()
            }))
        }
    }
}

impl<'de> Deserialize<'de> for CardSecurityCode {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let csc = u16::deserialize(deserializer)?;
        csc.try_into().map_err(de::Error::custom)
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct CardExpirationMonth(StrongSecret<u8>);

impl CardExpirationMonth {
    pub fn two_digits(&self) -> String {
        format!("{:02}", self.peek())
    }
}

impl TryFrom<u8> for CardExpirationMonth {
    type Error = error_stack::Report<errors::ValidationError>;
    fn try_from(month: u8) -> Result<Self, Self::Error> {
        if (1..=12).contains(&month) {
            Ok(Self(StrongSecret::new(month)))
        } else {
            Err(report!(errors::ValidationError::InvalidValue {
                message: "invalid card expiration month".to_string()
            }))
        }
    }
}

impl<'de> Deserialize<'de> for CardExpirationMonth {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let month = u8::deserialize(deserializer)?;
        month.try_into().map_err(de::Error::custom)
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct CardExpirationYear(StrongSecret<u16>);

impl CardExpirationYear {
    pub fn four_digits(&self) -> String {
        self.peek().to_string()
    }

    pub fn two_digits(&self) -> String {
        let year = self.peek() % 100;
        year.to_string()
    }
}

impl CardExpirationYear {
    fn try_from_at(
        year: u16,
        current_datetime_utc: PrimitiveDateTime,
    ) -> Result<Self, error_stack::Report<errors::ValidationError>> {
        // the previous year is still valid while it has not ended in all timezones
        let earliest_local_datetime = current_datetime_utc.saturating_sub(MAX_OFFSET_BEHIND_UTC);
        let curr_year = u16::try_from(earliest_local_datetime.year()).map_err(|_| {
            report!(errors::ValidationError::InvalidValue {
                message: "invalid year".to_string()
            })
        })?;

        if year >= curr_year {
            Ok(Self(StrongSecret::<u16>::new(year)))
        } else {
            Err(report!(errors::ValidationError::InvalidValue {
                message: "invalid card expiration year".to_string()
            }))
        }
    }
}

impl TryFrom<u16> for CardExpirationYear {
    type Error = error_stack::Report<errors::ValidationError>;
    fn try_from(year: u16) -> Result<Self, Self::Error> {
        Self::try_from_at(year, date_time::now())
    }
}

impl<'de> Deserialize<'de> for CardExpirationYear {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let year = u16::deserialize(deserializer)?;
        year.try_into().map_err(de::Error::custom)
    }
}

#[derive(Serialize, Deserialize)]
pub struct CardExpiration {
    pub month: CardExpirationMonth,
    pub year: CardExpirationYear,
}

impl CardExpiration {
    pub fn is_expired(&self) -> Result<bool, error_stack::Report<errors::ValidationError>> {
        self.is_expired_at(date_time::now())
    }

    fn is_expired_at(
        &self,
        current_datetime_utc: PrimitiveDateTime,
    ) -> Result<bool, error_stack::Report<errors::ValidationError>> {
        let expiration_month = time::Month::try_from(*self.month.peek()).map_err(|_| {
            report!(errors::ValidationError::InvalidValue {
                message: "invalid month".to_string()
            })
        })?;

        let expiration_year = *self.year.peek();

        let expiration_day = expiration_month.length(i32::from(expiration_year));

        let expiration_date =
            Date::from_calendar_date(i32::from(expiration_year), expiration_month, expiration_day)
                .map_err(|_| {
                    report!(errors::ValidationError::InvalidValue {
                        message: "error while constructing calendar date".to_string()
                    })
                })?;

        let expiration_time = Time::MIDNIGHT;

        // the card is valid through the end of its last day, in the cardholder's local timezone
        let expiration_datetime_utc = PrimitiveDateTime::new(expiration_date, expiration_time)
            .saturating_add(Duration::days(1))
            .saturating_add(MAX_OFFSET_BEHIND_UTC);

        Ok(current_datetime_utc > expiration_datetime_utc)
    }

    pub fn get_month(&self) -> &CardExpirationMonth {
        &self.month
    }

    pub fn get_year(&self) -> &CardExpirationYear {
        &self.year
    }
}

impl TryFrom<(u8, u16)> for CardExpiration {
    type Error = error_stack::Report<errors::ValidationError>;
    fn try_from(items: (u8, u16)) -> errors::CustomResult<Self, errors::ValidationError> {
        let month = CardExpirationMonth::try_from(items.0)?;
        let year = CardExpirationYear::try_from(items.1)?;
        Ok(Self { month, year })
    }
}

impl Deref for CardSecurityCode {
    type Target = StrongSecret<u16>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Deref for CardExpirationMonth {
    type Target = StrongSecret<u8>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Deref for CardExpirationYear {
    type Target = StrongSecret<u16>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use time::Month;

    use super::*;

    fn utc(year: i32, month: Month, day: u8, hour: u8) -> PrimitiveDateTime {
        PrimitiveDateTime::new(
            Date::from_calendar_date(year, month, day).unwrap(),
            Time::from_hms(hour, 0, 0).unwrap(),
        )
    }

    #[test]
    fn test_card_is_valid_until_expiry_month_ends_in_all_timezones() {
        let card = CardExpiration {
            month: CardExpirationMonth(StrongSecret::new(11)),
            year: CardExpirationYear(StrongSecret::new(2026)),
        };
        let is_expired_at = |current| card.is_expired_at(current).unwrap();

        // 9 PM on November 30 in New York (UTC-5)
        assert!(!is_expired_at(utc(2026, Month::December, 1, 2)));
        // 11 PM on November 30 in UTC-12
        assert!(!is_expired_at(utc(2026, Month::December, 1, 11)));
        // 1 AM on December 1 in UTC-12, so November has ended everywhere
        assert!(is_expired_at(utc(2026, Month::December, 1, 13)));
    }

    #[test]
    fn test_expiration_year_is_valid_until_year_ends_in_all_timezones() {
        let is_valid_at = |current| CardExpirationYear::try_from_at(2026, current).is_ok();

        // 9 PM on December 31 in New York (UTC-5)
        assert!(is_valid_at(utc(2027, Month::January, 1, 2)));
        // 11 PM on December 31 in UTC-12
        assert!(is_valid_at(utc(2027, Month::January, 1, 11)));
        // 1 AM on January 1 in UTC-12, so 2026 has ended everywhere
        assert!(!is_valid_at(utc(2027, Month::January, 1, 13)));
    }
}
