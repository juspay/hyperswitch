use actix_web::{http::Method, test as actix_test, web, App};

use super::*;

#[test]
fn cached_account_has_no_webhook_url_in_any_mode() {
    let account =
        MerchantConnectorAccountType::CacheVal(api_models::admin::MerchantConnectorDetails {
            connector_account_details: serde_json::json!({}).into(),
            metadata: None,
        });

    for mode in [
        ConnectorWebhookTokenMode::Legacy,
        ConnectorWebhookTokenMode::Migration,
        ConnectorWebhookTokenMode::Enforced,
    ] {
        assert_eq!(account.get_webhook_url("https://example.com", mode), None);
    }
}

#[test]
fn url_generation_respects_rollout_mode_and_available_credentials() {
    let merchant = id_type::MerchantId::wrap("merchant_1".to_string()).unwrap();
    let token = uuid::Uuid::parse_str("12345678-1234-4234-8234-123456789abc").unwrap();
    let base_url = "https://example.com";
    let legacy_id_url = "https://example.com/webhooks/merchant_1/mca_1";
    let legacy_name_url = "https://example.com/webhooks/merchant_1/stripe";
    let token_url =
        "https://example.com/webhooks/stripe/merchant_1/token/12345678-1234-4234-8234-123456789abc/mca_1";

    for (mode, connector_id, token, expected) in [
        (
            ConnectorWebhookTokenMode::Legacy,
            Some("mca_1"),
            Some(token),
            Some(legacy_id_url),
        ),
        (
            ConnectorWebhookTokenMode::Legacy,
            Some("mca_1"),
            None,
            Some(legacy_id_url),
        ),
        (
            ConnectorWebhookTokenMode::Legacy,
            None,
            Some(token),
            Some(legacy_name_url),
        ),
        (
            ConnectorWebhookTokenMode::Legacy,
            None,
            None,
            Some(legacy_name_url),
        ),
        (
            ConnectorWebhookTokenMode::Migration,
            Some("mca_1"),
            Some(token),
            Some(token_url),
        ),
        (
            ConnectorWebhookTokenMode::Migration,
            Some("mca_1"),
            None,
            Some(legacy_id_url),
        ),
        (
            ConnectorWebhookTokenMode::Migration,
            None,
            Some(token),
            Some(legacy_name_url),
        ),
        (
            ConnectorWebhookTokenMode::Migration,
            None,
            None,
            Some(legacy_name_url),
        ),
        (
            ConnectorWebhookTokenMode::Enforced,
            Some("mca_1"),
            Some(token),
            Some(token_url),
        ),
        (
            ConnectorWebhookTokenMode::Enforced,
            Some("mca_1"),
            None,
            None,
        ),
        (ConnectorWebhookTokenMode::Enforced, None, Some(token), None),
        (ConnectorWebhookTokenMode::Enforced, None, None, None),
    ] {
        assert_eq!(
            ConnectorWebhookRoute::url(base_url, "stripe", &merchant, connector_id, token, mode)
                .as_deref(),
            expected,
            "mode: {mode:?}, connector_id: {connector_id:?}, token: {token:?}"
        );
    }
}

#[actix_web::test]
async fn generated_paths_match_registered_routes() {
    let merchant = id_type::MerchantId::wrap("merchant_1".to_string()).unwrap();
    let token = uuid::Uuid::parse_str("12345678-1234-4234-8234-123456789abc").unwrap();
    let app = actix_test::init_service(
        App::new().service(
            web::scope(ConnectorWebhookRoute::SCOPE)
                .service(ConnectorWebhookRoute::resource())
                .service(ConnectorWebhookRoute::legacy_resource()),
        ),
    )
    .await;
    for mode in [
        ConnectorWebhookTokenMode::Legacy,
        ConnectorWebhookTokenMode::Enforced,
    ] {
        let path =
            ConnectorWebhookRoute::url("", "stripe", &merchant, Some("mca_1"), Some(token), mode)
                .unwrap();
        for method in [Method::GET, Method::POST, Method::PUT] {
            let request = actix_test::TestRequest::default()
                .method(method)
                .uri(&path)
                .to_request();
            // The route matches, but the handler has no AppState in this test.
            assert_eq!(actix_test::call_service(&app, request).await.status(), 500);
        }
        let request = actix_test::TestRequest::delete().uri(&path).to_request();
        assert_eq!(actix_test::call_service(&app, request).await.status(), 405);
    }
    let request = actix_test::TestRequest::get()
        .uri("/webhooks/stripe/merchant_1/token/12345678-1234-4234-8234-123456789abc/")
        .to_request();
    assert_eq!(actix_test::call_service(&app, request).await.status(), 404);
}
