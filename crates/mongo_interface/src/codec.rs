//! Converts values between PostgreSQL's binary format and BSON.
//!
//! Diesel hands bind parameters over in PostgreSQL's binary format and expects result columns back
//! in the same format. This module is the only place that knows both representations.
//!
//! | PostgreSQL type            | Stored in MongoDB as                        |
//! |----------------------------|---------------------------------------------|
//! | text, varchar              | string                                      |
//! | smallint, integer          | 32-bit integer                              |
//! | bigint                     | 64-bit integer                              |
//! | boolean                    | boolean                                     |
//! | bytea                      | binary                                      |
//! | timestamp                  | 64-bit integer, microseconds since 1970     |
//! | json, jsonb                | native document, array or scalar            |
//! | enum                       | string (the label)                          |
//! | arrays                     | native array of the element representation  |
//!
//! Timestamps are integers because a MongoDB date keeps only milliseconds, and Hyperswitch
//! writes microseconds. An integer keeps them exact and still sorts in time order.
//!
//! One known limit: inside an array, a NULL element and a JSON `null` element are both stored as
//! BSON null and read back as NULL.

use error_stack::{report, ResultExt};
use mongodb::bson::{spec::BinarySubtype, Binary, Bson};

use crate::errors::{CustomResult, MongoInterfaceError};

const BOOL: u32 = 16;
const BYTEA: u32 = 17;
const NAME: u32 = 19;
const INT8: u32 = 20;
const INT2: u32 = 21;
const INT4: u32 = 23;
const TEXT: u32 = 25;
const OID: u32 = 26;
const JSON: u32 = 114;
const JSON_ARRAY: u32 = 199;
const FLOAT4: u32 = 700;
const FLOAT8: u32 = 701;
const BOOL_ARRAY: u32 = 1000;
const INT2_ARRAY: u32 = 1005;
const INT4_ARRAY: u32 = 1007;
const TEXT_ARRAY: u32 = 1009;
const VARCHAR_ARRAY: u32 = 1015;
const INT8_ARRAY: u32 = 1016;
const BPCHAR: u32 = 1042;
const VARCHAR: u32 = 1043;
const TIMESTAMP: u32 = 1114;
const TIMESTAMP_ARRAY: u32 = 1115;
const TIMESTAMPTZ: u32 = 1184;
const JSONB: u32 = 3802;
const JSONB_ARRAY: u32 = 3807;

/// Enum types have no fixed OID in PostgreSQL: each database assigns its own. This layer hands
/// Diesel made-up OIDs from this base upwards, even for the enum and odd for its array type.
const ENUM_BASE: u32 = 1_000_000;

/// Microseconds between the Unix epoch and PostgreSQL's epoch, 2000-01-01.
const POSTGRES_EPOCH_MICROS: i64 = 946_684_800_000_000;

/// The made-up OIDs for an enum type name: `(type, array type)`.
pub fn enum_oids(type_name: &str) -> (u32, u32) {
    // FNV-1a: stable across runs and builds, unlike the standard hasher.
    let hash = type_name.bytes().fold(2_166_136_261_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(16_777_619)
    });
    let scalar = ENUM_BASE + (hash % 400_000_000) * 2;
    (scalar, scalar + 1)
}

/// A PostgreSQL type this layer can convert.
///
/// A type OID is turned into this once, in [`PgType::from_oid`]. Everything after that matches
/// on the enum, so there is no "unknown OID" case left to handle while converting values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PgType {
    /// boolean
    Bool,
    /// smallint
    Int2,
    /// integer
    Int4,
    /// bigint
    Int8,
    /// oid
    Oid,
    /// real
    Float4,
    /// double precision
    Float8,
    /// text, varchar, char, name
    Text,
    /// bytea
    Bytea,
    /// timestamp with or without time zone
    Timestamp,
    /// json
    Json,
    /// jsonb
    Jsonb,
    /// An enum type, with the OID this layer assigned to it.
    Enum {
        /// The made-up OID.
        oid: u32,
    },
    /// An array of the given element type.
    Array(Box<Self>),
}

