//! Customer creation and permanent card storage for modular batch migration.
//! The legacy pipeline is independent.
//! Customer lists go to the OLTP-enabled modular service (primary-backed reads), not OLAP.

use std::collections;

use api_models::{payment_methods as pm_api, payments};
use common_utils::{consts, date_time, events, fp_utils, id_type, pii, request};
use error_stack::ResultExt;
use futures::{stream, StreamExt};
use hyperswitch_domain_models::payment_methods as domain_payment_methods;
use hyperswitch_interfaces::micro_service;
use hyperswitch_masking::PeekInterface;
use payment_methods::{
    client::{self, customers, migration as card_migration},
    core::migration,
};
use router_env::logger;
use tokio::time as tokio_time;

mod cards;

use crate::{
    core::{api_keys, api_locking, customers as customers_core, errors},
    headers,
    routes::{self, lock_utils},
    types::{domain, transformers::ForeignFrom},
};

type ErrorCode = pm_api::ModularMigrationErrorCode;
type CustomerResult<T> = Result<T, ErrorCode>;

/// Customers migrated (and rows prepared) at the same time in one request.
const MAX_PARALLELISM: usize = 10;
/// A busy lock is reported as retryable after this wait, well before callers time out.
const MAX_LOCK_WAIT_MILLISECONDS: u32 = 15_000;
/// Long enough to outlive any create still in flight, so a stuck customer recovers on its own.
const CUSTOMER_MARKER_TTL_IN_SECONDS: i64 = 24 * 60 * 60;

#[derive(Debug, serde::Serialize)]
pub struct MigrationCapabilities {
    contract_version: u8,
    legacy_migration: bool,
    modular_customer_creation: bool,
    modular_card_storage: bool,
    modular_connector_token_storage: bool,
    modular_wallet_storage: bool,
}

impl events::ApiEventMetric for MigrationCapabilities {}

// Advertise the compiled contract, not upstream service health or merchant readiness.
pub fn capabilities() -> MigrationCapabilities {
    MigrationCapabilities {
        contract_version: 1,
        legacy_migration: true,
        modular_customer_creation: true,
        modular_card_storage: true,
        modular_connector_token_storage: true,
        modular_wallet_storage: true,
    }
}

/// Runs the batch in steps. Only `init` can fail the request; later problems fail their own row.
pub async fn migrate_batch(
    state: &routes::SessionState,
    platform: &domain::Platform,
    batch: migration::ModularMigrationBatch,
    fallback_mcas: Option<Vec<id_type::MerchantConnectorAccountId>>,
) -> errors::RouterResult<Vec<pm_api::ModularMigrationResult>> {
    let merchant_id = platform.get_provider().get_account().get_id();
    let (customers, budget, rows) = init(state, platform, &batch).await?;
    let validated = validate(rows, merchant_id, fallback_mcas.as_deref());
    let token_connector = token_connector(&validated)?;
    let prepared = prepare(state, platform, validated).await;
    let migrator = Migrator {
        customers,
        cards: cards::ServiceCardBackend { state, merchant_id },
        tenant_id: &state.tenant.tenant_id,
        merchant_id,
        token_connector,
        budget,
    };
    Ok(finish(migrator.migrate(prepared).await))
}

// Step 0: check the request itself: the customer key, the lock configuration and the CSV shape.
async fn init<'a>(
    state: &'a routes::SessionState,
    platform: &'a domain::Platform,
    batch: &'a migration::ModularMigrationBatch,
) -> errors::RouterResult<(
    ServiceBackend<'a>,
    tokio_time::Duration,
    Vec<migration::ModularMigrationRow>,
)> {
    let merchant_id = platform.get_provider().get_account().get_id();
    // Verify the supplied key locally before sending customer requests to another service.
    let hash_key = state.conf.api_keys.get_inner().get_hash_key()?.peek();
    let hashed_key = api_keys::PlaintextApiKey::from(batch.customer_api_key.peek().as_str())
        .keyed_hash(hash_key);
    let stored_key = state
        .store
        .find_api_key_by_hash_optional(hashed_key.into())
        .await
        .change_context(errors::ApiErrorResponse::InternalServerError)?
        .ok_or_else(|| request_error(ErrorCode::CustomerKeyRejected))?;
    validate_key_owner(&stored_key.merchant_id, merchant_id)
        .and_then(|()| validate_key_expiry(stored_key.expires_at, date_time::now()))
        .map_err(request_error)?;

    // Three customer calls plus some slack. The lock must outlive this work.
    let budget_seconds = consts::REQUEST_TIME_OUT * 3 + 5;
    fp_utils::when(
        u64::from(state.conf.lock_settings.redis_lock_expiry_seconds) <= budget_seconds,
        || Err(request_error(ErrorCode::CustomerLockUnavailable)),
    )?;

    Ok((
        ServiceBackend {
            state,
            platform,
            merchant_id,
            api_key: &batch.customer_api_key,
            expires_at: stored_key.expires_at,
            hash_key,
        },
        tokio_time::Duration::from_secs(budget_seconds),
        batch.parse_rows()?,
    ))
}

fn request_error(code: ErrorCode) -> errors::ApiErrorResponse {
    errors::ApiErrorResponse::InvalidRequestData {
        message: code.to_string(),
    }
}

