use diesel_models::observability::alert_manager::blacklist::{
    BlacklistEntryNew, BlacklistUpsertOutcome,
};
use observability::db::blacklist::BlacklistInterface;
use reqwest::Method;
use serde_json::{json, Value};

use crate::common::{json_body, unique_id, TestApp};

fn find_entry(body: &Value, rule_id: &str) -> Option<Value> {
    body["entries"]
        .as_array()?
        .iter()
        .find(|entry| entry["rule_id"] == rule_id)
        .cloned()
}

fn request_body(rule_id: &str) -> Value {
    json!({
        "rule_id": rule_id,
        "merchant_id": "merchant_1",
        "profile_id": "profile_1",
        "reason": "noisy",
        "created_by": "tester",
    })
}

fn new_entry(rule_id: &str) -> BlacklistEntryNew {
    BlacklistEntryNew {
        rule_id: rule_id.to_owned(),
        merchant_id: "merchant_1".to_owned(),
        profile_id: "profile_1".to_owned(),
        reason: "noisy".to_owned(),
        created_by: "tester".to_owned(),
        is_deleted: false,
    }
}

#[actix_web::test]
async fn alert_routes_reject_a_missing_or_wrong_internal_key() {
    let app = TestApp::new().await;
    let response = app
        .client
        .get(app.url("/alerts/blacklist"))
        .send()
        .await
        .unwrap();
    let body = json_body(response, 401).await;
    assert_eq!(body["error"]["code"], "IR_01");

    let response = app
        .client
        .get(app.url("/alerts/blacklist"))
        .header("x-internal-api-key", "wrong")
        .send()
        .await
        .unwrap();
    json_body(response, 401).await;
}

#[actix_web::test]
async fn blacklist_entry_is_listed_after_upsert_and_hidden_after_delete() {
    let app = TestApp::new().await;
    let rule_id = format!("rule-{}", unique_id());
    let response = app
        .internal(Method::POST, "/alerts/blacklist")
        .json(&request_body(&rule_id))
        .send()
        .await
        .unwrap();
    let body = json_body(response, 200).await;
    assert_eq!(body["status"], "SUCCESS");
    assert_eq!(body["rule_id"], rule_id);
    assert_eq!(body["merchant_id"], "merchant_1");

    let listed = app.get_json("/alerts/blacklist").await;
    let entry = find_entry(&listed, &rule_id).expect("entry should be listed after upsert");
    assert_eq!(entry["reason"], "noisy");
    assert!(entry.get("is_deleted").is_none());

    let response = app
        .internal(Method::DELETE, "/alerts/blacklist")
        .json(&json!({
            "rule_id": rule_id,
            "merchant_id": "merchant_1",
            "profile_id": "profile_1",
            "created_by": "tester",
        }))
        .send()
        .await
        .unwrap();
    let body = json_body(response, 200).await;
    assert_eq!(body["status"], "SUCCESS");

    let listed = app.get_json("/alerts/blacklist").await;
    assert!(find_entry(&listed, &rule_id).is_none());
}

#[actix_web::test]
async fn blacklist_upsert_with_blank_rule_id_or_unknown_field_returns_400() {
    let app = TestApp::new().await;
    let mut unknown_field = request_body("rule");
    unknown_field["unexpected"] = json!(true);
    for body in [request_body("  "), unknown_field] {
        let response = app
            .internal(Method::POST, "/alerts/blacklist")
            .json(&body)
            .send()
            .await
            .unwrap();
        let body = json_body(response, 400).await;
        assert_eq!(body["error"]["code"], "IR_04");
    }
}

#[actix_web::test]
async fn blacklist_active_rule_limit_blocks_new_rules_but_not_existing_ones() {
    let app = TestApp::new().await;
    let existing = format!("rule-{}", unique_id());
    let stored = app
        .store
        .upsert_blacklist_entry(new_entry(&existing), 0)
        .await
        .unwrap();
    assert!(matches!(stored, BlacklistUpsertOutcome::Stored(_)));

    // The row above keeps the active count at one or more, whatever else the database holds.
    let blocked = app
        .store
        .upsert_blacklist_entry(new_entry(&format!("rule-{}", unique_id())), 1)
        .await
        .unwrap();
    assert!(matches!(
        blocked,
        BlacklistUpsertOutcome::ActiveRuleLimitReached
    ));

    let updated = app
        .store
        .upsert_blacklist_entry(new_entry(&existing), 1)
        .await
        .unwrap();
    assert!(matches!(updated, BlacklistUpsertOutcome::Stored(_)));

    // Left active, these rows would count against the limit the API enforces.
    app.store
        .delete_blacklist_entry(BlacklistEntryNew {
            is_deleted: true,
            ..new_entry(&existing)
        })
        .await
        .unwrap();
}
