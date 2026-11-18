use reqwest::Method;
use serde_json::{json, Value};
use time::{macros::format_description, Duration};

use crate::common::{json_body, unique_id, TestApp};

fn timestamp(offset: Duration) -> String {
    (common_utils::date_time::now() + offset)
        .format(format_description!(
            "[year]-[month]-[day]T[hour]:[minute]:[second].000Z"
        ))
        .unwrap()
}

fn event(alert_key: &str, runs: i64) -> Value {
    json!({
        "alert_key": alert_key,
        "detector": "success_rate",
        "merchant_id": "merchant_1",
        "profile_id": "profile_1",
        "state": "firing",
        "first_seen": timestamp(Duration::minutes(-10)),
        "last_seen": timestamp(Duration::ZERO),
        "recovered_at": timestamp(Duration::ZERO),
        "runs": runs,
        "severity": "critical",
        "sr": 42.5,
        "failed": 23,
        "total": 40,
        "connector": "stripe",
        "notified_at": timestamp(Duration::ZERO),
        "ts_slack": "",
        "sent": true,
    })
}

async fn replace_batch(
    app: &TestApp,
    event: Value,
    snapshot_offset: Duration,
    expected_status: u16,
) -> Value {
    let response = app
        .internal(Method::POST, "/alerts/lifecycle_events/batch")
        .json(&json!({
            "events": [event],
            "snapshot_at": timestamp(snapshot_offset),
            "version_bump_seconds": 0,
        }))
        .send()
        .await
        .unwrap();
    json_body(response, expected_status).await
}

async fn find_event(app: &TestApp, query: &str, alert_key: &str) -> Option<Value> {
    let body = app
        .get_json(&format!("/alerts/lifecycle_events{query}"))
        .await;
    assert!(body["server_time"].is_string());
    body["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|event| event["alert_key"] == alert_key)
        .cloned()
}

#[actix_web::test]
async fn lifecycle_batch_is_replaced_only_by_a_newer_snapshot() {
    let app = TestApp::new().await;
    let alert_key = unique_id();
    let body = replace_batch(&app, event(&alert_key, 3), Duration::minutes(-5), 200).await;
    assert_eq!(body["ok"], true);
    assert_eq!(body["persisted"], 1);
    let stored = find_event(&app, "", &alert_key).await.unwrap();
    assert_eq!(stored["runs"], 3);
    assert_eq!(stored["connector"], "stripe");

    replace_batch(&app, event(&alert_key, 9), Duration::minutes(-30), 200).await;
    let stored = find_event(&app, "", &alert_key).await.unwrap();
    assert_eq!(stored["runs"], 3);

    replace_batch(&app, event(&alert_key, 5), Duration::ZERO, 200).await;
    let stored = find_event(&app, "", &alert_key).await.unwrap();
    assert_eq!(stored["runs"], 5);
}

#[actix_web::test]
async fn lifecycle_list_returns_only_the_events_overlapping_the_window() {
    let app = TestApp::new().await;
    let alert_key = unique_id();
    replace_batch(&app, event(&alert_key, 1), Duration::ZERO, 200).await;

    let overlapping = format!(
        "?from={}&to={}",
        timestamp(Duration::hours(-1)),
        timestamp(Duration::hours(1))
    );
    assert!(find_event(&app, &overlapping, &alert_key).await.is_some());

    let after = format!("?from={}", timestamp(Duration::hours(1)));
    assert!(find_event(&app, &after, &alert_key).await.is_none());

    let before = format!("?to={}", timestamp(Duration::hours(-1)));
    assert!(find_event(&app, &before, &alert_key).await.is_none());
}

#[actix_web::test]
async fn lifecycle_batch_with_malformed_alert_key_returns_400() {
    let app = TestApp::new().await;
    let body = replace_batch(&app, event("too-short", 1), Duration::ZERO, 400).await;
    assert_eq!(body["error"]["code"], "IR_04");
}
