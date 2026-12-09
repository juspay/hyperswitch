#![allow(clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeMap;

use external_services::chat_service::{ChatClientConfig, MessageId};
use hyperswitch_interfaces::types::Proxy;

use super::*;

fn alert(title: &str, fields: &[(&str, &str)]) -> AlertNotification {
    AlertNotification {
        title: title.to_owned(),
        fields: fields
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect::<BTreeMap<_, _>>(),
    }
}

#[test]
fn an_alert_renders_as_a_bold_title_and_one_line_per_field() {
    assert_eq!(
        render(&alert(
            " SR drop on stripe ",
            &[("sr", "42%"), ("severity", "critical")]
        )),
        "*SR drop on stripe*\nseverity: critical\nsr: 42%"
    );
}

#[test]
fn an_alert_with_no_fields_renders_as_its_title_alone() {
    assert_eq!(render(&alert("Disk full", &[])), "*Disk full*");
}

fn refusal_for(reason: ChatErrorReason) -> Refusal {
    match classify(&ChatError::Rejected { reason }) {
        Verdict::Refused(refusal) => refusal,
        _ => panic!("a documented refusal should be an outcome, not a failure"),
    }
}

#[test]
fn every_documented_refusal_is_an_outcome() {
    for reason in [
        ChatErrorReason::ChannelNotFound,
        ChatErrorReason::NotInChannel,
        ChatErrorReason::InvalidAuth,
        ChatErrorReason::TokenRevoked,
        ChatErrorReason::MessageTooLong,
        ChatErrorReason::Other("thread_not_found".to_owned()),
    ] {
        let code = refusal_for(reason.clone()).code;
        assert!(
            !code.is_empty() && !code.contains(' '),
            "{reason:?} produced `{code}`, which is not a matchable code"
        );
    }
}

#[test]
fn rate_limiting_carries_the_wait_into_the_outcome() {
    assert_eq!(
        refusal_for(ChatErrorReason::RateLimited {
            retry_after_seconds: Some(30)
        }),
        Refusal {
            code: "rate_limited".to_owned(),
            retry_after_seconds: Some(30),
        }
    );
}

#[test]
fn an_unusable_thread_is_a_refusal() {
    assert!(matches!(
        classify(&ChatError::IncompatibleReplyTarget),
        Verdict::Refused(_)
    ));
}

#[test]
fn the_providers_own_failure_is_not_a_refusal() {
    assert!(matches!(
        classify(&ChatError::Rejected {
            reason: ChatErrorReason::Other(PROVIDER_INTERNAL_ERROR.to_owned()),
        }),
        Verdict::Failed(NotifierError::ProviderUnavailable)
    ));
}

#[test]
fn accepted_content_with_no_id_is_still_a_delivery() {
    for error in [ChatError::MissingMessageId, ChatError::MissingFileId] {
        assert!(matches!(classify(&error), Verdict::DeliveredWithoutId));
    }
}

#[test]
fn only_silence_or_an_unreadable_answer_leaves_delivery_unknown() {
    for error in [
        ChatError::RequestFailed,
        ChatError::HttpStatus { status: 503 },
        ChatError::UnreadableResponse,
    ] {
        assert!(
            matches!(
                classify(&error),
                Verdict::Failed(NotifierError::ProviderUnavailable)
            ),
            "{error:?} should leave delivery unknown"
        );
    }
}

#[actix_web::test]
async fn a_log_client_delivers_and_returns_distinct_references() {
    let client = ChatClientConfig::Log.client(Proxy::default()).unwrap();
    let to = ChatTarget {
        channel: "C1".to_owned(),
        thread: Some(MessageId::ts("1.2")),
    };
    let first = client.notify(&to, &alert("first", &[])).await.unwrap();
    let second = client.notify(&to, &alert("second", &[])).await.unwrap();
    assert!(matches!(first, Outcome::Delivered { reference: Some(_) }));
    assert_ne!(first, second);
}
