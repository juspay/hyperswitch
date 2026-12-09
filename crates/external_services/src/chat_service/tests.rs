#![allow(
    clippy::unwrap_used,
    clippy::unwrap_in_result,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use hyperswitch_interfaces::types::Proxy;
use serde_json::json;

use super::*;

#[test]
fn the_type_tag_selects_the_client() {
    let slack: ChatClientConfig =
        serde_json::from_value(json!({"type": "slack", "bot_token": "xoxb-x"})).unwrap();
    assert!(matches!(slack, ChatClientConfig::Slack(_)));
    let xyne: ChatClientConfig =
        serde_json::from_value(json!({"type": "xyne", "app_jwt": "jwt"})).unwrap();
    assert!(matches!(xyne, ChatClientConfig::Xyne(_)));
    let log: ChatClientConfig = serde_json::from_value(json!({"type": "log"})).unwrap();
    assert!(matches!(log, ChatClientConfig::Log));
}

#[test]
fn a_client_with_a_blank_credential_cannot_be_built() {
    let slack: ChatClientConfig =
        serde_json::from_value(json!({"type": "slack", "bot_token": " "})).unwrap();
    let error = slack.client(Proxy::default()).unwrap_err();
    assert!(matches!(
        error.current_context(),
        ChatError::InvalidConfiguration(_)
    ));
    assert!(ChatClientConfig::Log.client(Proxy::default()).is_ok());
}

#[test]
fn reason_codes_match_the_providers_spelling() {
    assert_eq!(ChatErrorReason::ChannelNotFound.code(), "channel_not_found");
    assert_eq!(ChatErrorReason::MessageTooLong.code(), "msg_too_long");
    assert_eq!(
        ChatErrorReason::RateLimited {
            retry_after_seconds: Some(3)
        }
        .code(),
        "rate_limited"
    );
    assert_eq!(
        ChatErrorReason::Other("thread_not_found".to_owned()).code(),
        "thread_not_found"
    );
}
