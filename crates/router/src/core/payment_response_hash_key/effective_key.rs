use api_models::admin::WebhookDetailsRequest;
use error_stack::{report, ResultExt};
use hyperswitch_masking::{PeekInterface, Secret};

use crate::{
    core::errors::{self, RouterResult, StorageErrorExt},
    db::AccountsStorageInterface,
    types::domain,
};

#[derive(Clone, Debug, Default)]
pub struct EffectiveHashKey(Option<Secret<String>>);

impl EffectiveHashKey {
    pub fn from_candidates(own: Option<Secret<String>>, fallback: Option<Secret<String>>) -> Self {
        Self(own.or(fallback))
    }

    pub fn for_profile(
        profile: &domain::Profile,
        merchant_account: &domain::MerchantAccount,
    ) -> Self {
        Self::from_candidates(
            profile.payment_response_hash_key.clone(),
            merchant_account.payment_response_hash_key.clone(),
        )
    }

    pub fn for_profile_update(
        profile: &domain::Profile,
        merchant_account: &domain::MerchantAccount,
        requested_key: Option<Secret<String>>,
    ) -> Self {
        Self::from_candidates(
            requested_key.or_else(|| profile.payment_response_hash_key.clone()),
            merchant_account.payment_response_hash_key.clone(),
        )
    }

    pub async fn require_for_merchant_webhook_update(
        db: &dyn AccountsStorageInterface,
        key_store: &domain::MerchantKeyStore,
        merchant_id: &common_utils::id_type::MerchantId,
        requested_key: Option<Secret<String>>,
        webhook_details: Option<&WebhookDetailsRequest>,
    ) -> RouterResult<()> {
        let configures_webhook_url = Self::configures_webhook_url(webhook_details);
        let stored_key = match (configures_webhook_url, requested_key.is_some()) {
            (true, false) => {
                db.find_merchant_account_by_merchant_id(merchant_id, key_store)
                    .await
                    .to_not_found_response(errors::ApiErrorResponse::MerchantAccountNotFound)
                    .attach_printable("Failed to fetch the merchant account for the webhook guard")?
                    .payment_response_hash_key
            }
            _ => None,
        };

        Self::from_candidates(requested_key, stored_key).require_for_webhook(webhook_details)
    }

    fn configures_webhook_url(webhook_details: Option<&WebhookDetailsRequest>) -> bool {
        webhook_details
            .and_then(|details| details.webhook_url.as_ref())
            .is_some()
    }

    pub fn peek(&self) -> Option<&str> {
        self.0.as_ref().map(|key| key.peek().as_str())
    }

    pub fn is_present(&self) -> bool {
        self.0.is_some()
    }

    pub fn require_for_webhook(
        &self,
        webhook_details: Option<&WebhookDetailsRequest>,
    ) -> RouterResult<()> {
        match (Self::configures_webhook_url(webhook_details), self.is_present()) {
            (true, false) => Err(report!(errors::ApiErrorResponse::InvalidRequestData {
                message: "Generate a payment response hash key using POST /payment_response_hash_key before configuring a webhook url".to_string(),
            }))
            .attach_printable("Webhook url configured without a payment response hash key"),
            _ => Ok(()),
        }
    }
}
