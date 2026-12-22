use error_stack::ResultExt;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::chat_service::{ChatAttachment, ChatError, ChatErrorReason, MessageId};

pub const UNSPECIFIED_ERROR_CODE: &str = "unspecified";

#[derive(Debug, Serialize)]
pub struct GetUploadUrlPayload {
    pub filename: String,
    pub length: usize,
}

#[derive(Debug, Deserialize)]
pub struct GetUploadUrlResponse {
    pub ok: bool,
    pub error: Option<SlackErrorCode>,
    pub upload_url: Option<Url>,
    pub file_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct UploadLegResponse {
    pub ok: bool,
    pub error: Option<SlackErrorCode>,
}

#[derive(Debug, Serialize)]
pub struct CompleteUploadPayload {
    pub files: Vec<CompleteUploadFile>,
    pub channel_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub initial_comment: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread_ts: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct CompleteUploadFile {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CompleteUploadResponse {
    pub ok: bool,
    pub error: Option<SlackErrorCode>,
    pub files: Option<Vec<CompletedFile>>,
}

#[derive(Debug, Deserialize)]
pub struct CompletedFile {
    pub id: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct PostMessagePayload {
    pub channel: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread_ts: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ts: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mrkdwn: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attachments: Option<Vec<ChatAttachment>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unfurl_links: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unfurl_media: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct PostMessageResponse {
    pub ok: bool,
    pub error: Option<SlackErrorCode>,
    pub ts: Option<String>,
    pub message: Option<NestedMessage>,
}

#[derive(Debug, Deserialize)]
pub struct NestedMessage {
    pub ts: Option<String>,
}

impl TryFrom<PostMessageResponse> for MessageId {
    type Error = error_stack::Report<ChatError>;

    fn try_from(response: PostMessageResponse) -> Result<Self, Self::Error> {
        if !response.ok {
            // A refusal carrying no code at all is malformed, but it is still unambiguously a
            // refusal — reporting it as an unreadable response would be a worse lie.
            let reason = response.error.map_or_else(
                || ChatErrorReason::Other(UNSPECIFIED_ERROR_CODE.to_owned()),
                ChatErrorReason::from,
            );
            return Err(ChatError::Rejected { reason }.into());
        }
        response
            .ts
            .or_else(|| response.message.and_then(|message| message.ts))
            .filter(|ts| !ts.is_empty())
            .map(Self::ts)
            .ok_or(ChatError::MissingMessageId)
            .attach_printable(
                "the message was accepted; a reply cannot be threaded under it, and retrying \
                 would post a duplicate",
            )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SlackErrorCode {
    ChannelNotFound,
    NotInChannel,
    IsArchived,
    InvalidAuth,
    NotAuthed,
    TokenRevoked,
    AccountInactive,
    MsgTooLong,
    RateLimited,
    #[serde(rename = "ratelimited")]
    RateLimitedCompact,
    InvalidArguments,
    ThreadNotFound,
    InternalError,
    #[serde(untagged)]
    Unrecognised(String),
}

impl From<SlackErrorCode> for ChatErrorReason {
    fn from(code: SlackErrorCode) -> Self {
        match code {
            SlackErrorCode::ChannelNotFound => Self::ChannelNotFound,
            SlackErrorCode::NotInChannel | SlackErrorCode::IsArchived => Self::NotInChannel,
            SlackErrorCode::InvalidAuth | SlackErrorCode::NotAuthed => Self::InvalidAuth,
            SlackErrorCode::TokenRevoked | SlackErrorCode::AccountInactive => Self::TokenRevoked,
            SlackErrorCode::MsgTooLong => Self::MessageTooLong,
            // `Retry-After` rides on a 429, which is handled before a body is ever parsed, so a
            // rate-limit code arriving at HTTP 200 comes without one.
            SlackErrorCode::RateLimited | SlackErrorCode::RateLimitedCompact => Self::RateLimited {
                retry_after_seconds: None,
            },
            // These three have no neutral variant yet, so they ride in `Other` with their code
            // intact.
            SlackErrorCode::InvalidArguments => Self::Other("invalid_arguments".to_owned()),
            SlackErrorCode::ThreadNotFound => Self::Other("thread_not_found".to_owned()),
            SlackErrorCode::InternalError => Self::Other("internal_error".to_owned()),
            SlackErrorCode::Unrecognised(code) => Self::Other(code),
        }
    }
}
