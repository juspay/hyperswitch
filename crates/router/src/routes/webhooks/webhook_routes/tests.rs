use actix_web::{http::Method, test as actix_test, web, App};
use hyperswitch_masking::{ExposeInterface, PeekInterface};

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
    let token = "12345678-1234-4234-8234-123456789abc";
    let base_url = "https://example.com";
    let legacy_id_url = "https://example.com/webhooks/merchant_1/mca_1";
    let token_url =
        "https://example.com/webhooks/token/12345678-1234-4234-8234-123456789abc/stripe/merchant_1/mca_1";

    for (mode, token, expected) in [
        (
            ConnectorWebhookTokenMode::Legacy,
            Some(token),
            Some(legacy_id_url),
        ),
        (ConnectorWebhookTokenMode::Legacy, None, Some(legacy_id_url)),
        (
            ConnectorWebhookTokenMode::Migration,
            Some(token),
            Some(token_url),
        ),
        (
            ConnectorWebhookTokenMode::Migration,
            None,
            Some(legacy_id_url),
        ),
        (
            ConnectorWebhookTokenMode::Enforced,
            Some(token),
            Some(token_url),
        ),
        (ConnectorWebhookTokenMode::Enforced, None, None),
    ] {
        assert_eq!(
            ConnectorWebhookRoute::url(
                base_url,
                "stripe",
                &merchant,
                "mca_1",
                token.map(str::to_string),
                mode
            )
            .as_ref()
            .map(|url| url.peek().as_str()),
            expected,
            "mode: {mode:?}, token: {token:?}"
        );
    }
}

#[actix_web::test]
async fn generated_paths_match_registered_routes() {
    let merchant = id_type::MerchantId::wrap("merchant_1".to_string()).unwrap();
    let token = "12345678-1234-4234-8234-123456789abc";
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
        let path = ConnectorWebhookRoute::url(
            "",
            "stripe",
            &merchant,
            "mca_1",
            Some(token.to_string()),
            mode,
        )
        .unwrap()
        .expose();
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
        .uri("/webhooks/token/12345678-1234-4234-8234-123456789abc/stripe/merchant_1/")
        .to_request();
    assert_eq!(actix_test::call_service(&app, request).await.status(), 404);
}
