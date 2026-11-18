use reqwest::Method;
use serde_json::{json, Value};

use crate::common::{json_body, unique_id, TestApp};

async fn set_toggle(app: &TestApp, rule_id: &str, is_enabled: bool) -> Value {
    let response = app
        .internal(Method::PUT, &format!("/alerts/rule_toggles/{rule_id}"))
        .json(&json!({ "is_enabled": is_enabled, "updated_by": "tester" }))
        .send()
        .await
        .unwrap();
    json_body(response, 200).await
}

async fn find_toggle(app: &TestApp, rule_id: &str) -> Value {
    app.get_json("/alerts/rule_toggles").await["toggles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|toggle| toggle["rule_id"] == rule_id)
        .expect("toggle should be listed after set")
        .clone()
}

#[actix_web::test]
async fn rule_toggle_is_listed_after_set_and_flipped_by_the_next_one() {
    let app = TestApp::new().await;
    let rule_id = format!("rule-{}", unique_id());
    let body = set_toggle(&app, &rule_id, false).await;
    assert_eq!(body["ok"], true);
    assert_eq!(body["id"], rule_id);
    assert_eq!(body["is_enabled"], false);

    let toggle = find_toggle(&app, &rule_id).await;
    assert_eq!(toggle["is_enabled"], false);
    assert_eq!(toggle["updated_by"], "tester");

    set_toggle(&app, &rule_id, true).await;
    assert_eq!(find_toggle(&app, &rule_id).await["is_enabled"], true);
}

#[actix_web::test]
async fn rule_toggle_set_with_blank_updated_by_returns_400() {
    let app = TestApp::new().await;
    let response = app
        .internal(Method::PUT, "/alerts/rule_toggles/some_rule")
        .json(&json!({ "is_enabled": true, "updated_by": "  " }))
        .send()
        .await
        .unwrap();
    let body = json_body(response, 400).await;
    assert_eq!(body["error"]["code"], "IR_04");
}