// The temporary customer key must belong to the batch merchant. Checked once per batch.
fn validate_key_owner(
    key_merchant_id: &id_type::MerchantId,
    merchant_id: &id_type::MerchantId,
) -> CustomerResult<()> {
    fp_utils::when(key_merchant_id != merchant_id, || {
        Err(ErrorCode::CustomerKeyRejected)
    })
}

// The key must be expiring and still live. Re-checked for each customer, because a long batch
// can outlive it.
fn validate_key_expiry(
    expires_at: Option<time::PrimitiveDateTime>,
    now: time::PrimitiveDateTime,
) -> CustomerResult<()> {
    match expires_at {
        Some(expiry) if expiry > now => Ok(()),
        Some(_) => Err(ErrorCode::CustomerKeyExpired),
        None => Err(ErrorCode::CustomerKeyRejected),
    }
}

type RowDetails = (
    customers::ModularCustomerCreateRequest,
    card_migration::MigrationCardInput,
);

/// A checked row. The profile is resolved even for an invalid row, so that its result carries it.
struct ValidatedRow {
    line_number: i64,
    merchant_reference_id: Option<id_type::CustomerId>,
    mca_ids: CustomerResult<Vec<id_type::MerchantConnectorAccountId>>,
    mca_column: &'static str,
    has_token: bool,
    details: Result<RowDetails, Vec<pm_api::ModularMigrationError>>,
}

// Step 1: check every row on its own, without any I/O.
fn validate(
    rows: Vec<migration::ModularMigrationRow>,
    merchant_id: &id_type::MerchantId,
    fallback_mcas: Option<&[id_type::MerchantConnectorAccountId]>,
) -> Vec<ValidatedRow> {
    rows.into_iter()
        .map(|row| ValidatedRow {
            line_number: row.line_number,
            merchant_reference_id: row.record.as_ref().map(|record| record.customer_id.clone()),
            mca_ids: connector_ids(row.record.as_ref(), fallback_mcas),
            mca_column: row
                .record
                .as_ref()
                .and_then(|record| record.merchant_connector_id.as_ref())
                .map_or("merchant_connector_ids", |_| "merchant_connector_id"),
            has_token: row
                .record
                .as_ref()
                .is_some_and(|record| record.payment_instrument_id.is_some()),
            details: row_details(&row, merchant_id),
        })
        .collect()
}

// A token is stored under one connector, so a request with any token must name exactly one.
// Checked before anything is written; ownership is checked with the profile, as for every row.
fn token_connector(
    rows: &[ValidatedRow],
) -> Result<Option<id_type::MerchantConnectorAccountId>, errors::ApiErrorResponse> {
    let connectors = rows
        .iter()
        .filter_map(|row| row.mca_ids.as_ref().ok())
        .flatten()
        .collect::<collections::HashSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    match (rows.iter().any(|row| row.has_token), connectors.as_slice()) {
        (false, _) => Ok(None),
        (true, [connector]) => Ok(Some((*connector).clone())),
        (true, _) => Err(request_error(ErrorCode::CardTokenConnectorInvalid)),
    }
}

fn connector_ids(
    record: Option<&pm_api::PaymentMethodRecord>,
    fallback: Option<&[id_type::MerchantConnectorAccountId]>,
) -> CustomerResult<Vec<id_type::MerchantConnectorAccountId>> {
    let single = record.and_then(|record| record.merchant_connector_id.clone());
    let multiple = record.and_then(|record| record.merchant_connector_ids.as_ref());
    match (single, multiple) {
        (Some(_), Some(_)) => None,
        (Some(id), None) => Some(vec![id]),
        (None, Some(ids)) => {
            migration::MerchantConnectorValidator::parse_comma_separated_ids(ids).ok()
        }
        (None, None) => fallback.map(<[_]>::to_vec),
    }
    .filter(|ids| !ids.is_empty())
    .ok_or(ErrorCode::CustomerProfileInvalid)
}

fn row_details(
    row: &migration::ModularMigrationRow,
    merchant_id: &id_type::MerchantId,
) -> Result<RowDetails, Vec<pm_api::ModularMigrationError>> {
    match (&row.record, &row.invalid_columns) {
        (Some(record), Some(columns)) if columns.is_empty() => {
            let customer = customer_request(record, merchant_id);
            let card = card_migration::MigrationCardInput::try_from(record);
            match (customer, card) {
                (Ok(customer), Ok(card)) => Ok((customer, card)),
                (customer, card) => Err(customer.err().into_iter().chain(card.err()).collect()),
            }
        }
        (_, columns) => Err(vec![unreadable_row(columns.clone().unwrap_or_default())]),
    }
}

fn unreadable_row(columns: Vec<String>) -> pm_api::ModularMigrationError {
    let code = match columns.first().map(String::as_str) {
        Some("merchant_connector_id" | "merchant_connector_ids") => {
            ErrorCode::CustomerProfileInvalid
        }
        Some("customer_id" | "name" | "email" | "merchant_id") | None => {
            ErrorCode::CustomerInputInvalid
        }
        Some(_) => ErrorCode::CardInputInvalid,
    };
    pm_api::ModularMigrationError::input(code, columns)
}

