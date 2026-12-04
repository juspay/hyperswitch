//! Permanent raw-card storage through the modular payment-methods create API.
//!
//! The service already deduplicates cards per customer: it looks up the card's vault
//! fingerprint and returns (or updates) the existing payment method instead of creating a
//! second one. Migration therefore only creates; it never reads raw card data back and keeps
//! no card-derived state.

use common_utils::request::Headers;
use hyperswitch_masking::Maskable;
use payment_methods::client::{
    migration::{
        CreateMigrationPaymentMethod, CreateMigrationPaymentMethodRequest, MigrationCardInput,
    },
    PaymentMethodClient,
};
use router_env::logger;

use super::{id_type, is_modular_id, ApiIdentifier, LockAction, LockingInput, SessionState};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CardError {
    InvalidResponse,
    UncertainStorage,
    LockUnavailable,
    AuthRejected,
}

impl CardError {
    pub(super) fn code(self) -> &'static str {
        match self {
            Self::InvalidResponse => "migration_card_response_invalid",
            Self::UncertainStorage => "migration_card_storage_uncertain",
            Self::LockUnavailable => "migration_card_lock_unavailable",
            Self::AuthRejected => "migration_card_auth_rejected",
        }
    }

    // Re-sending is safe after these: the create is rejected before any work, or the
    // service's fingerprint check returns the card if an earlier attempt stored it.
    pub(super) fn retryable(self) -> bool {
        matches!(
            self,
            Self::UncertainStorage | Self::LockUnavailable | Self::AuthRejected
        )
    }

    pub(super) fn uncertain(self) -> bool {
        matches!(self, Self::UncertainStorage | Self::InvalidResponse)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct StoredCard {
    pub payment_method_id: String,
}

#[async_trait::async_trait]
// Keep the storage decision separate from the service and Redis adapters.
pub(super) trait CardBackend: Sync {
    async fn lock(&self, key: &str) -> Result<(), CardError>;
    async fn unlock(&self, key: &str) -> Result<(), CardError>;
    async fn create(
        &self,
        profile: &id_type::ProfileId,
        customer: &id_type::GlobalCustomerId,
        card: &MigrationCardInput,
    ) -> Result<StoredCard, CardError>;
}

fn customer_scope(
    tenant: &str,
    merchant: &id_type::MerchantId,
    customer: &id_type::GlobalCustomerId,
) -> String {
    format!(
        "{tenant}\0{}\0{}",
        merchant.get_string_repr(),
        customer.get_string_repr()
    )
}

/// Lock key for card creation, scoped to the customer (never to card data).
pub(super) fn lock_key(
    tenant: &str,
    merchant: &id_type::MerchantId,
    customer: &id_type::GlobalCustomerId,
) -> String {
    let scope = customer_scope(tenant, merchant, customer);
    format!(
        "modular_migration_card_{}",
        blake3::hash(scope.as_bytes()).to_hex()
    )
}

/// Stable, non-sensitive ID of a stored migration card, derived from the customer and the
/// payment method ID. Callers use it to check that one result always maps to one card.
pub(super) fn operation_id(
    tenant: &str,
    merchant: &id_type::MerchantId,
    customer: &id_type::GlobalCustomerId,
    payment_method_id: &str,
) -> String {
    let scope = format!(
        "card-migration-v2\0{}\0{payment_method_id}",
        customer_scope(tenant, merchant, customer)
    );
    format!(
        "MODULAR_CARD_MIGRATION_{}",
        blake3::hash(scope.as_bytes()).to_hex()
    )
}

pub(super) async fn store<B: CardBackend>(
    backend: &B,
    lock_key: &str,
    profile: &id_type::ProfileId,
    customer: &id_type::GlobalCustomerId,
    card: &MigrationCardInput,
) -> Result<StoredCard, CardError> {
    // The service's fingerprint lookup and insert are not one atomic step, so two concurrent
    // requests for the same customer could both miss the lookup. Serialize them per customer.
    backend.lock(lock_key).await?;
    let created = backend.create(profile, customer, card).await;
    // When the outcome is unknown the create may still be running upstream: keep the lease
    // until it expires so an immediate retry cannot race it. A later retry is deduplicated.
    if matches!(created, Ok(_) | Err(CardError::AuthRejected))
        && backend.unlock(lock_key).await.is_err()
    {
        logger::warn!("Modular card migration lock was not released; it will expire");
    }
    created
}

pub(super) struct ServiceCardBackend<'a> {
    pub state: &'a SessionState,
    pub merchant: &'a id_type::MerchantId,
}

