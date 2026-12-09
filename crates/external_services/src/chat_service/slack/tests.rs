#![allow(
    clippy::unwrap_used,
    clippy::unwrap_in_result,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use hyperswitch_interfaces::types::Proxy;
use hyperswitch_masking::Secret;
use serde_json::json;
use url::Url;
use wiremock::{
    matchers::{body_json, body_string, header, method, path},
    Mock, MockServer, ResponseTemplate,
};

use super::*;
use crate::chat_service::{slack_compatible::DEFAULT_TIMEOUT_SECONDS, *};

fn to() -> ChatTarget {
    ChatTarget {
        channel: "C1".to_owned(),
        thread: None,
    }
}

#[tokio::test]
async fn methods_sit_directly_under_the_api_root() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/chat.postMessage"))
        .and(header("authorization", "Bearer xoxb-test"))
        .and(body_json(
            json!({"channel": "C1", "text": "hello", "mrkdwn": true}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"ok": true, "ts": "1.1"})))
        .mount(&server)
        .await;

    let client = SlackClient::new(
        SlackConfig {
            base_url: Url::parse(&server.uri()).unwrap(),
            bot_token: Secret::new("xoxb-test".to_owned()),
            timeout_seconds: DEFAULT_TIMEOUT_SECONDS,
            max_message_chars: DEFAULT_MAX_MESSAGE_CHARS,
        },
        Proxy::default(),
    )
    .unwrap();

    assert_eq!(
        client
            .post_message(&to(), Secret::new("hello".to_owned()))
            .await
            .unwrap(),
        MessageId::ts("1.1")
    );
}

#[tokio::test]
async fn slack_uploads_do_not_send_the_bot_credential_to_storage() {
    let api = MockServer::start().await;
    let storage = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/files.getUploadURLExternal"))
        .and(header("content-type", "application/x-www-form-urlencoded"))
        .and(body_string("filename=report.pdf&length=1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ok": true,
            "upload_url": format!("{}/raw", storage.uri()),
            "file_id": "pending"
        })))
        .mount(&api)
        .await;
    Mock::given(method("POST"))
        .and(path("/raw"))
        .respond_with(ResponseTemplate::new(200).set_body_string("OK"))
        .mount(&storage)
        .await;
    Mock::given(method("POST"))
        .and(path("/files.completeUploadExternal"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ok": true,
            "files": [{"id": "stored"}]
        })))
        .mount(&api)
        .await;

    let client = SlackClient::new(
        SlackConfig {
            base_url: Url::parse(&api.uri()).unwrap(),
            bot_token: Secret::new("xoxb-test".to_owned()),
            timeout_seconds: DEFAULT_TIMEOUT_SECONDS,
            max_message_chars: DEFAULT_MAX_MESSAGE_CHARS,
        },
        Proxy::default(),
    )
    .unwrap();
    client
        .upload_file(&to(), ChatFile::new(vec![1], "report.pdf", None, None))
        .await
        .unwrap();

    let requests = storage.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    assert!(requests[0].headers.get("authorization").is_none());
}

#[test]
fn config_defaults_to_the_public_slack_api() {
    let config: SlackConfig = serde_json::from_value(json!({"bot_token": "xoxb-x"})).unwrap();

    assert_eq!(config.base_url.as_str(), DEFAULT_BASE_URL);
}