// Rows of the same customer may carry different names or emails: they are only used if the
// customer has to be created, and an existing customer is reused as-is.
fn customer_request(
    record: &pm_api::PaymentMethodRecord,
    merchant_id: &id_type::MerchantId,
) -> Result<customers::ModularCustomerCreateRequest, pm_api::ModularMigrationError> {
    let name = record
        .name
        .as_ref()
        .map(|name| name.peek().trim())
        .filter(|name| !name.is_empty() && name.chars().count() <= 255);
    let invalid = [
        (
            "customer_id",
            record.customer_id.get_string_repr().trim().is_empty(),
        ),
        ("name", name.is_none()),
        ("email", record.email.is_none()),
        (
            "merchant_id",
            record
                .merchant_id
                .as_ref()
                .is_some_and(|id| id != merchant_id),
        ),
    ]
    .into_iter()
    .filter_map(|(field, invalid)| invalid.then_some(field))
    .collect::<Vec<_>>();
    match (name, &record.email) {
        // The CSV customer_id remains the merchant reference; the service generates the real ID.
        (Some(name), Some(email)) if invalid.is_empty() => {
            Ok(customers::ModularCustomerCreateRequest {
                merchant_reference_id: record.customer_id.clone(),
                name: hyperswitch_masking::Secret::new(name.to_string()),
                email: email.clone(),
            })
        }
        _ => Err(pm_api::ModularMigrationError::input(
            ErrorCode::CustomerInputInvalid,
            invalid,
        )),
    }
}

#[derive(Clone, Debug)]
struct PreparedInput {
    line_number: i64,
    profile_id: id_type::ProfileId,
    customer: customers::ModularCustomerCreateRequest,
    card: card_migration::MigrationCardInput,
}

type PreparedRow = Result<PreparedInput, Box<pm_api::ModularMigrationResult>>;
type ProfilesByMca =
    collections::HashMap<id_type::MerchantConnectorAccountId, CustomerResult<id_type::ProfileId>>;

// Step 2: look up the profile and card subtype of every row. Nothing is created yet.
async fn prepare(
    state: &routes::SessionState,
    platform: &domain::Platform,
    rows: Vec<ValidatedRow>,
) -> Vec<PreparedRow> {
    let mca_ids = rows
        .iter()
        .filter_map(|row| row.mca_ids.as_ref().ok())
        .flatten()
        .cloned()
        .collect::<collections::HashSet<_>>();
    let profiles = stream::iter(mca_ids)
        .map(|mca_id| async move {
            let profile_id = find_profile(state, platform, &mca_id).await;
            (mca_id, profile_id)
        })
        .buffer_unordered(MAX_PARALLELISM)
        .collect::<ProfilesByMca>()
        .await;
    stream::iter(rows)
        .map(|row| prepare_row(state, &profiles, row))
        .buffered(MAX_PARALLELISM)
        .collect()
        .await
}

async fn prepare_row(
    state: &routes::SessionState,
    profiles: &ProfilesByMca,
    row: ValidatedRow,
) -> PreparedRow {
    let profile = row
        .mca_ids
        .and_then(|mca_ids| single_profile(profiles, &mca_ids))
        .map_err(|code| pm_api::ModularMigrationError::input(code, [row.mca_column]));
    let details = match row.details {
        Ok((customer, card)) => match has_supported_subtype(state, &card).await {
            true => Ok((customer, card)),
            false => Err(vec![pm_api::ModularMigrationError::input(
                ErrorCode::CardSubtypeUnavailable,
                ["payment_method_type"],
            )]),
        },
        Err(errors) => Err(errors),
    };
    match (profile, details) {
        (Ok(profile_id), Ok((customer, card))) => Ok(PreparedInput {
            line_number: row.line_number,
            profile_id,
            customer,
            card,
        }),
        (profile, details) => {
            let errors = details.err().into_iter().flatten();
            Err(Box::new(
                pm_api::ModularMigrationResult::new(
                    row.line_number,
                    row.merchant_reference_id,
                    profile.as_ref().ok().cloned(),
                )
                .with_errors(errors.chain(profile.err()).collect()),
            ))
        }
    }
}

// MCAs select the profile and enforce ownership; they are not stored as card tokens.
async fn find_profile(
    state: &routes::SessionState,
    platform: &domain::Platform,
    mca_id: &id_type::MerchantConnectorAccountId,
) -> CustomerResult<id_type::ProfileId> {
    let provider = platform.get_provider();
    let merchant_id = provider.get_account().get_id();
    let lookup = async {
        let mca = state
            .accounts_store
            .find_by_merchant_connector_account_merchant_id_merchant_connector_id(
                merchant_id,
                mca_id,
                provider.get_key_store(),
            )
            .await?;
        state
            .accounts_store
            .find_business_profile_by_merchant_id_profile_id(
                provider.get_key_store(),
                merchant_id,
                &mca.profile_id,
            )
            .await?;
        Ok::<_, error_stack::Report<errors::StorageError>>(mca.profile_id)
    };
    lookup.await.map_err(|error| {
        if error.current_context().is_db_not_found() {
            ErrorCode::CustomerProfileInvalid
        } else {
            logger::error!(?error, "Modular migration could not look up the profile");
            ErrorCode::CustomerServiceUnavailable
        }
    })
}

