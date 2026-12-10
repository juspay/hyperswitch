use serde::{Deserialize, Serialize};

/// Chat channel a notification is posted to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatDestination {
    /// Provider that hosts the channel.
    pub provider: ChatProvider,
    /// Channel id as the provider knows it.
    pub channel: String,
}

/// Chat provider that delivers a notification.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatProvider {
    /// Slack.
    Slack,
    /// Xyne.
    Xyne,
}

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
