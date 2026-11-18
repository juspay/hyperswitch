use reqwest::Method;
use serde_json::{json, Value};

use crate::common::{json_body, unique_id, TestApp};

async fn patch(app: &TestApp, id: &str, body: Value, expected_status: u16) -> Value {
    let response = app
        .internal(Method::PATCH, &format!("/alerts/metadata/{id}"))
        .json(&body)
        .send()
        .await
        .unwrap();
    json_body(response, expected_status).await
}

#[actix_web::test]
async fn metadata_patch_only_changes_the_fields_it_carries() {
    let app = TestApp::new().await;
    let id = format!("alert-{}", unique_id());
    let body = patch(
        &app,
        &id,
        json!({ "metadata": "{\"team\":\"payments\"}", "updated_by": "tester" }),
        200,
    )
    .await;
    assert_eq!(body["ok"], true);
    assert_eq!(body["id"], id);

    patch(
        &app,
        &id,
        json!({ "snooze": "until-tomorrow", "updated_by": "tester_2" }),
        200,
    )
    .await;

    let listed = app.get_json("/alerts/metadata").await;
    let entry = listed["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"] == id)
        .expect("entry should be listed after patch");
    assert_eq!(entry["metadata"], "{\"team\":\"payments\"}");
    assert_eq!(entry["snooze"], "until-tomorrow");
    assert_eq!(entry["updated_by"], "tester_2");
}

#[actix_web::test]
async fn metadata_patch_with_blank_updated_by_returns_400() {
    let app = TestApp::new().await;
    let body = patch(&app, "some_alert", json!({ "updated_by": "  " }), 400).await;
    assert_eq!(body["error"]["code"], "IR_04");
}
