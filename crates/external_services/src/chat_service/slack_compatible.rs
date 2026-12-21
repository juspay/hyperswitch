mod types;

use common_utils::request::{Method, RequestBuilder, RequestContent};
use error_stack::{report, ResultExt};
use hyperswitch_interfaces::types::Proxy;
use hyperswitch_masking::{Maskable, PeekInterface};
use router_env::logger;
use url::Url;

use self::types::{
    CompleteUploadFile, CompleteUploadPayload, CompleteUploadResponse, GetUploadUrlPayload,
    GetUploadUrlResponse, PostMessagePayload, PostMessageResponse, SlackErrorCode,
    UploadLegResponse, UNSPECIFIED_ERROR_CODE,
};
use super::{
    ChatContent, ChatError, ChatErrorReason, ChatFile, ChatResult, ChatTarget, FileId, MessageId,
    Placement,
};
use crate::http_client;

const CHAT_POST_MESSAGE: &str = "chat.postMessage";
const CHAT_UPDATE: &str = "chat.update";
const FILES_GET_UPLOAD_URL: &str = "files.getUploadURLExternal";
const FILES_COMPLETE_UPLOAD: &str = "files.completeUploadExternal";

pub const DEFAULT_TIMEOUT_SECONDS: u64 = 30;

const TRUNCATION_MARKER: &str = "\n…(truncated)";

const BODY_SNIPPET_CHARS: usize = 512;

#[derive(Clone, Debug)]
pub struct EndpointHeaders {
    api: Vec<(String, Maskable<String>)>,
    upload: Vec<(String, Maskable<String>)>,
}

impl EndpointHeaders {
    pub fn new(
        api: Vec<(String, Maskable<String>)>,
        upload: Vec<(String, Maskable<String>)>,
    ) -> Self {
        Self { api, upload }
    }
}

#[derive(Clone, Debug)]
pub struct Endpoint {
    base_url: Url,
    method_prefix: &'static str,
    headers: EndpointHeaders,
    timeout_seconds: u64,
    max_message_chars: usize,
    proxy: Proxy,
}

impl Endpoint {
    pub fn new(
        base_url: Url,
        method_prefix: &'static str,
        headers: EndpointHeaders,
        timeout_seconds: u64,
        max_message_chars: usize,
        proxy: Proxy,
    ) -> ChatResult<Self> {
        if max_message_chars == 0 {
            Err(ChatError::InvalidConfiguration(
                "max message length must be greater than zero",
            ))?
        }
        Ok(Self {
            base_url,
            method_prefix,
            headers,
            timeout_seconds,
            max_message_chars,
            proxy,
        })
    }

    fn method_url(&self, method: &str) -> String {
        // `Url::join` resolves relatively and would drop the last path segment of the base.
        format!(
            "{}{}{}",
            self.base_url.as_str().trim_end_matches('/'),
            self.method_prefix,
            method
        )
    }

    pub async fn post_message(
        &self,
        to: &ChatTarget,
        content: ChatContent,
    ) -> ChatResult<MessageId> {
        let payload = self.build_payload(to, content)?;
        let url = self.method_url(message_method(&to.placement));
        // Without this, the only question that matters when no message arrives — did we try, where
        // to, and what came back — has no answer in the logs.
        logger::info!(
            tag = "chat_post_message",
            url = %url,
            channel = %payload.channel,
            threaded = payload.thread_ts.is_some(),
            replaces = payload.ts.is_some(),
            chars = payload.text.chars().count(),
        );
        let body = self
            .send(
                &url,
                RequestContent::Json(Box::new(payload)),
                &mime::APPLICATION_JSON,
                &self.headers.api,
            )
            .await?;
        // The body, not the status code, decides whether this succeeded.
        serde_json::from_str::<PostMessageResponse>(&body)
            .change_context(ChatError::UnreadableResponse)
            .attach_printable_lazy(|| {
                format!(
                    "chat provider returned an unrecognised body: {}",
                    snippet(&body, BODY_SNIPPET_CHARS)
                )
            })?
            .try_into()
    }

    pub async fn upload_file(&self, to: &ChatTarget, file: ChatFile) -> ChatResult<FileId> {
        let channel_id = channel(to)?;
        let thread_ts = upload_thread_ts(&to.placement)?;
        if file.bytes().is_empty() {
            Err(ChatError::InvalidConfiguration("file must not be empty"))?
        }
        if file.filename().trim().is_empty() {
            Err(ChatError::InvalidConfiguration(
                "filename must not be empty",
            ))?
        }
        let prepare_url = self.method_url(FILES_GET_UPLOAD_URL);
        let prepare_body = self
            .send(
                &prepare_url,
                RequestContent::FormUrlEncoded(Box::new(GetUploadUrlPayload {
                    filename: file.filename().to_owned(),
                    length: file.bytes().len(),
                })),
                &mime::APPLICATION_WWW_FORM_URLENCODED,
                &self.headers.api,
            )
            .await?;
        let prepared: GetUploadUrlResponse = serde_json::from_str(&prepare_body)
            .change_context(ChatError::UnreadableResponse)
            .attach_printable("could not read files.getUploadURLExternal response")?;
        reject_if_needed(prepared.ok, prepared.error)?;
        let upload_url = prepared
            .upload_url
            .ok_or(ChatError::UnreadableResponse)
            .attach_printable("files.getUploadURLExternal returned no upload_url")?;
        let pending_file_id = prepared
            .file_id
            .filter(|id| !id.is_empty())
            .ok_or(ChatError::UnreadableResponse)
            .attach_printable("files.getUploadURLExternal returned no file_id")?;
        let upload_body = self
            .send(
                upload_url.as_str(),
                RequestContent::RawBytes(file.bytes().to_vec()),
                &mime::APPLICATION_OCTET_STREAM,
                &self.headers.upload,
            )
            .await?;
        if let Ok(envelope) = serde_json::from_str::<UploadLegResponse>(&upload_body) {
            reject_if_needed(envelope.ok, envelope.error)?;
        }
        let complete_url = self.method_url(FILES_COMPLETE_UPLOAD);
        let complete_body = self
            .send(
                &complete_url,
                RequestContent::Json(Box::new(CompleteUploadPayload {
                    files: vec![CompleteUploadFile {
                        id: pending_file_id,
                        title: file.title().map(str::to_owned),
                    }],
                    channel_id,
                    initial_comment: file.comment().map(str::to_owned),
                    thread_ts,
                })),
                &mime::APPLICATION_JSON,
                &self.headers.api,
            )
            .await?;
        let completed: CompleteUploadResponse = serde_json::from_str(&complete_body)
            .change_context(ChatError::UnreadableResponse)
            .attach_printable("could not read files.completeUploadExternal response")?;
        reject_if_needed(completed.ok, completed.error)?;
        completed
            .files
            .unwrap_or_default()
            .into_iter()
            .find_map(|file| file.id.filter(|id| !id.is_empty()))
            .map(FileId::identifier)
            .ok_or(ChatError::MissingFileId)
            .attach_printable("the upload completed but the response named no resulting file")
    }

