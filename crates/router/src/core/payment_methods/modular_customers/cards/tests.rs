//! Card storage relies on the modular service's fingerprint dedup: create once per row,
//! serialize per customer, keep the lock only while the outcome is unknown.
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use super::*;

const BUDGET: Duration = Duration::from_secs(5);

pub(crate) fn stored() -> StoredCard {
    StoredCard {
        payment_method_id: "0a_pm_01926c58bc6e77c09e809964e72af8c8".to_string(),
    }
}

/// Each create takes the next queued result; the last one repeats. An update stores what it is
/// sent, unless a failure is queued for it.
#[derive(Clone, Default)]
pub(crate) struct FakeCards {
    results: Arc<Mutex<VecDeque<CardResult<StoredCard>>>>,
    creates: Arc<AtomicUsize>,
    locked: Arc<AtomicBool>,
    unlock_fails: Arc<AtomicBool>,
    create_is_slow: Arc<AtomicBool>,
    updates: Arc<Mutex<Vec<update::UpdatePaymentMethodV1Payload>>>,
    update_failures: Arc<Mutex<VecDeque<ErrorCode>>>,
    update_is_slow: Arc<AtomicBool>,
}

impl FakeCards {
    pub(crate) fn new(results: Vec<CardResult<StoredCard>>) -> Self {
        Self {
            results: Arc::new(Mutex::new(results.into())),
            ..Default::default()
        }
    }

    pub(crate) fn creates(&self) -> usize {
        self.creates.load(Ordering::SeqCst)
    }

    pub(crate) fn updates(&self) -> serde_json::Value {
        serde_json::to_value(&*self.updates.lock().expect("updates")).expect("payloads")
    }

    pub(crate) fn update_count(&self) -> usize {
        self.updates.lock().expect("updates").len()
    }

    pub(crate) fn fail_next_update(&self, code: ErrorCode) {
        self.update_failures
            .lock()
            .expect("update failures")
            .push_back(code);
    }

    pub(crate) fn slow_updates(&self, slow: bool) {
        self.update_is_slow.store(slow, Ordering::SeqCst);
    }

    fn is_locked(&self) -> bool {
        self.locked.load(Ordering::SeqCst)
    }

    /// Simulates the Redis lock expiring after an unknown outcome.
    pub(crate) fn expire_lock(&self) {
        self.locked.store(false, Ordering::SeqCst);
    }
}

#[async_trait::async_trait]
impl CardBackend for FakeCards {
    async fn lock(&self, _: &str) -> CardResult<()> {
        self.locked
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .map(|_| ())
            .map_err(|_| ErrorCode::CardLockUnavailable)
    }
    async fn unlock(&self, _: &str) -> CardResult<()> {
        if self.unlock_fails.load(Ordering::SeqCst) {
            Err(ErrorCode::CardLockUnavailable)
        } else {
            self.expire_lock();
            Ok(())
        }
    }
    async fn create(
        &self,
        _: &id_type::ProfileId,
        _: &id_type::GlobalCustomerId,
        _: &card_migration::MigrationCardInput,
    ) -> CardResult<StoredCard> {
        self.creates.fetch_add(1, Ordering::SeqCst);
        if self.create_is_slow.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
        let mut results = self.results.lock().expect("results");
        if results.len() > 1 {
            results.pop_front()
        } else {
            results.front().cloned()
        }
        .expect("unexpected card create")
    }
    async fn update(
        &self,
        _: &id_type::ProfileId,
        payment_method_id: &str,
        payload: &update::UpdatePaymentMethodV1Payload,
    ) -> CardResult<StoredDetails> {
        assert_eq!(payment_method_id, stored().payment_method_id);
        self.updates.lock().expect("updates").push(payload.clone());
        if self.update_is_slow.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
        let failure = self
            .update_failures
            .lock()
            .expect("update failures")
            .pop_front();
        failure.map_or(
            Ok(StoredDetails {
                network_transaction_id: payload.network_transaction_id.is_some(),
                connector_token: payload.connector_token_details.is_some(),
            }),
            Err,
        )
    }
}

fn card() -> card_migration::MigrationCardInput {
    let record: api_models::payment_methods::PaymentMethodRecord =
        serde_json::from_value(serde_json::json!({
            "customer_id": "45630_user_one", "name": "Customer Name", "email": "customer@example.com",
            "raw_card_number": "4242424242424242", "card_expiry_month": "7", "card_expiry_year": "35",
            "payment_method": "card", "payment_method_type": "credit"
        }))
        .expect("fixture");
    card_migration::MigrationCardInput::try_from(&record).expect("card")
}

fn customer(suffix: char) -> id_type::GlobalCustomerId {
    id_type::GlobalCustomerId::new_unchecked(format!("0a_cus_{}", suffix.to_string().repeat(32)))
}

