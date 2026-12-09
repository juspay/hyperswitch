//! Types shared by the observability service and its API models.

use serde::{Deserialize, Serialize};

/// Identifier a chat provider assigned to a posted message.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct MessageId(String);

impl MessageId {
    /// Wraps an id the provider returned.
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Returns the id as the provider knows it.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for MessageId {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        if value.trim().is_empty() {
            return Err("message id must not be blank");
        }
        Ok(Self(value))
    }
}

impl From<MessageId> for String {
    fn from(message_id: MessageId) -> Self {
        message_id.0
    }
}