// Every MCA on a row must resolve to the same profile.
fn single_profile(
    profiles: &ProfilesByMca,
    mca_ids: &[id_type::MerchantConnectorAccountId],
) -> CustomerResult<id_type::ProfileId> {
    let mut profile_ids = mca_ids
        .iter()
        .map(|mca_id| {
            profiles
                .get(mca_id)
                .cloned()
                .unwrap_or(Err(ErrorCode::CustomerProfileInvalid))
        })
        .collect::<CustomerResult<collections::HashSet<_>>>()?
        .into_iter();
    match (profile_ids.next(), profile_ids.next()) {
        (Some(profile_id), None) => Ok(profile_id),
        _ => Err(ErrorCode::CustomerProfileInvalid),
    }
}

// The modular list/payment contract requires a known subtype. Reuse the BIN inference of
// ordinary payment flows rather than guessing credit or creating an unlistable card.
async fn has_supported_subtype(
    state: &routes::SessionState,
    card: &card_migration::MigrationCardInput,
) -> bool {
    match card.subtype {
        Some(_) => true,
        None => {
            let bin_card_type = state
                .store
                .get_card_info(&card.card.card_number.get_card_isin())
                .await
                .ok()
                .flatten()
                .and_then(|info| info.card_type);
            is_supported_bin_type(bin_card_type)
        }
    }
}

fn is_supported_bin_type(bin_card_type: Option<String>) -> bool {
    let details = bin_card_type.map(|card_type| {
        payments::AdditionalPaymentData::Card(Box::new(payments::AdditionalCardInfo {
            card_type: Some(card_type),
            ..Default::default()
        }))
    });
    matches!(
        Option::<common_enums::PaymentMethodType>::foreign_from((
            None,
            details.as_ref(),
            Some(common_enums::PaymentMethod::Card),
        )),
        Some(common_enums::PaymentMethodType::Credit | common_enums::PaymentMethodType::Debit)
    )
}

struct Migrator<'a, B, C> {
    customers: B,
    cards: C,
    tenant_id: &'a id_type::TenantId,
    merchant_id: &'a id_type::MerchantId,
    token_connector: Option<id_type::MerchantConnectorAccountId>,
    /// Time allowed for the work done while a lock is held. Waiting for the lock is not included.
    budget: tokio_time::Duration,
}

impl<B: CustomerBackend, C: cards::CardBackend> Migrator<'_, B, C> {
    // Step 3: migrate customers in parallel. Locks are owned by the request, not by the row, so
    // rows of the same customer must never run at the same time.
    async fn migrate(&self, rows: Vec<PreparedRow>) -> Vec<pm_api::ModularMigrationResult> {
        let mut results = Vec::with_capacity(rows.len());
        let mut rows_by_customer: collections::HashMap<id_type::CustomerId, Vec<PreparedInput>> =
            collections::HashMap::new();
        for row in rows {
            match row {
                Ok(input) => rows_by_customer
                    .entry(input.customer.merchant_reference_id.clone())
                    .or_default()
                    .push(input),
                Err(result) => results.push(*result),
            }
        }
        let migrated = stream::iter(rows_by_customer.into_values())
            .map(|rows| self.migrate_customer(rows))
            .buffer_unordered(MAX_PARALLELISM)
            .collect::<Vec<_>>()
            .await;
        results.extend(migrated.into_iter().flatten());
        results
    }

    async fn migrate_customer(
        &self,
        rows: Vec<PreparedInput>,
    ) -> Vec<pm_api::ModularMigrationResult> {
        let mut resolved = None;
        let mut results = Vec::with_capacity(rows.len());
        for input in rows {
            let customer = match resolved {
                // Only the row that resolved the customer can report it as created.
                Some(Ok((customer, _created))) => Ok((customer, false)),
                // The details of the previous row were refused; this row may carry valid ones.
                None | Some(Err(ErrorCode::CustomerInputInvalid)) => {
                    resolve_customer(&self.customers, &input, self.budget).await
                }
                Some(Err(code)) => Err(code),
            };
            results.push(self.migrate_row(input, customer.clone()).await);
            resolved = Some(customer);
        }
        results
    }

    async fn migrate_row(
        &self,
        input: PreparedInput,
        customer: CustomerResult<(customers::CustomerResponse, bool)>,
    ) -> pm_api::ModularMigrationResult {
        let result = pm_api::ModularMigrationResult::new(
            input.line_number,
            Some(input.customer.merchant_reference_id),
            Some(input.profile_id.clone()),
        );
        match customer {
            Err(code) => result.with_errors(vec![pm_api::ModularMigrationError::new(
                pm_api::ModularMigrationStage::Customer,
                code,
            )]),
            Ok((customer, customer_created)) => {
                let stored = cards::store(
                    &self.cards,
                    &cards::lock_key(self.tenant_id, self.merchant_id, &customer.id),
                    &input.profile_id,
                    &customer.id,
                    &input.card,
                    self.budget,
                )
                .await;
                let migration_operation_id = stored.as_ref().ok().map(|card| {
                    cards::operation_id(
                        self.tenant_id,
                        self.merchant_id,
                        &customer.id,
                        &card.payment_method_id,
                    )
                });
                // Keep the customer success even if the card failed, for reports and resume.
                let result = pm_api::ModularMigrationResult {
                    customer_id: Some(customer.id),
                    customer_created,
                    customer_migration_status: pm_api::MigrationStatus::Success,
                    migration_operation_id,
                    ..result
                };
                match stored {
                    Ok(card) => {
                        self.store_details(
                            result,
                            &input.profile_id,
                            &input.card.connector_details,
                            card,
                        )
                        .await
                    }
                    Err(code) => result.with_errors(vec![pm_api::ModularMigrationError::new(
                        pm_api::ModularMigrationStage::Card,
                        code,
                    )]),
                }
            }
        }
    }

    // The stored card is reported even when its connector details fail, so that a retry of the
    // row reaches the same payment method.
    async fn store_details(
        &self,
        result: pm_api::ModularMigrationResult,
        profile_id: &id_type::ProfileId,
        details: &card_migration::MigrationConnectorDetails,
        card: cards::StoredCard,
    ) -> pm_api::ModularMigrationResult {
        let stored = cards::store_details(
            &self.cards,
            profile_id,
            &card.payment_method_id,
            details.update_payload(self.token_connector.as_ref()),
            self.budget,
        )
        .await;
        let result = pm_api::ModularMigrationResult {
            payment_method_id: Some(card.payment_method_id),
            card_migrated: true,
            payment_method_migrated: true,
            ..result
        };
        let stored = match stored {
            Ok(stored) => stored,
            Err(code) => {
                return result.with_errors(vec![pm_api::ModularMigrationError::new(
                    pm_api::ModularMigrationStage::Card,
                    code,
                )])
            }
        };
        let result = pm_api::ModularMigrationResult {
            network_transaction_id_migrated: stored.network_transaction_id,
            connector_mandate_details_migrated: stored.connector_token,
            ..result
        };
        // A stored connector token is only reused by payments when the customer is known at the
        // connector as the token's customer. Each row with a token sets that entry, so for a
        // customer with several connector customers the last row sent wins.
        let connector_customer = details
            .token
            .as_ref()
            .zip(self.token_connector.as_ref())
            .zip(result.customer_id.as_ref())
            .filter(|_| stored.connector_token);
        let connector_customer_migrated = match connector_customer {
            None => false,
            Some(((token, connector), customer_id)) => {
                match self
                    .customers
                    .set_connector_customer(
                        customer_id,
                        connector,
                        token.connector_customer_id.peek(),
                    )
                    .await
                {
                    Ok(()) => true,
                    Err(code) => {
                        return result.with_errors(vec![pm_api::ModularMigrationError::new(
                            pm_api::ModularMigrationStage::Customer,
                            code,
                        )])
                    }
                }
            }
        };
        pm_api::ModularMigrationResult {
            migration_status: pm_api::MigrationStatus::Success,
            connector_customer_migrated,
            ..result
        }
    }
}

