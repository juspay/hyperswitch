#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;

fn body_of(outcome: Outcome) -> serde_json::Value {
    serde_json::to_value(NotifyResponse::from(outcome)).unwrap()
}

#[test]
fn a_delivery_carries_the_reference_and_no_error() {
    let body = body_of(Outcome::Delivered {
        reference: Some("1503435956.000247".to_owned()),
    });
    assert_eq!(body["status"], "delivered");
    assert_eq!(body["reference"], "1503435956.000247");
    assert!(body.get("error_code").is_none());
}

#[test]
fn a_delivery_without_a_reference_is_still_a_delivery() {
    let body = body_of(Outcome::Delivered { reference: None });
    assert_eq!(body["status"], "delivered");
    assert!(body.get("reference").is_none());
}

#[test]
fn a_refusal_carries_the_code_and_no_reference() {
    let body = body_of(Outcome::Refused(Refusal {
        code: "rate_limited".to_owned(),
        retry_after_seconds: Some(30),
    }));
    assert_eq!(body["status"], "refused");
    assert_eq!(body["error_code"], "rate_limited");
    assert_eq!(body["retry_after_seconds"], 30);
    assert!(body.get("reference").is_none());
}
