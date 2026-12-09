use reqwest::Method;
use serde_json::json;
use wiremock::{
    matchers::{body_json, header, method, path},
    Mock, MockServer, ResponseTemplate,
};

use crate::common::{json_body, TestApp};

const LOG_DESTINATION: &str = "smoke";
const MOCK_DESTINATION: &str = "mock_alerts";
const APP_JWT: &str = "test-jwt";
const CHANNEL: &str = "C0123456789";
const POST_MESSAGE_PATH: &str = "/api/apps/slack/chat.postMessage";

async fn app_with_provider_at(base_url: &str) -> TestApp {
    let chat = serde_json::from_value(json!({
        "destinations": {
            MOCK_DESTINATION: {
                "type": "xyne",
                "base_url": format!("{base_url}/api/apps"),
                "app_jwt": APP_JWT,
                "channel": CHANNEL,
            },
        },
    }))
    .unwrap();
    TestApp::with_config(|conf| conf.chat = chat).await
}

fn request(destination: &str, thread: Option<&str>) -> serde_json::Value {
    let mut chat = json!({ "id": destination });
    if let Some(thread) = thread {
        chat["thread"] = json!(thread);
    }
    json!({
        "destination": { "chat": chat },
        "alert": {
            "title": "SR drop on stripe",
            "fields": { "sr": "42%", "severity": "critical" },
        },
    })
}

async fn notify(app: &TestApp, body: serde_json::Value) -> reqwest::Response {
    app.internal(Method::POST, "/alerts/notify")
        .json(&body)
        .send()
        .await
        .unwrap()
}

#[actix_web::test]
async fn notify_to_log_destination_returns_delivered_with_a_reference() {
    let app = TestApp::new().await;
    let response = notify(&app, request(LOG_DESTINATION, None)).await;
    let body = json_body(response, 200).await;
    assert_eq!(body["status"], "delivered");
    assert!(body["reference"].as_str().is_some_and(|id| !id.is_empty()));
    assert!(body.get("error_code").is_none());
}

#[actix_web::test]
async fn notify_posts_the_rendered_alert_to_the_configured_channel_and_thread() {
    let provider = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(POST_MESSAGE_PATH))
        .and(header(
            "authorization",
            format!("Bearer {APP_JWT}").as_str(),
        ))
        .and(body_json(json!({
            "channel": CHANNEL,
            "text": "*SR drop on stripe*\nseverity: critical\nsr: 42%",
            "thread_ts": "1503435956.000247",
            "mrkdwn": true,
        })))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({ "ok": true, "ts": "1503435999.000111" })),
        )
        .expect(1)
        .mount(&provider)
        .await;
    let app = app_with_provider_at(&provider.uri()).await;
    let response = notify(&app, request(MOCK_DESTINATION, Some("1503435956.000247"))).await;
    let body = json_body(response, 200).await;
    assert_eq!(body["status"], "delivered");
    assert_eq!(body["reference"], "1503435999.000111");
}

#[actix_web::test]
async fn notify_reports_a_provider_refusal_as_a_200_outcome() {
    let provider = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(POST_MESSAGE_PATH))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({ "ok": false, "error": "channel_not_found" })),
        )
        .mount(&provider)
        .await;
    let app = app_with_provider_at(&provider.uri()).await;
    let response = notify(&app, request(MOCK_DESTINATION, None)).await;
    let body = json_body(response, 200).await;
    assert_eq!(body["status"], "refused");
    assert_eq!(body["error_code"], "channel_not_found");
    assert!(body.get("reference").is_none());
}

#[actix_web::test]
async fn notify_reports_a_provider_rate_limit_as_a_200_outcome() {
    let provider = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(POST_MESSAGE_PATH))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "30"))
        .mount(&provider)
        .await;
    let app = app_with_provider_at(&provider.uri()).await;
    let response = notify(&app, request(MOCK_DESTINATION, None)).await;
    let body = json_body(response, 200).await;
    assert_eq!(body["status"], "refused");
    assert_eq!(body["error_code"], "rate_limited");
    assert_eq!(body["retry_after_seconds"], 30);
}

#[actix_web::test]
async fn notify_with_unreachable_provider_returns_500() {
    // A port that nothing listens on.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let unreachable = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let app = app_with_provider_at(&unreachable).await;
    let response = notify(&app, request(MOCK_DESTINATION, None)).await;
    let body = json_body(response, 500).await;
    assert_eq!(body["error"]["code"], "HE_03");
    assert!(!body.to_string().contains(MOCK_DESTINATION));
}

#[actix_web::test]
async fn notify_to_unknown_destination_returns_404_without_echoing_ids() {
    let app = TestApp::new().await;
    let response = notify(&app, request("typo", None)).await;
    let body = json_body(response, 404).await;
    assert_eq!(body["error"]["code"], "IR_02");
    let rendered = body.to_string();
    assert!(!rendered.contains("typo"));
    assert!(!rendered.contains(LOG_DESTINATION));
}

#[actix_web::test]
async fn notify_with_an_unknown_field_or_a_blank_title_returns_400() {
    let app = TestApp::new().await;
    let mut unknown_field = request(LOG_DESTINATION, None);
    unknown_field["alert"]["unexpected"] = json!(true);
    let mut blank_title = request(LOG_DESTINATION, None);
    blank_title["alert"]["title"] = json!("  ");
    for body in [unknown_field, blank_title] {
        let body = json_body(notify(&app, body).await, 400).await;
        assert_eq!(body["error"]["code"], "IR_04");
    }
}

#[actix_web::test]
async fn notify_without_internal_key_returns_401() {
    let app = TestApp::new().await;
    // A known and an unknown destination, so the guard cannot be used to probe ids.
    let known = app
        .client
        .post(app.url("/alerts/notify"))
        .json(&request(LOG_DESTINATION, None))
        .send()
        .await
        .unwrap();
    let unknown = app
        .client
        .post(app.url("/alerts/notify"))
        .header("x-internal-api-key", "wrong")
        .json(&request("typo", None))
        .send()
        .await
        .unwrap();
    json_body(known, 401).await;
    json_body(unknown, 401).await;
}
