#![allow(
    clippy::unwrap_used,
    clippy::unwrap_in_result,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use hyperswitch_interfaces::types::Proxy;
use hyperswitch_masking::Mask as _;
use serde_json::json;
use url::Url;

use super::{types::*, *};
use crate::chat_service::*;

const TEST_MAX_MESSAGE_CHARS: usize = 40_000;

fn read(value: serde_json::Value) -> Result<ChatResult<MessageId>, serde_json::Error> {
    serde_json::from_value::<PostMessageResponse>(value).map(TryInto::try_into)
}

fn reason(code: &str) -> ChatErrorReason {
    serde_json::from_value::<SlackErrorCode>(json!(code))
        .unwrap()
        .into()
}

#[test]
fn ok_false_is_not_a_success() {
    let error = read(json!({"ok": false, "error": "channel_not_found"}))
        .unwrap()
        .unwrap_err();
    assert!(matches!(
        error.current_context(),
        ChatError::Rejected {
            reason: ChatErrorReason::ChannelNotFound
        }
    ));
}

#[test]
fn ok_false_with_a_ts_present_is_still_a_failure() {
    // The shape that catches a status-code-only client out: everything a success has, plus
    // `ok: false`.
    let error = read(json!({"ok": false, "error": "msg_too_long", "ts": "1.2"}))
        .unwrap()
        .unwrap_err();
    assert!(matches!(
        error.current_context(),
        ChatError::Rejected {
            reason: ChatErrorReason::MessageTooLong
        }
    ));
}

#[test]
fn a_body_without_ok_does_not_deserialize() {
    // `ok` is required, so a body carrying a `ts` and nothing else cannot be mistaken for a
    // success.
    assert!(read(json!({"ts": "1503435956.000247"})).is_err());
}

#[test]
fn ok_true_is_a_success() {
    assert_eq!(
        read(json!({"ok": true, "ts": "1503435956.000247"}))
            .unwrap()
            .unwrap(),
        MessageId::ts("1503435956.000247")
    );
}

#[test]
fn a_refusal_naming_no_code_is_still_a_refusal() {
    // Malformed, but unambiguously a refusal — calling it an unreadable response would be a
    // worse lie than naming the code as unspecified.
    let error = read(json!({"ok": false})).unwrap().unwrap_err();
    match error.current_context() {
        ChatError::Rejected { reason } => assert_eq!(
            reason,
            &ChatErrorReason::Other(UNSPECIFIED_ERROR_CODE.to_owned())
        ),
        other => panic!("expected a rejection, got {other:?}"),
    }
}

#[test]
fn ok_true_with_no_id_anywhere_is_reported_rather_than_faked() {
    let error = read(json!({"ok": true})).unwrap().unwrap_err();
    assert!(matches!(
        error.current_context(),
        ChatError::MissingMessageId
    ));
}

#[test]
fn truncate_leaves_short_text_alone() {
    assert_eq!(truncate("hello", 40), "hello");
}

#[test]
fn truncate_marks_what_it_cut_and_respects_the_limit() {
    let truncated = truncate(&"a".repeat(100), 40);
    assert_eq!(truncated.chars().count(), 40);
    assert!(truncated.ends_with(TRUNCATION_MARKER));
}

#[test]
fn truncate_counts_characters_not_bytes() {
    // Byte slicing here would panic mid-codepoint.
    let truncated = truncate(&"🚨".repeat(100), 20);
    assert_eq!(truncated.chars().count(), 20);
}

#[test]
fn truncate_never_exceeds_a_cap_shorter_than_its_own_marker() {
    for max_chars in 1..=TRUNCATION_MARKER.chars().count() {
        let truncated = truncate(&"a".repeat(100), max_chars);
        assert_eq!(
            truncated.chars().count(),
            max_chars,
            "cap of {max_chars} was exceeded"
        );
    }
}

