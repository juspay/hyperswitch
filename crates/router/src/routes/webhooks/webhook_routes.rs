//! Incoming webhook route definitions and URL construction.

use actix_web::{web, Resource};
use common_utils::id_type;
use hyperswitch_domain_models::merchant_connector_account::MerchantConnectorAccount;
use hyperswitch_interfaces::configs::MerchantConnectorAccountType;
use hyperswitch_masking::{PeekInterface, Secret};

use crate::core::configs::connector_webhook_token::ConnectorWebhookTokenMode;

pub struct ConnectorWebhookRoute;

impl ConnectorWebhookRoute {
    pub const SCOPE: &'static str = "/webhooks";
    const CONNECTOR_NAME: &'static str = "{connector_name}";
    const MERCHANT_ID: &'static str = "{merchant_id}";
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

    /// Extracts the token path segment from a tokenized webhook URL, the
    /// inverse of [`Self::token_path`].
    pub(crate) fn token_from_url(url: &str) -> Option<String> {
        let marker = format!("{}/token/", Self::SCOPE);
        let (_, rest) = url.split_once(&marker)?;
        let token = rest.split('/').next()?;
        (!token.is_empty()).then(|| token.to_string())
    }

    pub(crate) fn url(
        base_url: &str,
        connector_name: &str,
        merchant_id: &id_type::MerchantId,
        connector_id: &str,
        token: Option<String>,
        mode: ConnectorWebhookTokenMode,
    ) -> Option<Secret<String>> {
        let path = match (mode, token) {
            (
                ConnectorWebhookTokenMode::Migration | ConnectorWebhookTokenMode::Enforced,
                Some(token),
            ) => Self::token_path(
                connector_name,
                merchant_id.get_string_repr(),
                &token,
                connector_id,
            ),
            (ConnectorWebhookTokenMode::Enforced, None) => return None,
            (ConnectorWebhookTokenMode::Migration, None)
            | (ConnectorWebhookTokenMode::Legacy, _) => {
                Self::legacy_path(merchant_id.get_string_repr(), connector_id)
            }
        };
        Some(Secret::new(format!("{base_url}{}{path}", Self::SCOPE)))
    }
}

const MASKED_TOKEN_VISIBLE_CHARS: usize = 4;

/// Webhook URL of the account with all but the first few characters of the token hidden.
pub fn get_masked_webhook_url(
    account: &MerchantConnectorAccount,
    base_url: &str,
    mode: ConnectorWebhookTokenMode,
) -> Option<Secret<String>> {
    let token = account.get_webhook_token()?;
    let url = account.get_webhook_url(base_url, mode)?;
    let masked_token = format!(
        "{}****",
        token
            .chars()
            .take(MASKED_TOKEN_VISIBLE_CHARS)
            .collect::<String>()
    );
    Some(Secret::new(url.peek().replace(&token, &masked_token)))
}

pub trait MerchantConnectorWebhookUrl {
    fn get_webhook_url(
        &self,
        base_url: &str,
        mode: ConnectorWebhookTokenMode,
    ) -> Option<Secret<String>>;
}

impl MerchantConnectorWebhookUrl for MerchantConnectorAccount {
    fn get_webhook_url(
        &self,
        base_url: &str,
        mode: ConnectorWebhookTokenMode,
    ) -> Option<Secret<String>> {
        ConnectorWebhookRoute::url(
            base_url,
            &self.connector_name,
            &self.merchant_id,
            self.get_id().get_string_repr(),
            self.get_webhook_token(),
            mode,
        )
    }
}

impl MerchantConnectorWebhookUrl for MerchantConnectorAccountType {
    fn get_webhook_url(
        &self,
        base_url: &str,
        mode: ConnectorWebhookTokenMode,
    ) -> Option<Secret<String>> {
        match self {
            Self::DbVal(account) => account.get_webhook_url(base_url, mode),
            Self::CacheVal(_) => None,
        }
    }
}

#[cfg(test)]
mod tests;
