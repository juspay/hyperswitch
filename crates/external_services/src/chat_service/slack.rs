use hyperswitch_interfaces::types::Proxy;
use hyperswitch_masking::{Mask as _, Maskable, PeekInterface, Secret};
use serde::Deserialize;
use url::Url;

use super::{
    slack_compatible::{Endpoint, EndpointHeaders, DEFAULT_TIMEOUT_SECONDS},
    ChatClient, ChatContent, ChatError, ChatFile, ChatResult, ChatTarget, FileId, MessageId,
};

const METHOD_PREFIX: &str = "/";

const DEFAULT_BASE_URL: &str = "https://slack.com/api";
const MESSAGE_LINK_BASE_URL: &str = "https://slack.com/archives";

fn default_base_url() -> Url {
    #[allow(clippy::expect_used)]
    Url::parse(DEFAULT_BASE_URL).expect("the default base URL is a valid URL")
}

fn default_timeout_seconds() -> u64 {
    DEFAULT_TIMEOUT_SECONDS
}

const DEFAULT_MAX_MESSAGE_CHARS: usize = 40_000;

fn default_max_message_chars() -> usize {
    DEFAULT_MAX_MESSAGE_CHARS
}

/// Slack client configuration.
#[derive(Debug, Clone, Deserialize)]
pub struct SlackConfig {
    /// Base URL of the provider API.
    #[serde(default = "default_base_url")]
    pub base_url: Url,
    /// Bot token used to authenticate.
    pub bot_token: Secret<String>,
    /// Request timeout in seconds.
    #[serde(default = "default_timeout_seconds")]
    pub timeout_seconds: u64,
    /// Longest message sent before truncation.
    #[serde(default = "default_max_message_chars")]
    pub max_message_chars: usize,
}

/// Slack chat client.
#[derive(Debug, Clone)]
pub struct SlackClient {
    endpoint: Endpoint,
}

impl SlackClient {
    /// Creates a client from its configuration.
    pub fn new(config: SlackConfig, proxy: Proxy) -> ChatResult<Self> {
        if config.bot_token.peek().trim().is_empty() {
            Err(ChatError::InvalidConfiguration(
                "bot token must not be empty",
            ))?
        }
        Ok(Self {
            endpoint: Endpoint::new(
                config.base_url,
                METHOD_PREFIX,
                EndpointHeaders::new(authorization_headers(&config.bot_token), Vec::new()),
                config.timeout_seconds,
                config.max_message_chars,
                proxy,
            )?,
        })
    }
}

fn authorization_headers(token: &Secret<String>) -> Vec<(String, Maskable<String>)> {
    vec![(
        http::header::AUTHORIZATION.to_string(),
        format!("Bearer {}", token.peek()).into_masked(),
    )]
}

#[async_trait::async_trait]
impl ChatClient for SlackClient {
    async fn post_message(&self, to: &ChatTarget, content: ChatContent) -> ChatResult<MessageId> {
        self.endpoint.post_message(to, content).await
    }

    async fn upload_file(&self, to: &ChatTarget, file: ChatFile) -> ChatResult<FileId> {
        self.endpoint.upload_file(to, file).await
    }

    fn reply_link(&self, channel: &str, reply: &MessageId, thread: &MessageId) -> Option<String> {
        let reply = reply.as_ts()?.replace('.', "");
        let thread = thread.as_ts()?;
        Some(format!(
            "{MESSAGE_LINK_BASE_URL}/{channel}/p{reply}?thread_ts={thread}&cid={channel}"
        ))
    }
}