impl PgType {
    /// Recognise a type OID.
    pub fn from_oid(type_oid: u32) -> CustomResult<Self, MongoInterfaceError> {
        let array = |element: Self| Self::Array(Box::new(element));
        Ok(match type_oid {
            BOOL => Self::Bool,
            INT2 => Self::Int2,
            INT4 => Self::Int4,
            INT8 => Self::Int8,
            OID => Self::Oid,
            FLOAT4 => Self::Float4,
            FLOAT8 => Self::Float8,
            TEXT | VARCHAR | BPCHAR | NAME => Self::Text,
            BYTEA => Self::Bytea,
            TIMESTAMP | TIMESTAMPTZ => Self::Timestamp,
            JSON => Self::Json,
            JSONB => Self::Jsonb,
            BOOL_ARRAY => array(Self::Bool),
            INT2_ARRAY => array(Self::Int2),
            INT4_ARRAY => array(Self::Int4),
            INT8_ARRAY => array(Self::Int8),
            TEXT_ARRAY | VARCHAR_ARRAY => array(Self::Text),
            TIMESTAMP_ARRAY => array(Self::Timestamp),
            JSON_ARRAY => array(Self::Json),
            JSONB_ARRAY => array(Self::Jsonb),
            oid if oid >= ENUM_BASE && oid % 2 == 0 => Self::Enum { oid },
            oid if oid >= ENUM_BASE => array(Self::Enum { oid: oid - 1 }),
            oid => return Err(report!(MongoInterfaceError::UnknownType { oid })),
        })
    }

    /// The OID written into an array header for this element type.
    fn oid(&self) -> u32 {
        match self {
            Self::Bool => BOOL,
            Self::Int2 => INT2,
            Self::Int4 => INT4,
            Self::Int8 => INT8,
            Self::Oid => OID,
            Self::Float4 => FLOAT4,
            Self::Float8 => FLOAT8,
            Self::Text => TEXT,
            Self::Bytea => BYTEA,
            Self::Timestamp => TIMESTAMP,
            Self::Json => JSON,
            Self::Jsonb => JSONB,
            Self::Enum { oid } => *oid,
            Self::Array(element) => element.oid(),
        }
    }

    /// Whether a stored BSON null is a real value for this type (the JSON value `null`).
    fn holds_json(&self) -> bool {
        matches!(self, Self::Json | Self::Jsonb)
    }

    /// Decode one non-NULL value from PostgreSQL's binary format into its stored form.
    pub fn decode(&self, bytes: &[u8]) -> CustomResult<Bson, MongoInterfaceError> {
        let type_oid = self.oid();
        let invalid = || report!(MongoInterfaceError::BindDecodeError { oid: type_oid });
        Ok(match self {
            Self::Bool => Bson::Boolean(bytes.first().is_some_and(|byte| *byte != 0)),
            Self::Int2 => Bson::Int32(i32::from(i16::from_be_bytes(fixed(bytes, type_oid)?))),
            Self::Int4 => Bson::Int32(i32::from_be_bytes(fixed(bytes, type_oid)?)),
            Self::Int8 => Bson::Int64(i64::from_be_bytes(fixed(bytes, type_oid)?)),
            Self::Oid => Bson::Int64(i64::from(u32::from_be_bytes(fixed(bytes, type_oid)?))),
            Self::Float4 => Bson::Double(f64::from(f32::from_be_bytes(fixed(bytes, type_oid)?))),
            Self::Float8 => Bson::Double(f64::from_be_bytes(fixed(bytes, type_oid)?)),
            Self::Text | Self::Enum { .. } => {
                Bson::String(String::from_utf8(bytes.to_vec()).map_err(|_| invalid())?)
            }
            Self::Bytea => Bson::Binary(Binary {
                subtype: BinarySubtype::Generic,
                bytes: bytes.to_vec(),
            }),
            Self::Timestamp => Bson::Int64(
                i64::from_be_bytes(fixed(bytes, type_oid)?)
                    .checked_add(POSTGRES_EPOCH_MICROS)
                    .ok_or_else(invalid)?,
            ),
            Self::Json => json_to_bson(bytes, type_oid)?,
            // jsonb's binary form is a version byte followed by the JSON text.
            Self::Jsonb => json_to_bson(bytes.get(1..).ok_or_else(invalid)?, type_oid)?,
            Self::Array(element) => decode_array(element, bytes)?,
        })
    }

