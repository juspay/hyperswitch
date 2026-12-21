use actix_web::http::header::HeaderMap;
use async_trait::async_trait;
use common_utils::{
    closed_loop_token::{TokenSet, VerifyOutcome},
    id_type,
    secret::PeekInterface,
};
use error_stack::{report, ResultExt};
use hyperswitch_masking::Secret;

use super::{AuthenticateAndFetch, AuthenticationType, MerchantIdAuth};
use crate::{
    core::{
        configs::connector_webhook_token::ConnectorWebhookTokenMode,
        errors::{self, RouterResult},
        metrics,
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
    /// The presented token when it matched a candidate of the account's token
    /// set. Possession alone authenticates the request but is not proof the
    /// connector itself has adopted the new URL, so promotion is deferred: the
    /// webhook core promotes this candidate only once the request is
    /// source-verified (connector signature, mTLS, or source IP).
    pub pending_candidate_token: Option<Secret<String>>,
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

        let (account, pending_candidate_token) = if let Some(credentials) = &self.credentials {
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
            let outcome = verify_token(
                mode,
                Some(credentials.token.peek().as_str()),
                account.get_webhook_token_set(),
                common_utils::date_time::now(),
            )?;
            if outcome == Some(VerifyOutcome::MatchedRetiring) {
                metrics::WEBHOOK_RETIRING_TOKEN_USED_COUNT.add(
                    1,
                    router_env::metric_attributes!((
                        "merchant_id",
                        self.merchant_id.get_string_repr().to_owned()
                    )),
                );
            }
            let pending_candidate_token = (outcome == Some(VerifyOutcome::MatchedCandidate))
                .then(|| credentials.token.clone());
            (Some(account), pending_candidate_token)
        } else {
            verify_token(mode, None, None, common_utils::date_time::now())?;
            (None, None)
        };

        Ok((
            WebhookAuthenticationData {
                platform: auth.platform,
                merchant_connector_account: account,
                pending_candidate_token,
            },
            auth_type,
        ))
    }
}

/// Verifies a presented webhook token against the account's token set.
///
/// Returns the match outcome when a token was presented and accepted (so the
/// caller can tell whether a retiring token is still in use, or whether a
/// candidate token has now been seen working), or `None` when the legacy
/// (token-less) URL was accepted.
fn verify_token(
    mode: ConnectorWebhookTokenMode,
    presented: Option<&str>,
    token_set: Option<&TokenSet>,
    now: time::PrimitiveDateTime,
) -> RouterResult<Option<VerifyOutcome>> {
    match (presented, token_set) {
        (None, Some(_) | None) if mode.is_token_required() => Err(report!(
            errors::ApiErrorResponse::WebhookAuthenticationFailed
        )
        .attach_printable("Webhook token is required")),
        (None, Some(_) | None) => Ok(None),
        (Some(presented), Some(token_set)) => match token_set.verify(presented, now) {
            outcome @ (VerifyOutcome::MatchedActive
            | VerifyOutcome::MatchedCandidate
            | VerifyOutcome::MatchedRetiring) => Ok(Some(outcome)),
            VerifyOutcome::NoMatch => Err(report!(
                errors::ApiErrorResponse::WebhookAuthenticationFailed
            )
            .attach_printable("Webhook token is invalid or does not match connector account")),
        },
        (Some(_), None) => Err(
            report!(errors::ApiErrorResponse::WebhookAuthenticationFailed)
                .attach_printable("Webhook token is not configured for connector account"),
        ),
    }
}

#[cfg(test)]
mod tests;