    async fn send(
        &self,
        url: &str,
        body: RequestContent,
        content_type: &mime::Mime,
        backend_headers: &[(String, Maskable<String>)],
    ) -> ChatResult<String> {
        let mut headers = backend_headers.to_vec();
        headers.push((
            http::header::CONTENT_TYPE.to_string(),
            content_type.essence_str().to_owned().into(),
        ));
        let request = RequestBuilder::new()
            .method(Method::Post)
            .url(url)
            .attach_default_headers()
            .headers(headers)
            .set_body(body)
            .build();
        let response = http_client::send_request(&self.proxy, request, Some(self.timeout_seconds))
            .await
            .change_context(ChatError::RequestFailed)
            .attach_printable_lazy(|| format!("chat request to {url} was not sent"))?;
        let status = response.status();
        let retry_after_seconds = response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<u64>().ok());
        let body = response
            .text()
            .await
            .change_context(ChatError::UnreadableResponse)?;
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            Err(ChatError::Rejected {
                reason: ChatErrorReason::RateLimited {
                    retry_after_seconds,
                },
            })?
        }
        if !status.is_success() {
            return Err(report!(ChatError::HttpStatus {
                status: status.as_u16(),
            })
            .attach_printable(format!(
                "chat provider body: {}",
                snippet(&body, BODY_SNIPPET_CHARS)
            )));
        }
        Ok(body)
    }

    fn build_payload(
        &self,
        to: &ChatTarget,
        content: ChatContent,
    ) -> ChatResult<PostMessagePayload> {
        let (thread_ts, ts, reply_broadcast) = match &to.placement {
            Placement::New => (None, None, None),
            Placement::InThread(message_id) => (Some(timestamp_of(message_id)?), None, None),
            Placement::InThreadAndChannel(message_id) => {
                (Some(timestamp_of(message_id)?), None, Some(true))
            }
            Placement::Replace(message_id) => (None, Some(timestamp_of(message_id)?), None),
        };
        Ok(PostMessagePayload {
            channel: channel(to)?,
            text: truncate(content.text.peek(), self.max_message_chars),
            thread_ts,
            ts,
            reply_broadcast,
            // Xyne reads the flag as "text only" and drops attachments sent with it, while still
            // answering `ok: true`.
            mrkdwn: content.attachments.is_none().then_some(true),
            attachments: content.attachments,
        })
    }
}

fn message_method(placement: &Placement) -> &'static str {
    match placement {
        Placement::New | Placement::InThread(_) | Placement::InThreadAndChannel(_) => {
            CHAT_POST_MESSAGE
        }
        Placement::Replace(_) => CHAT_UPDATE,
    }
}

fn channel(to: &ChatTarget) -> ChatResult<String> {
    let channel = to.channel.trim();
    if channel.is_empty() {
        Err(ChatError::InvalidConfiguration(
            "a channel id or channel name is required",
        ))?
    }
    Ok(channel.to_owned())
}

fn timestamp_of(message_id: &MessageId) -> ChatResult<String> {
    Ok(message_id
        .as_ts()
        .map(str::to_owned)
        .ok_or(ChatError::IncompatibleReplyTarget)?)
}

fn upload_thread_ts(placement: &Placement) -> ChatResult<Option<String>> {
    match placement {
        Placement::New => Ok(None),
        Placement::InThread(message_id) | Placement::InThreadAndChannel(message_id) => {
            timestamp_of(message_id).map(Some)
        }
        Placement::Replace(_) => Err(report!(ChatError::IncompatibleReplyTarget)
            .attach_printable("a file cannot replace a message")),
    }
}

fn reject_if_needed(ok: bool, error: Option<SlackErrorCode>) -> ChatResult<()> {
    match ok {
        true => Ok(()),
        false => {
            let reason = error.map_or_else(
                || ChatErrorReason::Other(UNSPECIFIED_ERROR_CODE.to_owned()),
                ChatErrorReason::from,
            );
            Err(ChatError::Rejected { reason }.into())
        }
    }
}

fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }

    // The marker is itself subject to the cap.
    let marker: String = TRUNCATION_MARKER.chars().take(max_chars).collect();
    let keep = max_chars.saturating_sub(marker.chars().count());
    let mut truncated: String = text.chars().take(keep).collect();
    truncated.push_str(&marker);
    truncated
}

fn snippet(body: &str, max_chars: usize) -> String {
    body.chars().take(max_chars).collect()
}
