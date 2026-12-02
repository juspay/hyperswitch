use actix_web::http::header::HeaderMap;
use async_trait::async_trait;
use common_utils::id_type;
use error_stack::{report, ResultExt};
use hyperswitch_masking::{PeekInterface, Secret};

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
    match (mode, presented, expected) {
        (ConnectorWebhookTokenMode::Legacy | ConnectorWebhookTokenMode::Migration, None, _) => {
            Ok(())
        }
        (_, Some(presented), Some(expected))
            if uuid::Uuid::parse_str(presented).ok() == Some(expected) =>
        {
            Ok(())
        }
        (ConnectorWebhookTokenMode::Enforced, None, _) => Err(report!(
            errors::ApiErrorResponse::WebhookAuthenticationFailed
        )
        .attach_printable("Webhook token is required")),
        (_, Some(_), None) => Err(
            report!(errors::ApiErrorResponse::WebhookAuthenticationFailed)
                .attach_printable("Webhook token is not configured for connector account"),
        ),
        (_, Some(_), Some(_)) => Err(report!(
            errors::ApiErrorResponse::WebhookAuthenticationFailed
        )
        .attach_printable("Webhook token is invalid or does not match connector account")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_modes_validate_without_consuming_the_token() {
        let token = uuid::Uuid::parse_str("12345678-1234-4234-8234-123456789abc").unwrap();
        let presented = token.to_string();
        let wrong = uuid::Uuid::nil().to_string();
        for _ in 0..2 {
            assert!(verify_token(
                ConnectorWebhookTokenMode::Enforced,
                Some(&presented),
                Some(token)
            )
            .is_ok());
        }
        assert!(verify_token(
            ConnectorWebhookTokenMode::Migration,
            Some(&presented),
            Some(token)
        )
        .is_ok());
        assert!(verify_token(ConnectorWebhookTokenMode::Legacy, None, None).is_ok());
        assert!(verify_token(ConnectorWebhookTokenMode::Migration, None, None).is_ok());
        for mode in [
            ConnectorWebhookTokenMode::Legacy,
            ConnectorWebhookTokenMode::Migration,
            ConnectorWebhookTokenMode::Enforced,
        ] {
            assert!(verify_token(mode, Some(&wrong), Some(token)).is_err());
            assert!(verify_token(mode, Some("invalid"), Some(token)).is_err());
            assert!(verify_token(mode, Some(&presented), None).is_err());
        }
        assert!(verify_token(ConnectorWebhookTokenMode::Enforced, None, None).is_err());
    }

    #[test]
    fn token_failures_report_webhook_authentication_error_with_reason() {
        let token = uuid::Uuid::nil();
        for (presented, expected, reason) in [
            (None, None, "Webhook token is required"),
            (
                Some("invalid"),
                None,
                "Webhook token is not configured for connector account",
            ),
            (
                Some("invalid"),
                Some(token),
                "Webhook token is invalid or does not match connector account",
            ),
        ] {
            let error =
                verify_token(ConnectorWebhookTokenMode::Enforced, presented, expected).unwrap_err();
            assert!(matches!(
                error.current_context(),
                errors::ApiErrorResponse::WebhookAuthenticationFailed
            ));
            assert!(format!("{error:?}").contains(reason));
        }
    }

    #[test]
    fn rotation_rejects_the_previous_token() {
        let old_token = uuid::Uuid::nil();
        let new_token = uuid::Uuid::parse_str("12345678-1234-4234-8234-123456789abc").unwrap();
        for mode in [
            ConnectorWebhookTokenMode::Legacy,
            ConnectorWebhookTokenMode::Migration,
            ConnectorWebhookTokenMode::Enforced,
        ] {
            assert!(verify_token(mode, Some(&old_token.to_string()), Some(new_token)).is_err());
            assert!(verify_token(mode, Some(&new_token.to_string()), Some(new_token)).is_ok());
        }
    }
}