    /// Encode a stored value into PostgreSQL's binary format. `Ok(None)` means SQL NULL.
    ///
    /// An absent field is NULL. A stored BSON null is the JSON value `null` for a json or jsonb
    /// column and NULL for every other type.
    pub fn encode(&self, column: &str, value: Option<&Bson>) -> CustomResult<Option<Vec<u8>>, MongoInterfaceError> {
        let value = match value {
            None | Some(Bson::Undefined) => return Ok(None),
            Some(Bson::Null) if !self.holds_json() => return Ok(None),
            Some(value) => value,
        };
        let invalid = || {
            report!(MongoInterfaceError::ValueEncodeError {
                column: column.to_string(),
                oid: self.oid(),
            })
            .attach_printable(format!("stored value has BSON type {:?}", value.element_type()))
        };
        Ok(Some(match self {
            Self::Bool => vec![u8::from(value.as_bool().ok_or_else(invalid)?)],
            Self::Int2 => i16::try_from(integer(value).ok_or_else(invalid)?)
                .map_err(|_| invalid())?
                .to_be_bytes()
                .to_vec(),
            Self::Int4 => i32::try_from(integer(value).ok_or_else(invalid)?)
                .map_err(|_| invalid())?
                .to_be_bytes()
                .to_vec(),
            Self::Int8 => integer(value).ok_or_else(invalid)?.to_be_bytes().to_vec(),
            Self::Oid => u32::try_from(integer(value).ok_or_else(invalid)?)
                .map_err(|_| invalid())?
                .to_be_bytes()
                .to_vec(),
            Self::Float4 | Self::Float8 => value.as_f64().ok_or_else(invalid)?.to_be_bytes().to_vec(),
            Self::Text | Self::Enum { .. } => value.as_str().ok_or_else(invalid)?.as_bytes().to_vec(),
            Self::Bytea => match value {
                Bson::Binary(binary) => binary.bytes.clone(),
                _ => return Err(invalid()),
            },
            Self::Timestamp => integer(value)
                .and_then(|micros| micros.checked_sub(POSTGRES_EPOCH_MICROS))
                .ok_or_else(invalid)?
                .to_be_bytes()
                .to_vec(),
            Self::Json => bson_to_json_text(value),
            Self::Jsonb => {
                let mut bytes = vec![1];
                bytes.extend(bson_to_json_text(value));
                bytes
            }
            Self::Array(element) => {
                let items = value.as_array().ok_or_else(invalid)?;
                let length = i32::try_from(items.len()).map_err(|_| invalid())?;
                let mut bytes = Vec::new();
                bytes.extend(i32::from(length > 0).to_be_bytes());
                bytes.extend(i32::from(items.iter().any(|item| matches!(item, Bson::Null))).to_be_bytes());
                bytes.extend(element.oid().to_be_bytes());
                if length > 0 {
                    bytes.extend(length.to_be_bytes());
                    bytes.extend(1_i32.to_be_bytes());
                }
                for item in items {
                    // Inside an array a BSON null is always a NULL element.
                    let encoded = match item {
                        Bson::Null => None,
                        item => element.encode(column, Some(item))?,
                    };
                    match encoded {
                        Some(encoded) => {
                            bytes.extend(i32::try_from(encoded.len()).map_err(|_| invalid())?.to_be_bytes());
                            bytes.extend(encoded);
                        }
                        None => bytes.extend((-1_i32).to_be_bytes()),
                    }
                }
                bytes
            }
        }))
    }
}

fn fixed<const N: usize>(bytes: &[u8], type_oid: u32) -> CustomResult<[u8; N], MongoInterfaceError> {
    <[u8; N]>::try_from(bytes).map_err(|_| report!(MongoInterfaceError::BindDecodeError { oid: type_oid }))
}

fn json_to_bson(text: &[u8], type_oid: u32) -> CustomResult<Bson, MongoInterfaceError> {
    let value: serde_json::Value = serde_json::from_slice(text)
        .change_context(MongoInterfaceError::BindDecodeError { oid: type_oid })?;
    Bson::try_from(value).change_context(MongoInterfaceError::BindDecodeError { oid: type_oid })
}

