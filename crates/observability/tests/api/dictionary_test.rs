use reqwest::Method;
use serde_json::{json, Value};

use crate::common::{json_body, unique_id, TestApp};

async fn find_entry(app: &TestApp, name: &str) -> Value {
    app.get_json("/alerts/dictionary").await["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == name)
        .expect("entry should be listed after upsert")
        .clone()
}

#[actix_web::test]
async fn dictionary_entry_is_listed_after_upsert_and_replaced_by_the_next_one() {
    let app = TestApp::new().await;
    let name = format!("dict-{}", unique_id());
    let response = app
        .internal(Method::PUT, "/alerts/dictionary")
        .json(&json!({ "name": name, "key_": "merchant_id", "updated_by": "tester" }))
        .send()
        .await
        .unwrap();
    let body = json_body(response, 200).await;
    assert_eq!(body["ok"], true);
    assert_eq!(body["name"], name);
    assert_eq!(body["key_"], "merchant_id");

    let entry = find_entry(&app, &name).await;
    assert_eq!(entry["product"], "[]");
    assert_eq!(entry["values_"], "[]");
    assert_eq!(entry["metadata"], "{}");

    let response = app
        .internal(Method::PUT, "/alerts/dictionary")
        .json(&json!({
            "name": name,
            "key_": "merchant_id",
            "values_": "[\"m1\"]",
            "updated_by": "tester_2",
        }))
        .send()
        .await
        .unwrap();
    json_body(response, 200).await;

    let entry = find_entry(&app, &name).await;
    assert_eq!(entry["values_"], "[\"m1\"]");
    assert_eq!(entry["updated_by"], "tester_2");
}

#[actix_web::test]
async fn dictionary_upsert_with_blank_key_returns_400() {
    let app = TestApp::new().await;
    let response = app
        .internal(Method::PUT, "/alerts/dictionary")
        .json(&json!({ "name": "dict", "key_": "   ", "updated_by": "tester" }))
        .send()
        .await
        .unwrap();
    let body = json_body(response, 400).await;
    assert_eq!(body["error"]["code"], "IR_04");
}
