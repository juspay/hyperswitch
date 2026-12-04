use actix_web::http::header::HeaderMap;
use async_trait::async_trait;
use common_utils::id_type;
use error_stack::{report, ResultExt};
use hyperswitch_masking::{PeekInterface, Secret};
use subtle::ConstantTimeEq;

use super::{AuthenticateAndFetch, AuthenticationType, MerchantIdAuth};
use crate::{
    core::{
        configs::connector_webhook_token::ConnectorWebhookTokenMode,
        errors::{self, RouterResult},
    },
    routes::app::SessionStateInfo,
    types::domain,
};

pub struct WebhookTokenCredentials {
    pub connector_name: String,
    pub connector_id: id_type::MerchantConnectorAccountId,
    pub token: Secret<String>,
}

pub struct MerchantConnectorWebhookAuth {
    pub merchant_id: id_type::MerchantId,
    pub credentials: Option<WebhookTokenCredentials>,
}

pub struct WebhookAuthenticationData {
    pub platform: domain::Platform,
    pub merchant_connector_account: Option<domain::MerchantConnectorAccount>,
}

#[async_trait]
impl<A> AuthenticateAndFetch<WebhookAuthenticationData, A> for MerchantConnectorWebhookAuth
where
    A: SessionStateInfo + Sync,
{
    async fn authenticate_and_fetch(
        &self,
        request_headers: &HeaderMap,
        state: &A,
    ) -> RouterResult<(WebhookAuthenticationData, AuthenticationType)> {
        let (auth, auth_type) = MerchantIdAuth(self.merchant_id.clone())
            .authenticate_and_fetch(request_headers, state)
            .await
            .change_context(errors::ApiErrorResponse::WebhookAuthenticationFailed)
            .attach_printable("Failed to authenticate webhook merchant")?;
        let mode = state
            .session_state()
            .connector_webhook_token_config()
            .await
            .change_context(errors::ApiErrorResponse::WebhookAuthenticationFailed)
            .attach_printable("Failed to load webhook token configuration")?
            .mode;

        let account = if let Some(credentials) = &self.credentials {
            let processor = auth.platform.get_processor();
            let account = state
                .session_state()
                .accounts_store
                .find_by_merchant_connector_account_merchant_id_merchant_connector_id(
                    processor.get_account().get_id(),
                    &credentials.connector_id,
                    processor.get_key_store(),
                )
                .await
                .change_context(errors::ApiErrorResponse::WebhookAuthenticationFailed)
                .attach_printable("Failed to fetch webhook merchant connector account")?;

            if account.get_connector_name_as_string() != credentials.connector_name {
                return Err(
                    report!(errors::ApiErrorResponse::WebhookAuthenticationFailed)
                        .attach_printable(
                            "Webhook connector name does not match connector account",
                        ),
                );
            }
            verify_token(
                mode,
                Some(credentials.token.peek().as_str()),
                account.get_webhook_token(),
            )?;
            Some(account)
        } else {
            verify_token(mode, None, None)?;
            None
        };

        Ok((
            WebhookAuthenticationData {
                platform: auth.platform,
                merchant_connector_account: account,
            },
            auth_type,
        ))
    }
}

fn verify_token(
    mode: ConnectorWebhookTokenMode,
    presented: Option<&str>,
    expected: Option<uuid::Uuid>,
) -> RouterResult<()> {
    match (presented, expected) {
        (None, Some(_) | None) if mode.is_token_required() => Err(report!(
            errors::ApiErrorResponse::WebhookAuthenticationFailed
        )
        .attach_printable("Webhook token is required")),
        (None, Some(_) | None) => Ok(()),
        (Some(presented), Some(expected))
            if uuid::Uuid::parse_str(presented)
                .map(|parsed| bool::from(parsed.as_bytes().ct_eq(expected.as_bytes())))
                .unwrap_or(false) =>
        {
            Ok(())
        }
        (Some(_), None) => Err(
            report!(errors::ApiErrorResponse::WebhookAuthenticationFailed)
                .attach_printable("Webhook token is not configured for connector account"),
        ),
        (Some(_), Some(_)) => Err(
            report!(errors::ApiErrorResponse::WebhookAuthenticationFailed)
                .attach_printable("Webhook token is invalid or does not match connector account"),
        ),
    }
}

#[cfg(test)]
mod tests;