// Step 4: return the results in input order.
fn finish(mut results: Vec<pm_api::ModularMigrationResult>) -> Vec<pm_api::ModularMigrationResult> {
    results.sort_by_key(|result| result.line_number);
    logger::info!(
        total_rows = results.len(),
        failed_rows = results
            .iter()
            .filter(|result| !result.errors.is_empty())
            .count(),
        "Modular migration batch finished"
    );
    results
}

#[async_trait::async_trait]
trait CustomerBackend: Sync {
    async fn lock(&self, reference: &id_type::CustomerId) -> CustomerResult<()>;
    async fn unlock(&self, reference: &id_type::CustomerId) -> CustomerResult<()>;
    async fn list(&self, input: &PreparedInput)
        -> CustomerResult<Vec<customers::CustomerResponse>>;
    async fn create(&self, input: &PreparedInput) -> CustomerResult<customers::CustomerResponse>;
    async fn attempt(&self, input: &PreparedInput) -> CustomerResult<Option<CustomerAttempt>>;
    async fn remember(&self, input: &PreparedInput, attempt: CustomerAttempt)
        -> CustomerResult<()>;
    async fn forget(&self, input: &PreparedInput) -> CustomerResult<()>;
    /// Points the customer's `connector_customer` entry for `connector` at the row's connector
    /// customer, so payments reuse it instead of creating a new one at the connector.
    async fn set_connector_customer(
        &self,
        customer_id: &id_type::GlobalCustomerId,
        connector: &id_type::MerchantConnectorAccountId,
        connector_customer_id: &str,
    ) -> CustomerResult<()>;
}

/// Marker written before a customer is created. The ID is added once it is known.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct CustomerAttempt {
    customer_id: Option<id_type::GlobalCustomerId>,
}

/// Why a customer could not be resolved.
struct Unresolved {
    code: ErrorCode,
    /// The create may still be running upstream, so the lock must be kept until it expires.
    create_in_flight: bool,
}

impl From<ErrorCode> for Unresolved {
    fn from(code: ErrorCode) -> Self {
        Self {
            code,
            create_in_flight: false,
        }
    }
}

impl Unresolved {
    // Once the create was sent, any failure to confirm it leaves the outcome unknown.
    fn after_create(code: ErrorCode) -> Self {
        Self {
            code: match code {
                ErrorCode::CustomerReferenceAmbiguous => code,
                _ => ErrorCode::CustomerCreationUncertain,
            },
            create_in_flight: true,
        }
    }
}

async fn within<T>(
    deadline: tokio_time::Instant,
    on_timeout: ErrorCode,
    step: impl std::future::Future<Output = CustomerResult<T>>,
) -> CustomerResult<T> {
    tokio_time::timeout_at(deadline, step)
        .await
        .unwrap_or(Err(on_timeout))
}