/// PostgreSQL's binary array layout: dimensions, null flag, element type, then for each dimension
/// its length and lower bound, then each element as a length followed by its bytes.
fn decode_array(element: &PgType, bytes: &[u8]) -> CustomResult<Bson, MongoInterfaceError> {
    let type_oid = element.oid();
    let invalid = || report!(MongoInterfaceError::BindDecodeError { oid: type_oid });
    let read_i32 = |at: usize| -> CustomResult<i32, MongoInterfaceError> {
        let end = at.checked_add(4).ok_or_else(invalid)?;
        Ok(i32::from_be_bytes(fixed(bytes.get(at..end).ok_or_else(invalid)?, type_oid)?))
    };
    let dimensions = read_i32(0)?;
    if dimensions == 0 {
        return Ok(Bson::Array(Vec::new()));
    }
    if dimensions != 1 {
        return Err(invalid());
    }
    let length = usize::try_from(read_i32(12)?).map_err(|_| invalid())?;
    let mut at = 20_usize;
    let mut items = Vec::with_capacity(length);
    for _ in 0..length {
        let size = read_i32(at)?;
        at = at.checked_add(4).ok_or_else(invalid)?;
        let Ok(size) = usize::try_from(size) else {
            items.push(Bson::Null);
            continue;
        };
        let end = at.checked_add(size).ok_or_else(invalid)?;
        items.push(element.decode(bytes.get(at..end).ok_or_else(invalid)?)?);
        at = end;
    }
    Ok(Bson::Array(items))
}

fn integer(value: &Bson) -> Option<i64> {
    match value {
        Bson::Int32(number) => Some(i64::from(*number)),
        Bson::Int64(number) => Some(*number),
        // A number that went through JSON or another client may be stored as a double.
        #[allow(clippy::as_conversions)]
        Bson::Double(number) if number.fract() == 0.0 => Some(*number as i64),
        _ => None,
    }
}

fn bson_to_json_text(value: &Bson) -> Vec<u8> {
    value.clone().into_relaxed_extjson().to_string().into_bytes()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn round_trip(pg_type: &PgType, bytes: &[u8]) {
        let stored = pg_type.decode(bytes).unwrap();
        assert_eq!(pg_type.encode("c", Some(&stored)).unwrap().unwrap(), bytes, "{pg_type:?}");
    }

    #[test]
    fn scalars_round_trip() {
        round_trip(&PgType::Bool, &[1]);
        round_trip(&PgType::Int2, &7_i16.to_be_bytes());
        round_trip(&PgType::Int8, &6540_i64.to_be_bytes());
        round_trip(&PgType::from_oid(VARCHAR).unwrap(), b"pay_123");
        round_trip(&PgType::Bytea, &[0, 255, 16]);
        // 2026-12-20 10:11:12.123456, to the microsecond
        round_trip(&PgType::Timestamp, &851_163_072_123_456_i64.to_be_bytes());
        round_trip(&PgType::from_oid(enum_oids("IntentStatus").0).unwrap(), b"succeeded");
    }

    #[test]
    fn enum_oids_map_back_to_enum_types() {
        let (scalar, array) = enum_oids("Currency");
        assert_eq!(PgType::from_oid(scalar).unwrap(), PgType::Enum { oid: scalar });
        assert_eq!(PgType::from_oid(array).unwrap(), PgType::Array(Box::new(PgType::Enum { oid: scalar })));
        assert!(PgType::from_oid(1700).is_err(), "numeric is not supported");
    }

    #[test]
    fn json_null_is_a_value_but_absent_is_null() {
        assert_eq!(PgType::Jsonb.encode("c", Some(&Bson::Null)).unwrap(), Some(b"\x01null".to_vec()));
        assert_eq!(PgType::Jsonb.encode("c", None).unwrap(), None);
        assert_eq!(PgType::Text.encode("c", Some(&Bson::Null)).unwrap(), None);
    }

    #[test]
    fn text_array_round_trips_with_a_null() {
        let array = PgType::Array(Box::new(PgType::Text));
        let stored = Bson::Array(vec![Bson::String("a".into()), Bson::Null, Bson::String("c".into())]);
        let bytes = array.encode("c", Some(&stored)).unwrap().unwrap();
        assert_eq!(array.decode(&bytes).unwrap(), stored);
    }
}
