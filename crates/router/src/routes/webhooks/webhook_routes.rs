//! Incoming webhook route definitions and URL construction.

use actix_web::{web, Resource};
use common_utils::id_type;
use hyperswitch_domain_models::merchant_connector_account::MerchantConnectorAccount;
use hyperswitch_interfaces::configs::MerchantConnectorAccountType;
use hyperswitch_masking::{PeekInterface, Secret};
use router_env::logger;

use crate::core::metrics;

pub struct ConnectorWebhookRoute;

impl ConnectorWebhookRoute {
    pub const SCOPE: &'static str = "/webhooks";
    const CONNECTOR_NAME: &'static str = "{connector_name}";
    const MERCHANT_ID: &'static str = "{merchant_id}";
    /// `router_env::request_path` masks this segment in request telemetry by
    /// its placeholder name; renaming it would log presented tokens in full.
    const WEBHOOK_TOKEN: &'static str = "{webhook_token}";
    const CONNECTOR_ID: &'static str = "{connector_id}";
    const CONNECTOR_ID_OR_NAME: &'static str = "{connector_id_or_name}";

    fn token_path(connector: &str, merchant: &str, token: &str, connector_id: &str) -> String {
        format!("/token/{token}/{connector}/{merchant}/{connector_id}")
    }

    fn legacy_path(merchant: &str, connector_id_or_name: &str) -> String {
        format!("/{merchant}/{connector_id_or_name}")
    }

    pub fn resource() -> Resource {
        web::resource(Self::token_path(
            Self::CONNECTOR_NAME,
            Self::MERCHANT_ID,
            Self::WEBHOOK_TOKEN,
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

    pub(crate) fn url(
        base_url: &str,
        connector_name: &str,
        merchant_id: &id_type::MerchantId,
        connector_id: &str,
        token: Option<String>,
    ) -> Secret<String> {
        let path = match token {
            Some(token) => Self::token_path(
                connector_name,
                merchant_id.get_string_repr(),
                &token,
                connector_id,
            ),
            None => {
                metrics::WEBHOOK_LEGACY_URL_GENERATED_COUNT.add(1, &[]);
                logger::info!(
                    merchant_id = merchant_id.get_string_repr(),
                    connector_id,
                    connector_name,
                    "Generated legacy (token-less) connector webhook URL"
                );
                Self::legacy_path(merchant_id.get_string_repr(), connector_id)
            }
        };
        Secret::new(format!("{base_url}{}{path}", Self::SCOPE))
    }
}

const MASKED_TOKEN_VISIBLE_CHARS: usize = 4;

fn mask_token(token: &str) -> String {
    format!(
        "{}****",
        token
            .chars()
            .take(MASKED_TOKEN_VISIBLE_CHARS)
            .collect::<String>()
    )
}

/// Webhook URL of the account with all but the first few characters of the token hidden.
pub fn get_masked_webhook_url(
    account: &MerchantConnectorAccount,
    base_url: &str,
) -> Option<Secret<String>> {
    let token = account.get_active_webhook_token()?;
    let token = token.peek();
    let url = account.get_webhook_url(base_url)?;
    Some(Secret::new(url.peek().replace(token, &mask_token(token))))
}

/// Masked URL carrying the account's retiring token: the previous webhook URL,
/// still authenticating during the rotation grace period until revoked.
pub fn get_masked_retiring_webhook_url(
    account: &MerchantConnectorAccount,
    base_url: &str,
) -> Option<Secret<String>> {
    let token = account
        .get_webhook_token_set()?
        .retiring_token(common_utils::date_time::now())?;
    Some(masked_tokenized_url(account, base_url, token.peek()))
}

fn masked_tokenized_url(
    account: &MerchantConnectorAccount,
    base_url: &str,
    token: &str,
) -> Secret<String> {
    let url = ConnectorWebhookRoute::url(
        base_url,
        &account.connector_name,
        &account.merchant_id,
        account.get_id().get_string_repr(),
        Some(token.to_owned()),
    );
    Secret::new(url.peek().replace(token, &mask_token(token)))
}

pub trait MerchantConnectorWebhookUrl {
    fn get_webhook_url(&self, base_url: &str) -> Option<Secret<String>>;
}

impl MerchantConnectorWebhookUrl for MerchantConnectorAccount {
    fn get_webhook_url(&self, base_url: &str) -> Option<Secret<String>> {
        Some(ConnectorWebhookRoute::url(
            base_url,
            &self.connector_name,
            &self.merchant_id,
            self.get_id().get_string_repr(),
            self.get_active_webhook_token()
                .map(|token| token.peek().to_owned()),
        ))
    }
}

impl MerchantConnectorWebhookUrl for MerchantConnectorAccountType {
    fn get_webhook_url(&self, base_url: &str) -> Option<Secret<String>> {
        match self {
            Self::DbVal(account) => account.get_webhook_url(base_url),
            Self::CacheVal(_) => None,
        }
    }
}

#[cfg(test)]
mod tests;
