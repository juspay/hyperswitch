//! Incoming webhook route definitions and URL construction.

use actix_web::{web, Resource};
use common_utils::id_type;
use hyperswitch_domain_models::merchant_connector_account::MerchantConnectorAccount;
use hyperswitch_interfaces::configs::MerchantConnectorAccountType;

use crate::core::configs::connector_webhook_token::ConnectorWebhookTokenMode;

pub struct ConnectorWebhookRoute;

impl ConnectorWebhookRoute {
    pub const SCOPE: &'static str = "/webhooks";
    const CONNECTOR_NAME: &'static str = "{connector_name}";
    const MERCHANT_ID: &'static str = "{merchant_id}";
    const TOKEN: &'static str = "{token}";
    const CONNECTOR_ID: &'static str = "{connector_id}";
    const CONNECTOR_ID_OR_NAME: &'static str = "{connector_id_or_name}";

    fn token_path(connector: &str, merchant: &str, token: &str, connector_id: &str) -> String {
        format!("/{connector}/{merchant}/token/{token}/{connector_id}")
    }

    fn legacy_path(merchant: &str, connector_id_or_name: &str) -> String {
        format!("/{merchant}/{connector_id_or_name}")
    }

    pub fn resource() -> Resource {
        web::resource(Self::token_path(
            Self::CONNECTOR_NAME,
            Self::MERCHANT_ID,
            Self::TOKEN,
            Self::CONNECTOR_ID,
        ))
        .name("connector_webhook")
        .route(web::post().to(super::receive_incoming_webhook_with_token_by_connector_id))
        .route(web::get().to(super::receive_incoming_webhook_with_token_by_connector_id))
        .route(web::put().to(super::receive_incoming_webhook_with_token_by_connector_id))
    }

    pub fn legacy_resource() -> Resource {
        web::resource(Self::legacy_path(
            Self::MERCHANT_ID,
            Self::CONNECTOR_ID_OR_NAME,
        ))
        .name("connector_webhook_legacy")
        .route(web::post().to(super::receive_incoming_webhook))
        .route(web::get().to(super::receive_incoming_webhook))
        .route(web::put().to(super::receive_incoming_webhook))
    }

    fn url(
        base_url: &str,
        connector_name: &str,
        merchant_id: &id_type::MerchantId,
        connector_id: Option<&str>,
        token: Option<uuid::Uuid>,
        mode: ConnectorWebhookTokenMode,
    ) -> Option<String> {
        let path = match (mode, token, connector_id) {
            (
                ConnectorWebhookTokenMode::Migration | ConnectorWebhookTokenMode::Enforced,
                Some(token),
                Some(connector_id),
            ) => Self::token_path(
                connector_name,
                merchant_id.get_string_repr(),
                &token.to_string(),
                connector_id,
            ),
            (ConnectorWebhookTokenMode::Enforced, _, _) => return None,
            _ => Self::legacy_path(
                merchant_id.get_string_repr(),
                connector_id.unwrap_or(connector_name),
            ),
        };
        Some(format!("{base_url}{}{path}", Self::SCOPE))
    }
}

pub trait MerchantConnectorWebhookUrl {
    fn get_webhook_url(&self, base_url: &str, mode: ConnectorWebhookTokenMode) -> Option<String>;
}

impl MerchantConnectorWebhookUrl for MerchantConnectorAccount {
    fn get_webhook_url(&self, base_url: &str, mode: ConnectorWebhookTokenMode) -> Option<String> {
        ConnectorWebhookRoute::url(
            base_url,
            &self.connector_name,
            &self.merchant_id,
            Some(self.get_id().get_string_repr()),
            self.get_webhook_token(),
            mode,
        )
    }
}

impl MerchantConnectorWebhookUrl for MerchantConnectorAccountType {
    fn get_webhook_url(&self, base_url: &str, mode: ConnectorWebhookTokenMode) -> Option<String> {
        match self {
            Self::DbVal(account) => account.get_webhook_url(base_url, mode),
            Self::CacheVal(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use actix_web::{http::Method, test, web, App};

    use super::*;

    #[actix_web::test]
    async fn cached_account_has_no_webhook_url_in_any_mode() {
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

    #[actix_web::test]
    async fn generated_urls_match_registered_routes() {
        let merchant = id_type::MerchantId::wrap("merchant_1".to_string()).unwrap();
        let token = uuid::Uuid::parse_str("12345678-1234-4234-8234-123456789abc").unwrap();
        let token_url = ConnectorWebhookRoute::url(
            "",
            "stripe",
            &merchant,
            Some("mca_1"),
            Some(token),
            ConnectorWebhookTokenMode::Enforced,
        )
        .unwrap();
        let legacy_url = ConnectorWebhookRoute::url(
            "",
            "stripe",
            &merchant,
            Some("mca_1"),
            Some(token),
            ConnectorWebhookTokenMode::Legacy,
        )
        .unwrap();
        assert_eq!(
            token_url,
            "/webhooks/stripe/merchant_1/token/12345678-1234-4234-8234-123456789abc/mca_1"
        );
        assert_eq!(legacy_url, "/webhooks/merchant_1/mca_1");
        assert_eq!(
            Some(token_url.clone()),
            ConnectorWebhookRoute::url(
                "",
                "stripe",
                &merchant,
                Some("mca_1"),
                Some(token),
                ConnectorWebhookTokenMode::Enforced
            )
        );

        let app = test::init_service(
            App::new().service(
                web::scope(ConnectorWebhookRoute::SCOPE)
                    .service(ConnectorWebhookRoute::resource())
                    .service(ConnectorWebhookRoute::legacy_resource()),
            ),
        )
        .await;
        for path in [&token_url, &legacy_url] {
            for method in [Method::GET, Method::POST, Method::PUT] {
                let request = test::TestRequest::default()
                    .method(method)
                    .uri(path)
                    .to_request();
                assert_eq!(test::call_service(&app, request).await.status(), 500);
            }
        }
        let request = test::TestRequest::get()
            .uri("/webhooks/stripe/merchant_1/token/12345678-1234-4234-8234-123456789abc/")
            .to_request();
        assert_eq!(test::call_service(&app, request).await.status(), 404);
    }

    #[actix_web::test]
    async fn migration_falls_back_but_enforcement_requires_token_and_connector_id() {
        let merchant = id_type::MerchantId::wrap("merchant_1".to_string()).unwrap();
        let token = uuid::Uuid::parse_str("12345678-1234-4234-8234-123456789abc").unwrap();
        assert_eq!(
            ConnectorWebhookRoute::url(
                "",
                "stripe",
                &merchant,
                None,
                None,
                ConnectorWebhookTokenMode::Migration
            ),
            Some("/webhooks/merchant_1/stripe".to_string())
        );
        assert_eq!(
            ConnectorWebhookRoute::url(
                "",
                "stripe",
                &merchant,
                Some("mca_1"),
                None,
                ConnectorWebhookTokenMode::Enforced
            ),
            None
        );
        assert_eq!(
            ConnectorWebhookRoute::url(
                "",
                "stripe",
                &merchant,
                None,
                Some(token),
                ConnectorWebhookTokenMode::Enforced
            ),
            None
        );
    }
}