fn headers(
    state: &SessionState,
    merchant: &id_type::MerchantId,
    profile: &id_type::ProfileId,
) -> Headers {
    // Card calls reuse internal merchant/profile auth; customer calls use the temporary key.
    let mut headers = Headers::new();
    headers.insert((
        crate::headers::X_MERCHANT_ID.to_string(),
        Maskable::Normal(merchant.get_string_repr().to_string()),
    ));
    headers.insert((
        crate::headers::X_PROFILE_ID.to_string(),
        Maskable::Normal(profile.get_string_repr().to_string()),
    ));
    headers.insert((
        crate::headers::X_INTERNAL_API_KEY.to_string(),
        Maskable::Masked(
            state
                .conf
                .internal_merchant_id_profile_id_auth
                .outbound_api_key()
                .clone(),
        ),
    ));
    // PaymentMethodClient forwards the configured tenant and trace ID through the existing pipeline.
    headers
}

impl ServiceCardBackend<'_> {
    fn lock_action(&self, key: &str) -> LockAction {
        LockAction::Hold {
            input: LockingInput {
                unique_locking_key: key.to_string(),
                api_identifier: ApiIdentifier::Customers,
                override_lock_retries: None,
            },
        }
    }
}

#[async_trait::async_trait]
impl CardBackend for ServiceCardBackend<'_> {
    async fn lock(&self, key: &str) -> Result<(), CardError> {
        self.lock_action(key)
            .perform_locking_action(self.state, self.merchant.clone())
            .await
            .map_err(|_| CardError::LockUnavailable)
    }
    async fn unlock(&self, key: &str) -> Result<(), CardError> {
        self.lock_action(key)
            .free_lock_action(self.state, self.merchant.clone())
            .await
            .map_err(|_| CardError::LockUnavailable)
    }
    async fn create(
        &self,
        profile: &id_type::ProfileId,
        customer: &id_type::GlobalCustomerId,
        card: &MigrationCardInput,
    ) -> Result<StoredCard, CardError> {
        let headers = headers(self.state, self.merchant, profile);
        let client = PaymentMethodClient::new(
            &self.state.conf.micro_services.payment_methods_base_url,
            &headers,
            &self.state.conf.trace_header.header_name,
        );
        // Reuse the migration converter and ordinary modular create transport.
        let created = CreateMigrationPaymentMethod::call(
            self.state,
            &client,
            CreateMigrationPaymentMethodRequest {
                card: card.clone(),
                customer_id: customer.clone(),
                modular_service_prefix: self
                    .state
                    .conf
                    .micro_services
                    .payment_methods_prefix
                    .0
                    .clone(),
            },
        )
        .await
        .map_err(|error| match error.kind {
            // The modular route's authentication middleware rejects these before its handler.
            hyperswitch_interfaces::micro_service::MicroserviceClientErrorKind::Upstream {
                status: 401 | 403,
                ..
            } => CardError::AuthRejected,
            _ => CardError::UncertainStorage,
        })?;
        if !is_modular_id(&created.payment_method_id, "pm")
            || created.merchant_id != *self.merchant
            || created.customer_id.as_ref().map(|id| id.get_string_repr())
                != Some(customer.get_string_repr())
            || created.payment_method != Some(common_enums::PaymentMethod::Card)
            || created.storage_type != Some(common_enums::StorageType::Persistent)
        {
            return Err(CardError::InvalidResponse);
        }
        Ok(StoredCard {
            payment_method_id: created.payment_method_id,
        })
    }
}

#[cfg(test)]
pub(super) mod tests;
