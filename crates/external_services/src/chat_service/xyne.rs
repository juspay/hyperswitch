use hyperswitch_interfaces::types::Proxy;
use hyperswitch_masking::{Mask as _, Maskable, PeekInterface, Secret};
use serde::Deserialize;
use url::Url;

use super::{
    slack_compatible::{Endpoint, EndpointHeaders, DEFAULT_TIMEOUT_SECONDS},
    ChatClient, ChatContent, ChatError, ChatFile, ChatResult, ChatTarget, FileId, MessageId,
};

const METHOD_PREFIX: &str = "/slack/";

const DEFAULT_BASE_URL: &str = "https://spaces.xyne.juspay.net/api/apps";

fn default_base_url() -> Url {
    #[allow(clippy::expect_used)]
    Url::parse(DEFAULT_BASE_URL).expect("the default base URL is a valid URL")
}

fn default_timeout_seconds() -> u64 {
    DEFAULT_TIMEOUT_SECONDS
}

const DEFAULT_MAX_MESSAGE_CHARS: usize = 10_000;

fn default_max_message_chars() -> usize {
    DEFAULT_MAX_MESSAGE_CHARS
}

/// Xyne client configuration.
#[derive(Debug, Clone, Deserialize)]
pub struct XyneConfig {
    /// Base URL of the provider API.
    #[serde(default = "default_base_url")]
    pub base_url: Url,
    /// App JWT used to authenticate.
    pub app_jwt: Secret<String>,
    /// Request timeout in seconds.
    #[serde(default = "default_timeout_seconds")]
    pub timeout_seconds: u64,
    /// Longest message sent before truncation.
    #[serde(default = "default_max_message_chars")]
    pub max_message_chars: usize,
}

/// Xyne chat client.
#[derive(Debug, Clone)]
pub struct XyneClient {
    endpoint: Endpoint,
}

impl XyneClient {
    /// Creates a client from its configuration.
    pub fn new(config: XyneConfig, proxy: Proxy) -> ChatResult<Self> {
        if config.app_jwt.peek().trim().is_empty() {
            Err(ChatError::InvalidConfiguration("app JWT must not be empty"))?
        }
        let authorization = authorization_headers(&config.app_jwt);
        Ok(Self {
            endpoint: Endpoint::new(
                config.base_url,
                METHOD_PREFIX,
                EndpointHeaders::new(authorization.clone(), authorization),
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
impl ChatClient for XyneClient {
    async fn post_message(&self, to: &ChatTarget, content: ChatContent) -> ChatResult<MessageId> {
        self.endpoint.post_message(to, content).await
    }

    async fn upload_file(&self, to: &ChatTarget, file: ChatFile) -> ChatResult<FileId> {
        self.endpoint.upload_file(to, file).await
    }

    fn reply_link(
        &self,
        _channel: &str,
        _reply: &MessageId,
        _thread: &MessageId,
    ) -> Option<String> {
        None
    }
}
