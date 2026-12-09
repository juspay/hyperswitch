#![allow(
    clippy::unwrap_used,
    clippy::unwrap_in_result,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use hyperswitch_masking::Secret;

use super::*;

fn to(thread: Option<&str>) -> ChatTarget {
    ChatTarget {
        channel: "C1".to_owned(),
        thread: thread.map(MessageId::ts),
    }
}

#[tokio::test]
async fn every_message_gets_a_distinct_log_id() {
    let first = LogClient
        .post_message(&to(None), Secret::new("hello".to_owned()))
        .await
        .unwrap();
    let second = LogClient
        .post_message(&to(Some("1.2")), Secret::new("hello".to_owned()))
        .await
        .unwrap();

    assert!(first.as_ts().unwrap().starts_with("log."));
    assert_ne!(first, second);
}

#[tokio::test]
async fn a_file_gets_a_file_id_not_a_message_id() {
    let file_id = LogClient
        .upload_file(&to(None), ChatFile::new(vec![1], "report.pdf", None, None))
        .await
        .unwrap();

    assert!(file_id.as_identifier().unwrap().starts_with("log-file."));
}
