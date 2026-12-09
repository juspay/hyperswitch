use std::sync::atomic::{AtomicU64, Ordering};

use hyperswitch_masking::{PeekInterface, Secret};
use router_env::logger;

use super::{ChatClient, ChatFile, ChatResult, ChatTarget, FileId, MessageId};

static LOG_SEQUENCE: AtomicU64 = AtomicU64::new(1);

/// Chat client that logs what it is given and delivers nothing.
#[derive(Debug, Clone, Copy, Default)]
pub struct LogClient;

#[async_trait::async_trait]
impl ChatClient for LogClient {
    async fn post_message(&self, to: &ChatTarget, text: Secret<String>) -> ChatResult<MessageId> {
        let sequence = LOG_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        logger::info!(
            tag = "chat_notify_skipped",
            channel = %to.channel,
            chars = text.peek().chars().count(),
            threaded = to.thread.is_some(),
            "not delivered: this client is configured as `log`"
        );
        Ok(MessageId::ts(format!("log.{sequence:06}")))
    }

    async fn upload_file(&self, to: &ChatTarget, file: ChatFile) -> ChatResult<FileId> {
        let sequence = LOG_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        logger::info!(
            tag = "chat_upload_skipped",
            channel = %to.channel,
            bytes = file.bytes().len(),
            threaded = to.thread.is_some(),
            "not delivered: this client is configured as `log`"
        );
        Ok(FileId::identifier(format!("log-file.{sequence:06}")))
    }
}

#[cfg(test)]
mod tests;