#[test]
fn error_codes_map_onto_neutral_reasons() {
    assert_eq!(
        reason("channel_not_found"),
        ChatErrorReason::ChannelNotFound
    );
    assert_eq!(reason("not_in_channel"), ChatErrorReason::NotInChannel);
    assert_eq!(reason("is_archived"), ChatErrorReason::NotInChannel);
    assert_eq!(reason("invalid_auth"), ChatErrorReason::InvalidAuth);
    assert_eq!(reason("not_authed"), ChatErrorReason::InvalidAuth);
    assert_eq!(reason("token_revoked"), ChatErrorReason::TokenRevoked);
    assert_eq!(reason("account_inactive"), ChatErrorReason::TokenRevoked);
    assert_eq!(reason("msg_too_long"), ChatErrorReason::MessageTooLong);

    for spelling in ["rate_limited", "ratelimited"] {
        assert_eq!(
            reason(spelling),
            ChatErrorReason::RateLimited {
                retry_after_seconds: None
            }
        );
    }

    // Codes the Xyne adapter emits that have no neutral variant yet. They must still arrive
    // with their meaning legible rather than as an empty `Other`.
    for code in ["invalid_arguments", "thread_not_found", "internal_error"] {
        assert_eq!(reason(code), ChatErrorReason::Other(code.to_owned()));
    }

    // A code the provider adds later survives intact rather than being flattened away.
    assert_eq!(
        reason("something_new"),
        ChatErrorReason::Other("something_new".to_owned())
    );
}

fn endpoint(base_url: &str, method_prefix: &'static str, token: &str) -> ChatResult<Endpoint> {
    Endpoint::new(
        Url::parse(base_url).unwrap(),
        method_prefix,
        EndpointHeaders::new(
            vec![(
                http::header::AUTHORIZATION.to_string(),
                format!("Bearer {token}").into_masked(),
            )],
            Vec::new(),
        ),
        DEFAULT_TIMEOUT_SECONDS,
        TEST_MAX_MESSAGE_CHARS,
        Proxy::default(),
    )
}

#[test]
fn an_endpoint_with_a_zero_message_cap_is_rejected_on_the_way_in() {
    assert!(endpoint("https://example.com", "/", "token").is_ok());

    let zero_cap = Endpoint::new(
        Url::parse("https://example.com").unwrap(),
        "/",
        EndpointHeaders::new(Vec::new(), Vec::new()),
        DEFAULT_TIMEOUT_SECONDS,
        0,
        Proxy::default(),
    );
    assert!(zero_cap.is_err());
}

fn target(channel: &str, thread: Option<&str>) -> ChatTarget {
    ChatTarget {
        channel: channel.to_owned(),
        thread: thread.map(MessageId::ts),
    }
}

#[test]
fn a_target_with_a_blank_channel_is_rejected_before_anything_is_sent() {
    let endpoint = endpoint("https://example.com", "/", "token").unwrap();

    let error = endpoint
        .build_payload(&target("  ", None), "hi")
        .unwrap_err();

    assert!(matches!(
        error.current_context(),
        ChatError::InvalidConfiguration(_)
    ));
}

#[test]
fn method_url_namespaces_the_method_and_drops_a_trailing_slash() {
    assert_eq!(
        endpoint("https://spaces.xyne.juspay.net/api/apps/", "/slack/", "jwt")
            .unwrap()
            .method_url(CHAT_POST_MESSAGE),
        "https://spaces.xyne.juspay.net/api/apps/slack/chat.postMessage"
    );
}

#[test]
fn the_derived_debug_does_not_print_the_token() {
    let endpoint = endpoint("https://example.com", "/", "xoxb-super-secret").unwrap();
    assert!(!format!("{endpoint:?}").contains("super-secret"));
}

#[test]
fn the_target_supplies_the_channel_and_the_thread() {
    let endpoint = endpoint("https://example.com", "/", "token").unwrap();

    let payload = endpoint
        .build_payload(&target(" C1 ", Some("1.2")), "hi")
        .unwrap();

    assert_eq!(payload.thread_ts.as_deref(), Some("1.2"));
    assert_eq!(payload.channel, "C1");
}
