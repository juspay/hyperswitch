//! Permanent raw-card storage through the modular payment-methods create API.
//!
//! The service already deduplicates cards per customer: it looks up the card's vault
//! fingerprint and returns (or updates) the existing payment method instead of creating a
//! second one. Migration therefore only creates; it never reads raw card data back and keeps
//! no card-derived state. A row's network transaction ID and connector token are then stored
//! with the ordinary payment-method update.

use common_utils::{fp_utils, id_type, request};
use hyperswitch_interfaces::micro_service;
use hyperswitch_masking::PeekInterface;
use payment_methods::client::{self, migration as card_migration, update};
use router_env::logger;
use tokio::time as tokio_time;

use crate::{core::payment_methods::modular_customers, headers, routes};

type ErrorCode = api_models::payment_methods::ModularMigrationErrorCode;
type CardResult<T> = Result<T, ErrorCode>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct StoredCard {
    pub payment_method_id: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct StoredDetails {
    pub network_transaction_id: bool,
    pub connector_token: bool,
}

#[async_trait::async_trait]
// Keep the storage decision separate from the service and Redis adapters.
pub(super) trait CardBackend: Sync {
    async fn lock(&self, key: &str) -> CardResult<()>;
    async fn unlock(&self, key: &str) -> CardResult<()>;
    async fn create(
        &self,
        profile: &id_type::ProfileId,
        customer: &id_type::GlobalCustomerId,
        card: &card_migration::MigrationCardInput,
    ) -> CardResult<StoredCard>;
    async fn update(
        &self,
        profile: &id_type::ProfileId,
        payment_method_id: &str,
        payload: &update::UpdatePaymentMethodV1Payload,
    ) -> CardResult<StoredDetails>;
}

fn customer_scope(
    tenant_id: &id_type::TenantId,
    merchant_id: &id_type::MerchantId,
    customer: &id_type::GlobalCustomerId,
) -> String {
    format!(
        "{}\0{}\0{}",
        tenant_id.get_string_repr(),
        merchant_id.get_string_repr(),
        customer.get_string_repr()
    )
}

/// Lock key for card creation, scoped to the customer (never to card data).
pub(super) fn lock_key(
    tenant_id: &id_type::TenantId,
    merchant_id: &id_type::MerchantId,
    customer: &id_type::GlobalCustomerId,
) -> String {
    let scope = customer_scope(tenant_id, merchant_id, customer);
    format!(
        "modular_migration_card_{}",
        blake3::hash(scope.as_bytes()).to_hex()
    )
}

/// Stable, non-sensitive ID of a stored migration card, derived from the customer and the
/// payment method ID. Callers use it to check that one result always maps to one card.
pub(super) fn operation_id(
    tenant_id: &id_type::TenantId,
    merchant_id: &id_type::MerchantId,
    customer: &id_type::GlobalCustomerId,
    payment_method_id: &str,
) -> String {
    let scope = format!(
        "card-migration-v2\0{}\0{payment_method_id}",
        customer_scope(tenant_id, merchant_id, customer)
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
    card: &card_migration::MigrationCardInput,
    budget: tokio_time::Duration,
) -> CardResult<StoredCard> {
    // The service's fingerprint lookup and insert are not one atomic step, so two concurrent
    // requests for the same customer could both miss the lookup. Serialize them per customer.
    backend.lock(lock_key).await?;
    let created = tokio_time::timeout(budget, backend.create(profile, customer, card))
        .await
        .unwrap_or(Err(ErrorCode::CardStorageUncertain));
    // When the outcome is unknown the create may still be running upstream: keep the lock
    // until it expires so an immediate retry cannot race it. A later retry is deduplicated.
    let keep_lock = matches!(&created, Err(code) if code.is_outcome_uncertain());
    if !keep_lock && backend.unlock(lock_key).await.is_err() {
        logger::warn!("Modular card migration lock was not released; it will expire");
    }
    created
}

/// Rows without these details make no call. The update can be repeated, so a failed or
/// timed-out row is safe to retry.
pub(super) async fn store_details<B: CardBackend>(
    backend: &B,
    profile: &id_type::ProfileId,
    payment_method_id: &str,
    payload: Option<update::UpdatePaymentMethodV1Payload>,
    budget: tokio_time::Duration,
) -> CardResult<StoredDetails> {
    match payload {
        None => Ok(StoredDetails::default()),
        Some(payload) => {
            tokio_time::timeout(budget, backend.update(profile, payment_method_id, &payload))
                .await
                .unwrap_or(Err(ErrorCode::CardConnectorDetailsFailed))
        }
    }
}

// A detail counts as stored only when the service returns exactly what was sent.
fn confirm_details(
    sent: &update::UpdatePaymentMethodV1Payload,
    updated: &update::UpdatePaymentMethodResponse,
) -> CardResult<StoredDetails> {
    let network_transaction_id = sent
        .network_transaction_id
        .as_ref()
        .map(|id| updated.network_transaction_id.as_deref() == Some(id.peek().as_str()));
    let connector_token = sent.connector_token_details.as_ref().map(|sent| {
        updated.connector_tokens.iter().flatten().any(|stored| {
            stored.connector_id == sent.connector_id
                && stored.token.peek() == sent.token.peek()
                && stored.connector_customer_id == sent.connector_customer_id
                && stored.status == common_enums::ConnectorTokenStatus::Active
        })
    });
    fp_utils::when(
        network_transaction_id == Some(false) || connector_token == Some(false),
        || Err(ErrorCode::CardConnectorDetailsFailed),
    )?;
    Ok(StoredDetails {
        network_transaction_id: network_transaction_id == Some(true),
        connector_token: connector_token == Some(true),
    })
}

pub(super) struct ServiceCardBackend<'a> {
    pub state: &'a routes::SessionState,
    pub merchant_id: &'a id_type::MerchantId,
}

// Card calls reuse internal merchant/profile auth; customer calls use the temporary key.
// PaymentMethodClient forwards the configured tenant and trace ID through the existing pipeline.
fn card_headers(
    state: &routes::SessionState,
    merchant_id: &id_type::MerchantId,
    profile: &id_type::ProfileId,
) -> request::Headers {
    [
        (
            headers::X_MERCHANT_ID.to_string(),
            hyperswitch_masking::Maskable::new_normal(merchant_id.get_string_repr().to_string()),
        ),
        (
            headers::X_PROFILE_ID.to_string(),
            hyperswitch_masking::Maskable::new_normal(profile.get_string_repr().to_string()),
        ),
        (
            headers::X_INTERNAL_API_KEY.to_string(),
            hyperswitch_masking::Maskable::new_masked(
                state
                    .conf
                    .internal_merchant_id_profile_id_auth
                    .outbound_api_key()
                    .clone(),
            ),
        ),
    ]
    .into_iter()
    .collect()
}

fn card_error(error: micro_service::MicroserviceClientError) -> ErrorCode {
    match error.kind {
        // The modular route's authentication middleware rejects these before its handler.
        micro_service::MicroserviceClientErrorKind::Upstream {
            status: 401 | 403, ..
        } => ErrorCode::CardAuthRejected,
        micro_service::MicroserviceClientErrorKind::Upstream { status, .. }
            if modular_customers::is_rejection(status) =>
        {
            ErrorCode::CardInputInvalid
        }
        _ => ErrorCode::CardStorageUncertain,
    }
}

#[async_trait::async_trait]
impl CardBackend for ServiceCardBackend<'_> {
    async fn lock(&self, key: &str) -> CardResult<()> {
        modular_customers::lock_action(self.state, key.to_string())
            .perform_locking_action(self.state, self.merchant_id.clone())
            .await
            .map_err(|_| ErrorCode::CardLockUnavailable)
    }
    async fn unlock(&self, key: &str) -> CardResult<()> {
        modular_customers::lock_action(self.state, key.to_string())
            .free_lock_action(self.state, self.merchant_id.clone())
            .await
            .map_err(|_| ErrorCode::CardLockUnavailable)
    }
    async fn create(
        &self,
        profile: &id_type::ProfileId,
        customer: &id_type::GlobalCustomerId,
        card: &card_migration::MigrationCardInput,
    ) -> CardResult<StoredCard> {
        let headers = card_headers(self.state, self.merchant_id, profile);
        // Reuse the migration converter and ordinary modular create transport.
        let created = card_migration::CreateMigrationPaymentMethod::call(
            self.state,
            &client::PaymentMethodClient::new(
                &self.state.conf.micro_services.payment_methods_base_url,
                &headers,
                &self.state.conf.trace_header.header_name,
            ),
            card_migration::CreateMigrationPaymentMethodRequest {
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
        .map_err(card_error)?;
        let is_expected = card_migration::is_modular_id(&created.payment_method_id, "pm")
            && created.merchant_id == *self.merchant_id
            && created.customer_id.as_ref().map(|id| id.get_string_repr())
                == Some(customer.get_string_repr())
            && created.payment_method == Some(common_enums::PaymentMethod::Card)
            && created.storage_type == Some(common_enums::StorageType::Persistent);
        is_expected
            .then_some(StoredCard {
                payment_method_id: created.payment_method_id,
            })
            .ok_or(ErrorCode::CardResponseInvalid)
    }
    async fn update(
        &self,
        profile: &id_type::ProfileId,
        payment_method_id: &str,
        payload: &update::UpdatePaymentMethodV1Payload,
    ) -> CardResult<StoredDetails> {
        let headers = card_headers(self.state, self.merchant_id, profile);
        let updated = update::UpdatePaymentMethod::call(
            self.state,
            &client::PaymentMethodClient::new(
                &self.state.conf.micro_services.payment_methods_base_url,
                &headers,
                &self.state.conf.trace_header.header_name,
            ),
            update::UpdatePaymentMethodV1Request {
                payment_method_id: payment_method_id.to_string(),
                payload: payload.clone(),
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
        .map_err(|_| ErrorCode::CardConnectorDetailsFailed)?;
        fp_utils::when(updated.id != payment_method_id, || {
            Err(ErrorCode::CardConnectorDetailsFailed)
        })?;
        confirm_details(payload, &updated)
    }
}

#[cfg(test)]
pub(super) mod tests;