fn profile() -> id_type::ProfileId {
    id_type::ProfileId::try_from(std::borrow::Cow::from("pro_one")).expect("profile")
}

fn merchant() -> id_type::MerchantId {
    id_type::MerchantId::try_from(std::borrow::Cow::from("merchant_one")).expect("merchant")
}

fn tenant(id: &str) -> id_type::TenantId {
    id_type::TenantId::try_from_string(id.to_string()).expect("tenant")
}

async fn run_within(cards: &FakeCards, budget: Duration) -> CardResult<StoredCard> {
    store(cards, "lock", &profile(), &customer('a'), &card(), budget).await
}

async fn run(cards: &FakeCards) -> CardResult<StoredCard> {
    run_within(cards, BUDGET).await
}

#[tokio::test]
async fn stored_card_is_created_once_and_releases_the_lock() {
    let cards = FakeCards::new(vec![Ok(stored())]);
    assert_eq!(run(&cards).await, Ok(stored()));
    assert_eq!(cards.creates(), 1);
    assert!(!cards.is_locked());
}

#[tokio::test]
async fn repeated_card_is_sent_again_and_the_service_returns_the_same_method() {
    // The modular create path deduplicates by fingerprint; migration keeps no local cache.
    let cards = FakeCards::new(vec![Ok(stored())]);
    assert_eq!(run(&cards).await, Ok(stored()));
    assert_eq!(run(&cards).await, Ok(stored()));
    assert_eq!(cards.creates(), 2);
}

#[tokio::test]
async fn unlock_failure_keeps_the_stored_card() {
    let cards = FakeCards::new(vec![Ok(stored())]);
    cards.unlock_fails.store(true, Ordering::SeqCst);
    assert_eq!(run(&cards).await, Ok(stored()));
    assert!(cards.is_locked());
}

#[tokio::test]
async fn definite_rejections_release_the_lock_and_can_be_retried() {
    for (code, retryable) in [
        (ErrorCode::CardAuthRejected, true),
        (ErrorCode::CardInputInvalid, false),
    ] {
        let cards = FakeCards::new(vec![Err(code), Ok(stored())]);
        assert_eq!(run(&cards).await, Err(code));
        assert!(!cards.is_locked(), "lock kept after {code}");
        assert!(!code.is_outcome_uncertain());
        assert_eq!(code.is_retryable(), retryable);
        assert_eq!(run(&cards).await, Ok(stored()));
    }
}

#[tokio::test]
async fn unknown_outcome_keeps_the_lock_until_it_expires() {
    for code in [
        ErrorCode::CardStorageUncertain,
        ErrorCode::CardResponseInvalid,
    ] {
        let cards = FakeCards::new(vec![Err(code), Ok(stored())]);
        assert_eq!(run(&cards).await, Err(code));
        assert!(cards.is_locked(), "lock released after {code}");
        assert!(code.is_outcome_uncertain());
        // An immediate retry cannot race the in-flight create.
        assert_eq!(run(&cards).await, Err(ErrorCode::CardLockUnavailable));
        assert_eq!(cards.creates(), 1);
        // After expiry the retry is deduplicated by the service.
        cards.expire_lock();
        assert_eq!(run(&cards).await, Ok(stored()));
    }
    assert!(ErrorCode::CardStorageUncertain.is_retryable());
    assert!(!ErrorCode::CardResponseInvalid.is_retryable());
}

#[tokio::test]
async fn timeout_after_the_create_is_uncertain_and_keeps_the_lock() {
    let cards = FakeCards::new(vec![Ok(stored())]);
    cards.create_is_slow.store(true, Ordering::SeqCst);
    assert_eq!(
        run_within(&cards, Duration::from_millis(50)).await,
        Err(ErrorCode::CardStorageUncertain)
    );
    assert!(cards.is_locked());
    cards.create_is_slow.store(false, Ordering::SeqCst);
    cards.expire_lock();
    assert_eq!(run(&cards).await, Ok(stored()));
}

#[tokio::test]
async fn busy_lock_prevents_the_create() {
    let cards = FakeCards::new(vec![Ok(stored())]);
    assert_eq!(cards.lock("lock").await, Ok(()));
    assert_eq!(run(&cards).await, Err(ErrorCode::CardLockUnavailable));
    assert_eq!(cards.creates(), 0);
    assert!(cards.is_locked());
    let code = ErrorCode::CardLockUnavailable;
    assert!(!code.is_outcome_uncertain() && code.is_retryable());
    cards.expire_lock();
    assert_eq!(run(&cards).await, Ok(stored()));
}

