//! Types for input that can be anything, such as the metadata a merchant attaches to a payment.
//!
//! They are only for free-form input. A value with a format, such as a phone number or an id,
//! should get a type of its own that accepts nothing else.
//!
//! Free-form input has no format to validate against, so it is protected in two ways:
//!
//! - **On the way in**, deserializing [`UntrustedJson`] or [`UntrustedText`] checks every key and
//!   string for text that is only useful for attacking whatever displays or evaluates it later
//!   (see [`Rule`]).
//! - **Inside the system**, neither type can be printed, formatted or dereferenced. Code has to
//!   call [`IntoUntrustedInner::into_untrusted_inner`] to get at the value, which is easy to find
//!   in review.
//!
//! Use the types only in request bodies. A struct that is also read back from the database keeps
//! its plain fields, so that enforcing a rule never makes a stored record unreadable. Its
//! free-form fields are not checked yet: they need a request struct of their own first.
//!
//! This does not make a value safe to place in a page or a query. Output still has to be escaped
//! and SQL parameters still have to be bound.
//!
//! Until a rule is enforced (see [`enforce_rules`]), breaking it is counted and
//! logged, and the input is accepted.

#![warn(missing_docs, missing_debug_implementations)]

mod consts;
mod encoding;
mod inspection;
mod policy;
mod rules;
#[cfg(test)]
mod tests;

use std::fmt;

use hyperswitch_masking::Secret;
use serde::{de::Error, Deserialize, Deserializer, Serialize};
use serde_json::Value;

use self::policy::{Input, Source};
pub use self::{policy::enforce_rules, rules::Rule};

/// JSON from a request, with any content and shape.
///
/// Every key and string is checked when it is deserialized. It has no `Display` or `Deref`, and
/// its `Debug` output leaves out the value, so it cannot end up in a page, a query or a log
/// without an explicit [`IntoUntrustedInner::into_untrusted_inner`].
#[derive(Clone, PartialEq, Eq)]
pub struct UntrustedJson(Value);

impl UntrustedJson {
    /// Wraps a value without checking it. Only use this for a value that this system wrote
    /// itself, or that was already checked. Anything else has to be deserialized, or go through
    /// [`Self::from_stored`] or [`Self::from_connector`].
    pub fn new_unchecked(value: Value) -> Self {
        Self(value)
    }

    /// Wraps a value read from the database. Broken rules are recorded but never refused, because
    /// a record that cannot be read cannot be captured, refunded or corrected either.
    pub fn from_stored(value: Value) -> Self {
        Input::Json(&value).record(Source::Stored);
        Self(value)
    }

    /// Wraps a value sent by a connector. Broken rules are recorded but never refused, because
    /// losing a webhook or a response is worse than storing its text.
    pub fn from_connector(value: Value) -> Self {
        Input::Json(&value).record(Source::Connector);
        Self(value)
    }
}

impl fmt::Debug for UntrustedJson {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("UntrustedJson(..)")
    }
}

impl Serialize for UntrustedJson {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl hyperswitch_masking::SerializableSecret for UntrustedJson {}

/// Untrusted JSON that is also masked when printed, like `pii::SecretSerdeValue`.
pub type SecretUntrustedJson = Secret<UntrustedJson>;

impl<'de> Deserialize<'de> for UntrustedJson {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Input::Json(&value).check().map_err(D::Error::custom)?;
        Ok(Self(value))
    }
}

/// Text from a request with any content, such as a description or the reason for a refund.
///
/// It is checked and protected in the same way as [`UntrustedJson`]. `T` is the type that the text
/// is stored as, for text that has a length limit of its own.
#[derive(Clone, PartialEq, Eq)]
pub struct UntrustedText<T = String>(T);

impl<T> UntrustedText<T> {
    /// Wraps text without checking it. Only use this for text that this system wrote itself, or
    /// that was already checked. Anything else has to be deserialized, or go through
    /// [`UntrustedText::from_stored`].
    pub fn new_unchecked(text: T) -> Self {
        Self(text)
    }
}

impl UntrustedText {
    /// Wraps text read from the database. Broken rules are recorded but never refused, for the
    /// same reason as in [`UntrustedJson::from_stored`].
    pub fn from_stored(text: String) -> Self {
        Input::Text(&text).record(Source::Stored);
        Self(text)
    }
}

impl<T> fmt::Debug for UntrustedText<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("UntrustedText(..)")
    }
}

impl<T: Serialize> Serialize for UntrustedText<T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de, T: serde::de::DeserializeOwned> Deserialize<'de> for UntrustedText<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Input::Text(&text).check().map_err(D::Error::custom)?;
        // A JSON string, not a plain one: types such as `Description(LengthString)` are newtype
        // structs, and only a JSON deserializer reads a string into one.
        T::deserialize(Value::String(text))
            .map(Self)
            .map_err(D::Error::custom)
    }
}

/// Takes the value out of its untrusted type, through `Option` and `Secret`, to store it or to
/// hand it to code that does not use these types yet. The value is unchanged and still untrusted:
/// it is not escaped.
pub trait IntoUntrustedInner {
    /// The same shape, holding the plain value.
    type Inner;

    /// Take the value out.
    fn into_untrusted_inner(self) -> Self::Inner;
}

impl IntoUntrustedInner for UntrustedJson {
    type Inner = Value;

    fn into_untrusted_inner(self) -> Self::Inner {
        self.0
    }
}

impl<T> IntoUntrustedInner for UntrustedText<T> {
    type Inner = T;

    fn into_untrusted_inner(self) -> Self::Inner {
        self.0
    }
}

impl IntoUntrustedInner for Secret<UntrustedJson> {
    type Inner = Secret<Value>;

    fn into_untrusted_inner(self) -> Self::Inner {
        self.map(UntrustedJson::into_untrusted_inner)
    }
}

impl<T: IntoUntrustedInner> IntoUntrustedInner for Option<T> {
    type Inner = Option<T::Inner>;

    fn into_untrusted_inner(self) -> Self::Inner {
        self.map(T::into_untrusted_inner)
    }
}