async fn resolve_customer<B: CustomerBackend>(
    backend: &B,
    input: &PreparedInput,
    budget: tokio_time::Duration,
) -> CustomerResult<(customers::CustomerResponse, bool)> {
    let reference = &input.customer.merchant_reference_id;
    backend.lock(reference).await?;
    // The budget starts here: a busy lock is never reported as an uncertain create.
    let outcome = find_or_create(backend, input, tokio_time::Instant::now() + budget).await;
    let keep_lock = matches!(&outcome, Err(unresolved) if unresolved.create_in_flight);
    if !keep_lock && backend.unlock(reference).await.is_err() {
        logger::warn!("Modular customer migration lock was not released; it will expire");
    }
    outcome.map_err(|unresolved| unresolved.code)
}

async fn find_or_create<B: CustomerBackend>(
    backend: &B,
    input: &PreparedInput,
    deadline: tokio_time::Instant,
) -> Result<(customers::CustomerResponse, bool), Unresolved> {
    let existing = within(
        deadline,
        ErrorCode::CustomerServiceUnavailable,
        find_existing(backend, input),
    )
    .await?;
    match existing {
        Some(customer) => Ok((customer, false)),
        None => create_customer(backend, input, deadline).await,
    }
}

// Reuse an existing customer as-is before considering a new create, including resumed rows and
// customers the merchant created through its own integration.
async fn find_existing<B: CustomerBackend>(
    backend: &B,
    input: &PreparedInput,
) -> CustomerResult<Option<customers::CustomerResponse>> {
    let attempt = backend.attempt(input).await?;
    let customer = find_by_reference(backend, input).await?;
    match (customer, attempt) {
        (Some(customer), attempt) => {
            let is_other_customer = attempt
                .and_then(|attempt| attempt.customer_id)
                .is_some_and(|id| id != customer.id);
            fp_utils::when(is_other_customer, || {
                Err(ErrorCode::CustomerReferenceAmbiguous)
            })?;
            remember_customer(backend, input, &customer).await?;
            Ok(Some(customer))
        }
        // A missing primary-backed read does not prove that an older POST failed. The marker is
        // not written again here, so retries cannot extend its expiry.
        (None, Some(_)) => Err(ErrorCode::CustomerCreationUncertain),
        (None, None) => Ok(None),
    }
}

async fn create_customer<B: CustomerBackend>(
    backend: &B,
    input: &PreparedInput,
    deadline: tokio_time::Instant,
) -> Result<(customers::CustomerResponse, bool), Unresolved> {
    let marked = within(
        deadline,
        ErrorCode::CustomerJournalUnavailable,
        backend.remember(input, CustomerAttempt { customer_id: None }),
    )
    .await;
    match marked {
        Ok(()) => send_create(backend, input, deadline).await,
        // Nothing was sent, but the marker may have been written and would block every retry.
        Err(code) => {
            backend.forget(input).await?;
            Err(code.into())
        }
    }
}

async fn send_create<B: CustomerBackend>(
    backend: &B,
    input: &PreparedInput,
    deadline: tokio_time::Instant,
) -> Result<(customers::CustomerResponse, bool), Unresolved> {
    // The shared HTTP client retains its normal connection-close retry behavior.
    let created = within(
        deadline,
        ErrorCode::CustomerCreationUncertain,
        backend.create(input),
    )
    .await;
    match created {
        Ok(created) => within(
            deadline,
            ErrorCode::CustomerCreationUncertain,
            confirm_created(backend, input, created),
        )
        .await
        .map(|customer| (customer, true))
        .map_err(Unresolved::after_create),
        // Customer route authentication rejects these before its create handler.
        Err(code @ ErrorCode::CustomerKeyRejected) => {
            backend.forget(input).await?;
            Err(code.into())
        }
        Err(code) => {
            let existing = within(
                deadline,
                ErrorCode::CustomerServiceUnavailable,
                find_by_reference(backend, input),
            )
            .await;
            match (code, existing) {
                // Our write committed, or the merchant created it meanwhile: reuse it as-is.
                (_, Ok(Some(customer))) => {
                    remember_customer(backend, input, &customer).await?;
                    Ok((customer, false))
                }
                // The service refused the create, so there is nothing left to wait for.
                (ErrorCode::CustomerInputInvalid, existing) => {
                    backend.forget(input).await?;
                    Err(existing.err().unwrap_or(code).into())
                }
                (_, existing) => Err(Unresolved::after_create(existing.err().unwrap_or(code))),
            }
        }
    }
}

async fn confirm_created<B: CustomerBackend>(
    backend: &B,
    input: &PreparedInput,
    created: customers::CustomerResponse,
) -> CustomerResult<customers::CustomerResponse> {
    let created = validate_customer(created, &input.customer.merchant_reference_id)?;
    // A customer this migration created must carry exactly what was sent.
    fp_utils::when(
        created.name.as_ref().map(|name| name.peek()) != Some(input.customer.name.peek())
            || created.email.as_ref() != Some(&input.customer.email),
        || Err(ErrorCode::CustomerCreationUncertain),
    )?;
    // Preserve the generated ID even if the confirmation list is delayed (for example, a KV
    // write waiting for the drainer). A later lookup must resolve that same ID.
    remember_customer(backend, input, &created).await?;
    find_by_reference(backend, input)
        .await?
        .filter(|confirmed| confirmed.id == created.id)
        .ok_or(ErrorCode::CustomerCreationUncertain)
}