#[test]
fn upstream_statuses_are_classified() {
    let classify = |status: u16| {
        card_error(micro_service::MicroserviceClientError {
            operation: "create".to_string(),
            kind: micro_service::MicroserviceClientErrorKind::Upstream {
                status,
                body: "must never be returned".to_string(),
            },
        })
    };
    for status in [401, 403] {
        assert_eq!(classify(status), ErrorCode::CardAuthRejected);
    }
    for status in [400, 404, 422] {
        assert_eq!(classify(status), ErrorCode::CardInputInvalid, "{status}");
    }
    for status in [408, 409, 425, 429, 500, 502, 503, 504] {
        assert_eq!(
            classify(status),
            ErrorCode::CardStorageUncertain,
            "{status}"
        );
    }
}

#[test]
fn lock_key_and_operation_id_carry_no_card_data() {
    let mid = merchant();
    let tid = tenant("tenant");
    // Same customer, any card: one lock. The key depends only on tenant, merchant and customer.
    let key = lock_key(&tid, &mid, &customer('a'));
    assert_eq!(key, lock_key(&tid, &mid, &customer('a')));
    assert_ne!(key, lock_key(&tid, &mid, &customer('b')));
    assert_ne!(key, lock_key(&tenant("other"), &mid, &customer('a')));
    assert!(key.starts_with("modular_migration_card_") && !key.contains("4242"));

    let pm = stored().payment_method_id;
    let id = operation_id(&tid, &mid, &customer('a'), &pm);
    // Same format callers already validate: MODULAR_CARD_MIGRATION_ + 64 lowercase hex.
    let hex = id.strip_prefix("MODULAR_CARD_MIGRATION_").expect("prefix");
    assert!(
        hex.len() == 64
            && hex
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    );
    assert_eq!(id, operation_id(&tid, &mid, &customer('a'), &pm));
    assert_ne!(id, operation_id(&tid, &mid, &customer('b'), &pm));
    assert_ne!(
        id,
        operation_id(
            &tid,
            &mid,
            &customer('a'),
            "0a_pm_ffffffffffffffffffffffffffffffff"
        )
    );
}

#[test]
fn operation_ids_did_not_change_for_callers() {
    // The tool stores these IDs, so the same card must keep the same ID across releases.
    let scope = format!(
        "card-migration-v2\0tenant\0merchant_one\0{}\0{}",
        customer('a').get_string_repr(),
        stored().payment_method_id
    );
    assert_eq!(
        operation_id(
            &tenant("tenant"),
            &merchant(),
            &customer('a'),
            &stored().payment_method_id
        ),
        format!(
            "MODULAR_CARD_MIGRATION_{}",
            blake3::hash(scope.as_bytes()).to_hex()
        )
    );
}

#[test]
fn error_codes_are_stable() {
    // The migration tool matches on these strings.
    let codes = [
        (
            ErrorCode::CustomerInputInvalid,
            "migration_customer_input_invalid",
        ),
        (
            ErrorCode::CustomerKeyRejected,
            "migration_customer_key_rejected",
        ),
        (
            ErrorCode::CustomerKeyExpired,
            "migration_customer_key_expired",
        ),
        (
            ErrorCode::CustomerProfileInvalid,
            "migration_customer_profile_invalid",
        ),
        (
            ErrorCode::CustomerReferenceAmbiguous,
            "migration_customer_reference_ambiguous",
        ),
        (
            ErrorCode::CustomerResponseInvalid,
            "migration_customer_response_invalid",
        ),
        (
            ErrorCode::CustomerServiceUnavailable,
            "migration_customer_service_unavailable",
        ),
        (
            ErrorCode::CustomerCreationUncertain,
            "migration_customer_creation_uncertain",
        ),
        (
            ErrorCode::CustomerLockUnavailable,
            "migration_customer_lock_unavailable",
        ),
        (
            ErrorCode::CustomerJournalUnavailable,
            "migration_customer_journal_unavailable",
        ),
        (ErrorCode::CardInputInvalid, "migration_card_input_invalid"),
        (
            ErrorCode::CardInputUnsupported,
            "migration_card_input_unsupported",
        ),
        (
            ErrorCode::CardSubtypeUnavailable,
            "migration_card_subtype_unavailable",
        ),
        (
            ErrorCode::CardResponseInvalid,
            "migration_card_response_invalid",
        ),
        (
            ErrorCode::CardStorageUncertain,
            "migration_card_storage_uncertain",
        ),
        (
            ErrorCode::CardLockUnavailable,
            "migration_card_lock_unavailable",
        ),
        (ErrorCode::CardAuthRejected, "migration_card_auth_rejected"),
        (
            ErrorCode::CardTokenConnectorInvalid,
            "migration_card_token_connector_invalid",
        ),
        (
            ErrorCode::CardConnectorDetailsFailed,
            "migration_card_connector_details_failed",
        ),
    ];
    for (code, text) in codes {
        assert_eq!(code.to_string(), text);
        assert_eq!(
            serde_json::to_value(code).expect("code"),
            serde_json::json!(text)
        );
    }
}

