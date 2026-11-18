use reqwest::Method;
use serde_json::json;

use crate::common::{json_body, unique_id, TestApp};

#[actix_web::test]
async fn create_alert_info_returns_the_stored_alert() {
    let app = TestApp::new().await;
    let name = format!("alert-{}", unique_id());
    let response = app
        .internal(Method::POST, "/alerts/alerts_manager/info")
        .json(&json!({ "name": name, "product": "payments", "period": 5 }))
        .send()
        .await
        .unwrap();
    let body = json_body(response, 200).await;
    assert!(body["id"].as_str().unwrap().starts_with("alert_"));
    assert_eq!(body["name"], name);
    assert_eq!(body["period"], 5);
    assert!(body["last_updated_at"].is_string());
}

#[actix_web::test]
async fn create_alert_info_with_negative_period_returns_400() {
    let app = TestApp::new().await;
    let response = app
        .internal(Method::POST, "/alerts/alerts_manager/info")
        .json(&json!({ "name": "alert", "product": "payments", "period": -1 }))
        .send()
        .await
        .unwrap();
    let body = json_body(response, 400).await;
    assert_eq!(body["error"]["code"], "IR_04");
}
