//! Small types that carry what has already been checked about a value.
//!
//! Each is built through one fallible constructor and has no public fields, so holding one is
//! proof the check was made. Code that takes these types does not check again.

use std::fmt;

use error_stack::report;
use mongodb::bson::Bson;

use crate::errors::{CustomResult, MongoInterfaceError};

fn is_identifier(value: &str) -> bool {
    let mut characters = value.chars();
    characters
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && characters.all(|character| character.is_ascii_alphanumeric() || character == '_')
}

macro_rules! identifier_type {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        ///
        /// Holds only letters, digits and underscores and is never empty, which also makes it
        /// safe to use as a MongoDB collection or field name: it cannot contain `.` or `$`.
        #[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Deserialize)]
        #[serde(try_from = "String")]
        pub struct $name(String);

        impl $name {
            /// Check a name and wrap it.
            pub fn new(value: impl Into<String>) -> CustomResult<Self, MongoInterfaceError> {
                let value = value.into();
                if is_identifier(&value) {
                    Ok(Self(value))
                } else {
                    Err(report!(MongoInterfaceError::InvalidIdentifier { name: value }))
                }
            }

            /// The name as text.
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl TryFrom<String> for $name {
            type Error = String;

            fn try_from(value: String) -> Result<Self, Self::Error> {
                Self::new(value).map_err(|error| error.current_context().to_string())
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Debug::fmt(&self.0, f)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl From<$name> for String {
            fn from(value: $name) -> Self {
                value.0
            }
        }
    };
}

identifier_type!(TableName, "The name of a table, which is also the name of its collection.");
identifier_type!(ColumnName, "The name of a column, which is also the name of its document field.");
identifier_type!(SchemaName, "The name of a PostgreSQL schema, which selects the MongoDB database.");
identifier_type!(IndexName, "The name of an index, kept from PostgreSQL so the two can be told to be the same one.");

/// A list that always has at least one element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NonEmpty<T> {
    first: T,
    rest: Vec<T>,
}

impl<T> NonEmpty<T> {
    /// `None` when `items` is empty.
    pub fn new(items: Vec<T>) -> Option<Self> {
        let mut items = items.into_iter();
        let first = items.next()?;
        Some(Self {
            first,
            rest: items.collect(),
        })
    }

    /// The first element.
    pub fn first(&self) -> &T {
        &self.first
    }

    /// Every element after the first.
    pub fn rest(&self) -> &[T] {
        &self.rest
    }

    /// All elements in order.
    pub fn iter(&self) -> impl Iterator<Item = &T> {
        std::iter::once(&self.first).chain(self.rest.iter())
    }

    /// Number of elements, at least one.
    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        self.rest.len() + 1
    }

    /// Whether there is exactly one element.
    pub fn is_single(&self) -> bool {
        self.rest.is_empty()
    }
}

/// A value in SQL terms: either NULL or something.
///
/// SQL NULL is not the JSON value `null`. A `jsonb` column can hold JSON `null`, which is
/// `Datum::Value(Bson::Null)`, while a NULL column is `Datum::Null` and is stored as an absent
/// field.
#[derive(Debug, Clone, PartialEq)]
pub enum Datum {
    /// SQL NULL.
    Null,
    /// Any non-NULL value.
    Value(Bson),
}

impl Datum {
    /// The value, or `None` for NULL.
    pub fn into_value(self) -> Option<Bson> {
        match self {
            Self::Null => None,
            Self::Value(value) => Some(value),
        }
    }
}