async fn remember_customer<B: CustomerBackend>(
    backend: &B,
    input: &PreparedInput,
    customer: &customers::CustomerResponse,
) -> CustomerResult<()> {
    let customer_id = Some(customer.id.clone());
    backend
        .remember(input, CustomerAttempt { customer_id })
        .await
}

async fn find_by_reference<B: CustomerBackend>(
    backend: &B,
    input: &PreparedInput,
) -> CustomerResult<Option<customers::CustomerResponse>> {
    let mut found = backend.list(input).await?.into_iter();
    match (found.next(), found.next()) {
        (None, _) => Ok(None),
        (Some(customer), None) => {
            validate_customer(customer, &input.customer.merchant_reference_id).map(Some)
        }
        // Duplicate references are ambiguous; never choose an arbitrary generated customer ID.
        (Some(_), Some(_)) => Err(ErrorCode::CustomerReferenceAmbiguous),
    }
}

fn validate_customer(
    customer: customers::CustomerResponse,
    reference: &id_type::CustomerId,
) -> CustomerResult<customers::CustomerResponse> {
    let is_redacted = customer
        .name
        .as_ref()
        .is_some_and(|name| name.peek() == pii::REDACTED);
    (customer.merchant_reference_id.as_ref() == Some(reference) && !is_redacted)
        .then_some(customer)
        .ok_or(ErrorCode::CustomerResponseInvalid)
}

/// The service refused the request before doing any work. Other 4xx responses can be returned
/// while an earlier copy of the request is still running.
fn is_rejection(status: u16) -> bool {
    (400..500).contains(&status) && !matches!(status, 408 | 409 | 425 | 429)
}

fn lock_action(
    state: &routes::SessionState,
    unique_locking_key: String,
) -> api_locking::LockAction {
    let delay = state
        .conf
        .lock_settings
        .delay_between_retries_in_milliseconds
        .max(1);
    api_locking::LockAction::Hold {
        input: api_locking::LockingInput {
            unique_locking_key,
            api_identifier: lock_utils::ApiIdentifier::Customers,
            override_lock_retries: Some((MAX_LOCK_WAIT_MILLISECONDS / delay).max(1)),
        },
    }
}

struct ServiceBackend<'a> {
    state: &'a routes::SessionState,
    platform: &'a domain::Platform,
    merchant_id: &'a id_type::MerchantId,
    api_key: &'a hyperswitch_masking::StrongSecret<String>,
    expires_at: Option<time::PrimitiveDateTime>,
    hash_key: &'a [u8; 32],
}

fn customer_journal_key(
    tenant_id: &id_type::TenantId,
    merchant_id: &id_type::MerchantId,
    reference: &id_type::CustomerId,
    hash_key: &[u8; 32],
) -> String {
    // Persist only a keyed reference digest and generated ID, never customer details or keys.
    let identity = format!(
        "customer-migration-v1\0{}\0{}\0{}",
        tenant_id.get_string_repr(),
        merchant_id.get_string_repr(),
        reference.get_string_repr()
    );
    format!(
        "MODULAR_CUSTOMER_MIGRATION_{}",
        blake3::keyed_hash(hash_key, identity.as_bytes()).to_hex()
    )
}

// Customer calls keep merchant-key authentication, with the profile of the row.
fn customer_headers(
    api_key: &hyperswitch_masking::StrongSecret<String>,
    profile_id: &id_type::ProfileId,
) -> request::Headers {
    [
        (
            headers::AUTHORIZATION.to_string(),
            hyperswitch_masking::Maskable::new_masked(format!("api-key={}", api_key.peek()).into()),
        ),
        (
            headers::X_PROFILE_ID.to_string(),
            hyperswitch_masking::Maskable::new_normal(profile_id.get_string_repr().to_string()),
        ),
    ]
    .into_iter()
    .collect()
}

fn customer_error(
    error: micro_service::MicroserviceClientError,
    on_rejection: ErrorCode,
) -> ErrorCode {
    match error.kind {
        micro_service::MicroserviceClientErrorKind::Upstream {
            status: 401 | 403, ..
        } => ErrorCode::CustomerKeyRejected,
        micro_service::MicroserviceClientErrorKind::Upstream { status, .. }
            if is_rejection(status) =>
        {
            on_rejection
        }
        micro_service::MicroserviceClientErrorKind::Deserialize(_)
        | micro_service::MicroserviceClientErrorKind::ResponseTransform(_) => {
            ErrorCode::CustomerResponseInvalid
        }
        _ => ErrorCode::CustomerServiceUnavailable,
    }
}

