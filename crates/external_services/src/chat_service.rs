//! Chat clients for delivering messages and files to chat providers.

/// Log-only client.
pub mod log;
/// Slack client.
pub mod slack;
mod slack_compatible;
/// Xyne client.
pub mod xyne;

use common_utils::errors::CustomResult;
use hyperswitch_interfaces::types::Proxy;
use hyperswitch_masking::{PeekInterface, Secret};

use self::{
    log::LogClient,
    slack::{SlackClient, SlackConfig},
    xyne::{XyneClient, XyneConfig},
};

/// Result of a chat provider operation.
pub type ChatResult<T> = CustomResult<T, ChatError>;

/// A client that delivers messages and files to a chat provider.
#[async_trait::async_trait]
pub trait ChatClient: Send + Sync + std::fmt::Debug {
    /// Posts a message to the target and returns the id the provider assigned to it.
    async fn post_message(&self, to: &ChatTarget, text: Secret<String>) -> ChatResult<MessageId>;

    /// Uploads a file to the target and returns the id the provider assigned to it.
    async fn upload_file(&self, to: &ChatTarget, file: ChatFile) -> ChatResult<FileId>;
}

/// Credentials and settings a chat client is built from.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ChatClientConfig {
    /// Xyne client configuration.
    Xyne(XyneConfig),
    /// Slack client configuration.
    Slack(SlackConfig),
    /// Logs each message without delivering it.
    Log,
}

impl ChatClientConfig {
    /// Builds the client this configuration describes.
    pub fn client(&self, proxy: Proxy) -> ChatResult<Box<dyn ChatClient>> {
        Ok(match self {
            Self::Xyne(config) => Box::new(XyneClient::new(config.clone(), proxy)?),
            Self::Slack(config) => Box::new(SlackClient::new(config.clone(), proxy)?),
            Self::Log => Box::new(LogClient),
        })
    }
}

/// Where a message or file is delivered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatTarget {
    /// Channel to post to.
    pub channel: String,
    /// Message to reply under, when the post belongs to a thread.
    pub thread: Option<MessageId>,
}

/// Identifier of an uploaded file.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FileId {
    /// Provider-assigned file identifier.
    Identifier(String),
}

impl FileId {
    /// Creates a file id from a provider-assigned identifier.
    pub fn identifier(value: impl Into<String>) -> Self {
        Self::Identifier(value.into())
    }

    /// Returns the provider-assigned identifier.
    pub fn as_identifier(&self) -> Option<&str> {
        match self {
            Self::Identifier(value) => Some(value.as_str()),
        }
    }
}

/// A file to upload, with its optional title and comment.
#[derive(Debug, Clone)]
pub struct ChatFile {
    bytes: Secret<Vec<u8>>,
    filename: Secret<String>,
    title: Option<Secret<String>>,
    comment: Option<Secret<String>>,
}

impl ChatFile {
    /// Creates a file upload.
    pub fn new(
        bytes: Vec<u8>,
        filename: impl Into<String>,
        title: Option<String>,
        comment: Option<String>,
    ) -> Self {
        Self {
            bytes: Secret::new(bytes),
            filename: Secret::new(filename.into()),
            title: title.map(Secret::new),
            comment: comment.map(Secret::new),
        }
    }

    fn bytes(&self) -> &[u8] {
        self.bytes.peek()
    }

    fn filename(&self) -> &str {
        self.filename.peek()
    }

    fn title(&self) -> Option<&str> {
        self.title
            .as_ref()
            .map(PeekInterface::peek)
            .map(String::as_str)
    }

    fn comment(&self) -> Option<&str> {
        self.comment
            .as_ref()
            .map(PeekInterface::peek)
            .map(String::as_str)
    }
}

/// Identifier of a posted message.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MessageId {
    /// Slack-style message timestamp.
    Ts(String),
}

impl MessageId {
    /// Creates a message id from a Slack-style timestamp.
    pub fn ts(value: impl Into<String>) -> Self {
        Self::Ts(value.into())
    }

    /// Returns the Slack-style timestamp.
    pub fn as_ts(&self) -> Option<&str> {
        match self {
            Self::Ts(value) => Some(value.as_str()),
        }
    }
}

/// Errors raised by a chat client.
#[derive(Debug, thiserror::Error)]
pub enum ChatError {
    /// The client configuration is not usable.
    #[error("Invalid chat client configuration: {0}")]
    InvalidConfiguration(&'static str),
    /// The request did not reach the provider.
    #[error("Failed to send the request to the chat provider")]
    RequestFailed,
    /// The provider answered with an unexpected HTTP status.
    #[error("Chat provider responded with HTTP status {status}")]
    HttpStatus {
        /// HTTP status the provider returned.
        status: u16,
    },
    /// The provider response could not be interpreted.
    #[error("Could not interpret the chat provider's response")]
    UnreadableResponse,
    /// The provider rejected the message or file.
    #[error("Chat provider rejected the message: {reason}")]
    Rejected {
        /// Reason the provider gave.
        reason: ChatErrorReason,
    },
    /// The provider accepted the message without returning its id.
    #[error("Chat provider accepted the message without returning a message id")]
    MissingMessageId,
    /// The reply target cannot be used on this provider.
    #[error("The message id supplied cannot thread a reply on this chat provider")]
    IncompatibleReplyTarget,
    /// The provider accepted the upload without returning a file id.
    #[error("Chat provider accepted the upload without returning a file id")]
    MissingFileId,
}

/// Why a provider rejected a message or file.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ChatErrorReason {
    /// The channel does not exist.
    #[error("channel not found")]
    ChannelNotFound,
    /// The credential is not a member of the channel.
    #[error("not a member of the channel")]
    NotInChannel,
    /// The credential was rejected.
    #[error("credential rejected")]
    InvalidAuth,
    /// The credential was revoked.
    #[error("credential revoked")]
    TokenRevoked,
    /// The message exceeds the provider limit.
    #[error("message too long")]
    MessageTooLong,
    /// The provider is rate limiting the credential.
    #[error("rate limited{}", retry_after_seconds.map_or_else(String::new, |seconds| format!(", retry after {seconds}s")))]
    RateLimited {
        /// Seconds to wait before retrying, when the provider says.
        retry_after_seconds: Option<u64>,
    },
    /// Any other provider error code.
    #[error("{0}")]
    Other(String),
}

impl ChatErrorReason {
    /// Returns the reason as a stable machine-readable code.
    pub fn code(&self) -> String {
        match self {
            Self::ChannelNotFound => "channel_not_found".to_owned(),
            Self::NotInChannel => "not_in_channel".to_owned(),
            Self::InvalidAuth => "invalid_auth".to_owned(),
            Self::TokenRevoked => "token_revoked".to_owned(),
            Self::MessageTooLong => "msg_too_long".to_owned(),
            Self::RateLimited { .. } => "rate_limited".to_owned(),
            Self::Other(code) => code.clone(),
        }
    }
}

#[cfg(test)]
mod tests;
