use diesel_models::observability::alert_manager::thresholds::{
    ThresholdOverrideNew, ThresholdUpsertOutcome,
};
use observability::db::thresholds::ThresholdsInterface;
use reqwest::Method;
use serde_json::{json, Value};

use crate::common::{json_body, unique_id, TestApp};

fn find_override(body: &Value, name: &str) -> Option<Value> {
    body["overrides"]
        .as_array()?
        .iter()
        .find(|threshold| threshold["name"] == name)
        .cloned()
}

fn new_override(name: &str) -> ThresholdOverrideNew {
    ThresholdOverrideNew {
        name: name.to_owned(),
        product: "payments".to_owned(),
        merchant_id: "merchant_1".to_owned(),
        profile_id: "profile_1".to_owned(),
        min_volume: Some(100.0),
        min_impacted_volume: None,
        tolerance: None,
        diff_threshold: None,
        updated_by: "tester".to_owned(),
        is_deleted: false,
    }
}

#[actix_web::test]
async fn threshold_override_is_listed_after_upsert_and_hidden_after_delete() {
    let app = TestApp::new().await;
    let name = format!("threshold-{}", unique_id());
    let response = app
        .internal(Method::POST, "/alerts/thresholds")
        .json(&json!({
            "name": name,
            "product": "payments",
            "merchant_id": "merchant_1",
            "profile_id": "profile_1",
            "min_volume": 100.0,
            "tolerance": 2.5,
            "updated_by": "tester",
        }))
        .send()
        .await
        .unwrap();
    let body = json_body(response, 200).await;
    assert_eq!(body["threshold"]["name"], name);
    assert_eq!(body["threshold"]["min_volume"], 100.0);
    assert_eq!(body["threshold"]["is_deleted"], false);

    let listed = app.get_json("/alerts/thresholds").await;
    let threshold = find_override(&listed, &name).expect("override should be listed after upsert");
    assert_eq!(threshold["tolerance"], 2.5);
    assert_eq!(threshold["diff_threshold"], Value::Null);

    let response = app
        .internal(Method::DELETE, "/alerts/thresholds")
        .json(&json!({
            "name": name,
            "product": "payments",
            "merchant_id": "merchant_1",
            "profile_id": "profile_1",
            "updated_by": "tester",
        }))
        .send()
        .await
        .unwrap();
    let body = json_body(response, 200).await;
    assert_eq!(body["status"], "deleted");

    let listed = app.get_json("/alerts/thresholds").await;
    assert!(find_override(&listed, &name).is_none());
}

#[actix_web::test]
async fn threshold_upsert_with_blank_name_returns_400() {
    let app = TestApp::new().await;
    let response = app
        .internal(Method::POST, "/alerts/thresholds")
        .json(&json!({
            "name": " ",
            "product": "payments",
            "merchant_id": "merchant_1",
            "updated_by": "tester",
        }))
        .send()
        .await
        .unwrap();
    let body = json_body(response, 400).await;
    assert_eq!(body["error"]["code"], "IR_04");
}

#[actix_web::test]
async fn threshold_active_rule_limit_blocks_new_rules_but_not_existing_ones() {
    let app = TestApp::new().await;
    let existing = format!("threshold-{}", unique_id());
    let stored = app
        .store
        .upsert_threshold_override(new_override(&existing), 0)
        .await
        .unwrap();
    assert!(matches!(stored, ThresholdUpsertOutcome::Stored(_)));

    // The row above keeps the active count at one or more, whatever else the database holds.
    let blocked = app
        .store
        .upsert_threshold_override(new_override(&format!("threshold-{}", unique_id())), 1)
        .await
        .unwrap();
    assert!(matches!(
        blocked,
        ThresholdUpsertOutcome::ActiveRuleLimitReached
    ));

    let updated = app
        .store
        .upsert_threshold_override(new_override(&existing), 1)
        .await
        .unwrap();
    assert!(matches!(updated, ThresholdUpsertOutcome::Stored(_)));

    // Left active, these rows would count against the limit the API enforces.
    app.store
        .delete_threshold_override(ThresholdOverrideNew {
            is_deleted: true,
            ..new_override(&existing)
        })
        .await
        .unwrap();
}
