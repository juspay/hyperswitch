//! ISO 8601 timestamps with microseconds, the precision PostgreSQL stores.

use serde::{Deserializer, Serialize, Serializer};
use time::{serde::iso8601, PrimitiveDateTime, UtcOffset};

/// Serializes the timestamp as UTC with six subsecond digits.
pub fn serialize<S>(date_time: &PrimitiveDateTime, serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    format!(
        "{}T{:02}:{:02}:{:02}.{:06}Z",
        date_time.date(),
        date_time.hour(),
        date_time.minute(),
        date_time.second(),
        date_time.microsecond()
    )
    .serialize(serializer)
}

/// Deserializes an ISO 8601 timestamp, keeping its subsecond digits.
pub fn deserialize<'a, D>(deserializer: D) -> Result<PrimitiveDateTime, D::Error>
where
    D: Deserializer<'a>,
{
    iso8601::deserialize(deserializer).map(|offset_date_time| {
        let utc_date_time = offset_date_time.to_offset(UtcOffset::UTC);
        PrimitiveDateTime::new(utc_date_time.date(), utc_date_time.time())
    })
}