// ---- Network transaction ID and connector token ----

fn payload(details: serde_json::Value) -> update::UpdatePaymentMethodV1Payload {
    let record: api_models::payment_methods::PaymentMethodRecord =
        serde_json::from_value(serde_json::json!({
            "customer_id": "45630_user_one", "raw_card_number": "4242424242424242",
            "card_expiry_month": "7", "card_expiry_year": "35", "payment_method_type": "credit",
            "original_transaction_id": details.get("ntid"),
            "payment_instrument_id": details.get("token"),
            "connector_customer_id": details.get("customer"),
        }))
        .expect("fixture");
    card_migration::MigrationCardInput::try_from(&record)
        .expect("card")
        .connector_details
        .update_payload(Some(&mca()))
        .expect("update")
}

fn mca() -> id_type::MerchantConnectorAccountId {
    id_type::MerchantConnectorAccountId::wrap("mca_one".to_string()).expect("connector")
}

fn updated(body: serde_json::Value) -> update::UpdatePaymentMethodResponse {
    let mut response = serde_json::json!({
        "id": stored().payment_method_id, "merchant_id": "merchant_one",
        "customer_id": "0a_cus_01926c58bc6e77c09e809964e72af8c8",
        "payment_method_type": "card", "payment_method_subtype": "credit"
    });
    response
        .as_object_mut()
        .expect("response")
        .extend(body.as_object().expect("body").clone());
    serde_json::from_value(response).expect("update response")
}

fn stored_token(token: &str, customer: &str, status: &str) -> serde_json::Value {
    serde_json::json!([{
        "connector_id": "mca_one", "token_type": "multi_use", "status": status,
        "connector_token_request_reference_id": null, "original_payment_authorized_amount": null,
        "original_payment_authorized_currency": null, "metadata": null,
        "connector_customer_id": customer, "token": token
    }])
}

async fn run_details(
    cards: &FakeCards,
    payload: Option<update::UpdatePaymentMethodV1Payload>,
    budget: Duration,
) -> CardResult<StoredDetails> {
    store_details(
        cards,
        &profile(),
        &stored().payment_method_id,
        payload,
        budget,
    )
    .await
}

#[tokio::test]
async fn a_card_without_details_makes_no_update_call() {
    let cards = FakeCards::new(vec![]);
    assert_eq!(
        run_details(&cards, None, BUDGET).await,
        Ok(StoredDetails::default())
    );
    assert_eq!(cards.update_count(), 0);
}

#[tokio::test]
async fn a_slow_update_times_out_as_a_retryable_failure() {
    let cards = FakeCards::new(vec![]);
    cards.slow_updates(true);
    let details = payload(serde_json::json!({ "ntid": "123456789012345" }));
    let code = run_details(&cards, Some(details), Duration::from_millis(50))
        .await
        .expect_err("timeout");
    assert_eq!(code, ErrorCode::CardConnectorDetailsFailed);
    assert!(code.is_retryable() && !code.is_outcome_uncertain());
}

#[test]
fn details_count_as_stored_only_when_the_service_returns_what_was_sent() {
    let both = payload(serde_json::json!({
        "ntid": "123456789012345", "token": "pm_one", "customer": "cus_one"
    }));
    let confirmed = updated(serde_json::json!({
        "network_transaction_id": "123456789012345",
        "connector_tokens": stored_token("pm_one", "cus_one", "active")
    }));
    assert_eq!(
        confirm_details(&both, &confirmed),
        Ok(StoredDetails {
            network_transaction_id: true,
            connector_token: true
        })
    );
    let ntid_only = payload(serde_json::json!({ "ntid": "123456789012345" }));
    assert_eq!(
        confirm_details(&ntid_only, &confirmed),
        Ok(StoredDetails {
            network_transaction_id: true,
            connector_token: false
        })
    );
    for response in [
        serde_json::json!({ "connector_tokens": stored_token("pm_one", "cus_one", "active") }),
        serde_json::json!({
            "network_transaction_id": "other",
            "connector_tokens": stored_token("pm_one", "cus_one", "active")
        }),
        serde_json::json!({ "network_transaction_id": "123456789012345" }),
        serde_json::json!({
            "network_transaction_id": "123456789012345",
            "connector_tokens": stored_token("pm_other", "cus_one", "active")
        }),
        serde_json::json!({
            "network_transaction_id": "123456789012345",
            "connector_tokens": stored_token("pm_one", "cus_other", "active")
        }),
        serde_json::json!({
            "network_transaction_id": "123456789012345",
            "connector_tokens": stored_token("pm_one", "cus_one", "inactive")
        }),
    ] {
        assert_eq!(
            confirm_details(&both, &updated(response.clone())),
            Err(ErrorCode::CardConnectorDetailsFailed),
            "{response}"
        );
    }
}
