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
    matchers::{body_bytes, body_json, body_string, header, method, path},
    Mock, MockServer, ResponseTemplate,
};

use super::*;
use crate::chat_service::{slack_compatible::DEFAULT_TIMEOUT_SECONDS, *};

const TOKEN: &str = "test-jwt";
const CHANNEL: &str = "C0123456789";
const METHOD_PATH: &str = "/api/apps/slack/chat.postMessage";

fn client_for(server: &MockServer) -> XyneClient {
    XyneClient::new(
        XyneConfig {
            base_url: Url::parse(&format!("{}/api/apps", server.uri())).unwrap(),
            app_jwt: Secret::new(TOKEN.to_owned()),
            timeout_seconds: DEFAULT_TIMEOUT_SECONDS,
            max_message_chars: DEFAULT_MAX_MESSAGE_CHARS,
        },
        Proxy::default(),
    )
    .unwrap()
}

fn to(thread: Option<&str>) -> ChatTarget {
    ChatTarget {
        channel: CHANNEL.to_owned(),
        thread: thread.map(MessageId::ts),
    }
}

async fn mount(server: &MockServer, status: u16, body: serde_json::Value) {
    Mock::given(method("POST"))
        .and(path(METHOD_PATH))
        .respond_with(ResponseTemplate::new(status).set_body_json(body))
        .mount(server)
        .await;
}

#[tokio::test]
async fn posts_the_documented_body_with_a_bearer_token() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(METHOD_PATH))
        .and(header("authorization", format!("Bearer {TOKEN}").as_str()))
        .and(header("content-type", "application/json"))
        .and(body_json(
            json!({"channel": CHANNEL, "text": "hello", "mrkdwn": true}),
        ))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"ok": true, "ts": "1503435956.000247"})),
        )
        .mount(&server)
        .await;

    let message_id = client_for(&server)
        .post_message(&to(None), Secret::new("hello".to_owned()))
        .await
        .unwrap();

    assert_eq!(message_id, MessageId::ts("1503435956.000247"));
}

#[tokio::test]
async fn a_reply_carries_thread_ts_and_nothing_else_changes() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(METHOD_PATH))
        .and(body_json(
            json!({"channel": CHANNEL, "text": "recovered", "thread_ts": "1503435956.000247", "mrkdwn": true}),
        ))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"ok": true, "ts": "1503435999.000111"})),
        )
        .mount(&server)
        .await;

    let message_id = client_for(&server)
        .post_message(
            &to(Some("1503435956.000247")),
            Secret::new("recovered".to_owned()),
        )
        .await
        .unwrap();

    assert_eq!(message_id, MessageId::ts("1503435999.000111"));
}

#[tokio::test]
async fn uploads_and_threads_a_file_through_the_three_call_flow() {
    let server = MockServer::start().await;
    let upload_url = format!("{}/upload/pending-file", server.uri());

    Mock::given(method("POST"))
        .and(path("/api/apps/slack/files.getUploadURLExternal"))
        .and(header("authorization", format!("Bearer {TOKEN}").as_str()))
        .and(header("content-type", "application/x-www-form-urlencoded"))
        .and(body_string("filename=report.pdf&length=4"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ok": true,
            "upload_url": upload_url,
            "file_id": "pending-file"
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/upload/pending-file"))
        .and(header("authorization", format!("Bearer {TOKEN}").as_str()))
        .and(body_bytes(b"%PDF"))
        .respond_with(ResponseTemplate::new(200).set_body_string("OK"))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/apps/slack/files.completeUploadExternal"))
        .and(body_json(json!({
            "files": [{"id": "pending-file", "title": "Daily report"}],
            "channel_id": CHANNEL,
            "initial_comment": "attached",
            "thread_ts": "1.2"
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ok": true,
            "files": [{"id": "stored-file"}]
        })))
        .mount(&server)
        .await;

    let file_id = client_for(&server)
        .upload_file(
            &to(Some("1.2")),
            ChatFile::new(
                b"%PDF".to_vec(),
                "report.pdf",
                Some("Daily report".to_owned()),
                Some("attached".to_owned()),
            ),
        )
        .await
        .unwrap();

    assert_eq!(file_id, FileId::identifier("stored-file"));
}

#[tokio::test]
async fn xyne_uploads_receive_the_app_credential_even_off_origin() {
    let api = MockServer::start().await;
    let storage = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/apps/slack/files.getUploadURLExternal"))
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
        .and(path("/api/apps/slack/files.completeUploadExternal"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "ok": true,
            "files": [{"id": "stored"}]
        })))
        .mount(&api)
        .await;

    client_for(&api)
        .upload_file(&to(None), ChatFile::new(vec![1], "report.pdf", None, None))
        .await
        .unwrap();

    let requests = storage.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].headers.get("authorization").unwrap(),
        format!("Bearer {TOKEN}").as_str()
    );
}