impl ServiceBackend<'_> {
    fn journal_key(&self, input: &PreparedInput) -> redis_interface::RedisKey {
        customer_journal_key(
            &self.state.tenant.tenant_id,
            self.merchant_id,
            &input.customer.merchant_reference_id,
            self.hash_key,
        )
        .into()
    }

    fn redis(&self) -> CustomerResult<redis_interface::RedisConnectionWithContext> {
        self.state
            .store
            .get_redis_conn()
            .map_err(|_| ErrorCode::CustomerJournalUnavailable)
    }

    fn lock_action(&self, reference: &id_type::CustomerId) -> api_locking::LockAction {
        let identity = format!(
            "{}\0{}\0{}",
            self.state.tenant.tenant_id.get_string_repr(),
            self.merchant_id.get_string_repr(),
            reference.get_string_repr()
        );
        lock_action(
            self.state,
            format!(
                "modular_migration_{}",
                blake3::hash(identity.as_bytes()).to_hex()
            ),
        )
    }

    fn service_prefix(&self) -> String {
        self.state
            .conf
            .micro_services
            .payment_methods_prefix
            .0
            .clone()
    }
}

#[async_trait::async_trait]
impl CustomerBackend for ServiceBackend<'_> {
    async fn attempt(&self, input: &PreparedInput) -> CustomerResult<Option<CustomerAttempt>> {
        let value: Option<String> = self
            .redis()?
            .get_key(&self.journal_key(input))
            .await
            .map_err(|_| ErrorCode::CustomerJournalUnavailable)?;
        value
            .map(|value| {
                serde_json::from_str::<CustomerAttempt>(&value)
                    .ok()
                    .filter(|attempt| {
                        attempt.customer_id.as_ref().is_none_or(|id| {
                            card_migration::is_modular_id(id.get_string_repr(), "cus")
                        })
                    })
                    .ok_or(ErrorCode::CustomerJournalUnavailable)
            })
            .transpose()
    }

    async fn remember(
        &self,
        input: &PreparedInput,
        attempt: CustomerAttempt,
    ) -> CustomerResult<()> {
        let value =
            serde_json::to_string(&attempt).map_err(|_| ErrorCode::CustomerJournalUnavailable)?;
        // Outlives the lock, so that resumes reconcile older create attempts.
        self.redis()?
            .set_key_with_expiry(
                &self.journal_key(input),
                value,
                CUSTOMER_MARKER_TTL_IN_SECONDS,
            )
            .await
            .map_err(|_| ErrorCode::CustomerJournalUnavailable)
    }

    async fn forget(&self, input: &PreparedInput) -> CustomerResult<()> {
        self.redis()?
            .delete_key(&self.journal_key(input))
            .await
            .map(|_| ())
            .map_err(|_| ErrorCode::CustomerJournalUnavailable)
    }

    async fn set_connector_customer(
        &self,
        customer_id: &id_type::GlobalCustomerId,
        connector: &id_type::MerchantConnectorAccountId,
        connector_customer_id: &str,
    ) -> CustomerResult<()> {
        // Modular customers share the customers table, keyed by their generated ID.
        let customer_id = id_type::CustomerId::try_from(customer_id.clone())
            .map_err(|_| ErrorCode::CustomerResponseInvalid)?;
        customers_core::sync_connector_customer_for_migrated_customer(
            self.state,
            self.platform,
            Some(customer_id),
            Some(vec![domain_payment_methods::ConnectorCustomerDetails {
                connector_customer_id: connector_customer_id.to_owned(),
                merchant_connector_id: connector.clone(),
            }]),
        )
        .await
        .map_err(|_| ErrorCode::CardConnectorDetailsFailed)
    }

    async fn lock(&self, reference: &id_type::CustomerId) -> CustomerResult<()> {
        // Ownership was verified in `init`; only expiry can change during the batch.
        validate_key_expiry(self.expires_at, date_time::now())?;
        self.lock_action(reference)
            .perform_locking_action(self.state, self.merchant_id.clone())
            .await
            .map_err(|_| ErrorCode::CustomerLockUnavailable)
    }

    async fn unlock(&self, reference: &id_type::CustomerId) -> CustomerResult<()> {
        self.lock_action(reference)
            .free_lock_action(self.state, self.merchant_id.clone())
            .await
            .map_err(|_| ErrorCode::CustomerLockUnavailable)
    }

    async fn list(
        &self,
        input: &PreparedInput,
    ) -> CustomerResult<Vec<customers::CustomerResponse>> {
        let headers = customer_headers(self.api_key, &input.profile_id);
        customers::ListCustomers::call(
            self.state,
            &client::PaymentMethodClient::new(
                &self.state.conf.micro_services.payment_methods_base_url,
                &headers,
                &self.state.conf.trace_header.header_name,
            ),
            customers::ListCustomersV1Request {
                merchant_reference_id: input.customer.merchant_reference_id.clone(),
                // Two are enough to detect duplicate references.
                limit: 2,
                modular_service_prefix: self.service_prefix(),
            },
        )
        .await
        .map(|customers::ListCustomersResponse(customers)| customers)
        .map_err(|error| customer_error(error, ErrorCode::CustomerServiceUnavailable))
    }

    async fn create(&self, input: &PreparedInput) -> CustomerResult<customers::CustomerResponse> {
        let headers = customer_headers(self.api_key, &input.profile_id);
        customers::CreateCustomer::call(
            self.state,
            &client::PaymentMethodClient::new(
                &self.state.conf.micro_services.payment_methods_base_url,
                &headers,
                &self.state.conf.trace_header.header_name,
            ),
            customers::CreateCustomerV1Request {
                customer: input.customer.clone(),
                modular_service_prefix: self.service_prefix(),
            },
        )
        .await
        .map_err(|error| customer_error(error, ErrorCode::CustomerInputInvalid))
    }
}