#[tokio::test]
async fn reads_the_id_off_the_nested_message_when_the_top_level_omits_it() {
    let server = MockServer::start().await;
    mount(
        &server,
        200,
        json!({"ok": true, "message": {"ts": "1503435956.000247"}}),
    )
    .await;

    assert_eq!(
        client_for(&server)
            .post_message(&to(None), Secret::new("hello".to_owned()))
            .await
            .unwrap(),
        MessageId::ts("1503435956.000247")
    );
}

#[tokio::test]
async fn a_non_2xx_status_is_a_failure() {
    let server = MockServer::start().await;
    mount(&server, 502, json!({"detail": "upstream is down"})).await;

    let error = client_for(&server)
        .post_message(&to(None), Secret::new("hello".to_owned()))
        .await
        .unwrap_err();

    assert!(matches!(
        error.current_context(),
        ChatError::HttpStatus { status: 502 }
    ));
}

#[tokio::test]
async fn ok_false_at_http_200_is_a_failure() {
    let server = MockServer::start().await;
    mount(
        &server,
        200,
        json!({"ok": false, "error": "channel_not_found"}),
    )
    .await;

    let error = client_for(&server)
        .post_message(&to(None), Secret::new("hello".to_owned()))
        .await
        .unwrap_err();

    assert!(matches!(
        error.current_context(),
        ChatError::Rejected {
            reason: ChatErrorReason::ChannelNotFound
        }
    ));
}

#[tokio::test]
async fn each_distinguished_error_code_arrives_as_its_own_reason() {
    for (code, expected) in [
        ("not_in_channel", ChatErrorReason::NotInChannel),
        ("invalid_auth", ChatErrorReason::InvalidAuth),
        ("token_revoked", ChatErrorReason::TokenRevoked),
        ("msg_too_long", ChatErrorReason::MessageTooLong),
        (
            "rate_limited",
            ChatErrorReason::RateLimited {
                retry_after_seconds: None,
            },
        ),
    ] {
        let server = MockServer::start().await;
        mount(&server, 200, json!({"ok": false, "error": code})).await;

        let error = client_for(&server)
            .post_message(&to(None), Secret::new("hello".to_owned()))
            .await
            .unwrap_err();

        match error.current_context() {
            ChatError::Rejected { reason } => assert_eq!(reason, &expected, "for code {code}"),
            other => panic!("expected a rejection for {code}, got {other:?}"),
        }
    }
}

#[tokio::test]
async fn a_429_carries_the_retry_after_the_provider_asked_for() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(METHOD_PATH))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("retry-after", "30")
                .set_body_json(json!({"ok": false, "error": "ratelimited"})),
        )
        .mount(&server)
        .await;

    let error = client_for(&server)
        .post_message(&to(None), Secret::new("hello".to_owned()))
        .await
        .unwrap_err();

    assert!(matches!(
        error.current_context(),
        ChatError::Rejected {
            reason: ChatErrorReason::RateLimited {
                retry_after_seconds: Some(30)
            }
        }
    ));
}

#[tokio::test]
async fn a_body_with_no_ok_marker_is_not_read_as_a_success() {
    let server = MockServer::start().await;
    mount(&server, 200, json!({"ts": "1503435956.000247"})).await;

    let error = client_for(&server)
        .post_message(&to(None), Secret::new("hello".to_owned()))
        .await
        .unwrap_err();

    assert!(matches!(
        error.current_context(),
        ChatError::UnreadableResponse
    ));
}

#[tokio::test]
async fn an_accepted_message_with_no_id_is_reported_as_such() {
    let server = MockServer::start().await;
    mount(&server, 200, json!({"ok": true})).await;

    let error = client_for(&server)
        .post_message(&to(None), Secret::new("hello".to_owned()))
        .await
        .unwrap_err();

    assert!(matches!(
        error.current_context(),
        ChatError::MissingMessageId
    ));
}

#[tokio::test]
async fn an_oversized_message_is_cut_down_rather_than_sent_whole() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(METHOD_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"ok": true, "ts": "1.1"})))
        .mount(&server)
        .await;

    let client = XyneClient::new(
        XyneConfig {
            base_url: Url::parse(&format!("{}/api/apps", server.uri())).unwrap(),
            app_jwt: Secret::new(TOKEN.to_owned()),
            timeout_seconds: DEFAULT_TIMEOUT_SECONDS,
            max_message_chars: 50,
        },
        Proxy::default(),
    )
    .unwrap();

    client
        .post_message(&to(None), Secret::new("x".repeat(500)))
        .await
        .unwrap();

    let requests = server.received_requests().await.unwrap();
    let body: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
    let text = body["text"].as_str().unwrap();
    assert_eq!(text.chars().count(), 50);
    assert!(text.ends_with("(truncated)"));
}

#[test]
fn config_defaults_to_production_xyne() {
    let config: XyneConfig = serde_json::from_value(json!({"app_jwt": "jwt"})).unwrap();

    assert_eq!(config.base_url.as_str(), DEFAULT_BASE_URL);
    assert_eq!(config.timeout_seconds, DEFAULT_TIMEOUT_SECONDS);
    // Spelled out rather than compared against the constant: this is a quarter of Slack's
    // limit, and silently inheriting Slack's would mean sending messages Xyne refuses.
    assert_eq!(config.max_message_chars, 10_000);
}
