//! Synthetic backends exercise validation, locks, markers, ordering and recovery.
use std::{
    ops::Deref,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use super::{
    cards::tests::{stored, FakeCards},
    *,
};

mod service;

const BUDGET: Duration = Duration::from_secs(5);
/// Short budget for the timeout tests; the delayed call takes much longer.
const SHORT_BUDGET: Duration = Duration::from_millis(50);
const SLOW_CALL: Duration = Duration::from_secs(60);

// Preserve JSON indexing's missing-field-as-null behavior using checked access.
fn json_at(value: &serde_json::Value, pointer: &str) -> serde_json::Value {
    value.pointer(pointer).cloned().unwrap_or_default()
}

fn merchant(id: &str) -> id_type::MerchantId {
    id_type::MerchantId::wrap(id.to_string()).expect("test merchant")
}

fn tenant(id: &str) -> id_type::TenantId {
    id_type::TenantId::try_from_string(id.to_string()).expect("test tenant")
}

fn profile(id: &str) -> id_type::ProfileId {
    id_type::ProfileId::try_from(std::borrow::Cow::Owned(id.to_string())).expect("test profile")
}

fn reference(id: &str) -> id_type::CustomerId {
    id_type::CustomerId::wrap(id.to_string()).expect("test reference")
}

fn mca(id: &str) -> id_type::MerchantConnectorAccountId {
    id_type::MerchantConnectorAccountId::wrap(id.to_string()).expect("test MCA")
}

fn record() -> pm_api::PaymentMethodRecord {
    serde_json::from_value(serde_json::json!({
        "customer_id": "45630_user_one", "name": " Customer Name ",
        "email": "customer@example.com", "card_holder_name": "Different Cardholder",
        "merchant_connector_ids": "mca_one", "line_number": 1,
        "raw_card_number": "4242424242424242", "card_expiry_month": "12", "card_expiry_year": "2099"
    }))
    .expect("test record")
}

fn input() -> PreparedInput {
    PreparedInput {
        line_number: 1,
        profile_id: profile("pro_one"),
        customer: customer_request(&record(), &merchant("merchant_one")).expect("customer"),
        card: card_migration::MigrationCardInput::try_from(&record()).expect("card"),
    }
}

fn customer(id: &str, reference: &str) -> customers::CustomerResponse {
    let response: customers::ModularCustomerResponse = serde_json::from_value(serde_json::json!({
        "id": id, "merchant_reference_id": reference,
        "name": "Customer Name", "email": "customer@example.com"
    }))
    .expect("modular response");
    customers::CustomerResponse::try_from(response).expect("modular customer")
}

fn response() -> customers::CustomerResponse {
    customer("0a_cus_01926c58bc6e77c09e809964e72af8c8", "45630_user_one")
}

fn other_customer() -> customers::CustomerResponse {
    customer("0a_cus_ffffffffffffffffffffffffffffffff", "45630_user_one")
}

#[derive(Default)]
struct FakeState {
    /// Each list call takes the next result; an unexpected call fails the test.
    lists: Mutex<collections::VecDeque<CustomerResult<Vec<customers::CustomerResponse>>>>,
    create_result: Mutex<Option<CustomerResult<customers::CustomerResponse>>>,
    creates: AtomicUsize,
    locked: AtomicBool,
    releases: AtomicUsize,
    unlock_fails: AtomicBool,
    marker: Mutex<Option<CustomerAttempt>>,
    marker_writes: AtomicUsize,
    /// Marker write that fails, counted from 1.
    marker_fails_at: AtomicUsize,
    list_is_slow: AtomicBool,
    create_is_slow: AtomicBool,
    marker_is_slow: AtomicBool,
}

#[derive(Clone)]
struct FakeBackend(Arc<FakeState>);

impl Deref for FakeBackend {
    type Target = FakeState;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl FakeBackend {
    fn new(
        lists: Vec<CustomerResult<Vec<customers::CustomerResponse>>>,
        create_result: CustomerResult<customers::CustomerResponse>,
    ) -> Self {
        Self(Arc::new(FakeState {
            lists: Mutex::new(lists.into()),
            create_result: Mutex::new(Some(create_result)),
            ..Default::default()
        }))
    }

    fn creates(&self) -> usize {
        self.creates.load(Ordering::SeqCst)
    }

    fn is_locked(&self) -> bool {
        self.locked.load(Ordering::SeqCst)
    }

    fn marker(&self) -> Option<CustomerAttempt> {
        self.marker.lock().expect("marker").clone()
    }

    fn marked_customer(&self) -> Option<id_type::GlobalCustomerId> {
        self.marker().and_then(|marker| marker.customer_id)
    }

    fn set_create_result(&self, result: CustomerResult<customers::CustomerResponse>) {
        *self.create_result.lock().expect("result") = Some(result);
    }

    /// Simulates the Redis expiry of the lock and of the marker.
    fn expire_lock(&self) {
        self.locked.store(false, Ordering::SeqCst);
    }

    fn expire_marker(&self) {
        *self.marker.lock().expect("marker") = None;
    }

    async fn resolve(&self) -> CustomerResult<(customers::CustomerResponse, bool)> {
        resolve_customer(self, &input(), BUDGET).await
    }

    async fn resolve_error(&self) -> ErrorCode {
        self.resolve().await.map(|_| ()).expect_err("unresolved")
    }
}

#[async_trait::async_trait]
impl CustomerBackend for FakeBackend {
    async fn attempt(&self, _: &PreparedInput) -> CustomerResult<Option<CustomerAttempt>> {
        Ok(self.marker())
    }
    async fn remember(&self, _: &PreparedInput, attempt: CustomerAttempt) -> CustomerResult<()> {
        let write = self.marker_writes.fetch_add(1, Ordering::SeqCst) + 1;
        if write == self.marker_fails_at.load(Ordering::SeqCst) {
            Err(ErrorCode::CustomerJournalUnavailable)
        } else {
            *self.marker.lock().expect("marker") = Some(attempt);
            if self.marker_is_slow.load(Ordering::SeqCst) {
                tokio::time::sleep(SLOW_CALL).await;
            }
            Ok(())
        }
    }
    async fn forget(&self, _: &PreparedInput) -> CustomerResult<()> {
        self.expire_marker();
        Ok(())
    }
    async fn lock(&self, _: &id_type::CustomerId) -> CustomerResult<()> {
        self.locked
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .map(|_| ())
            .map_err(|_| ErrorCode::CustomerLockUnavailable)
    }
    async fn unlock(&self, _: &id_type::CustomerId) -> CustomerResult<()> {
        if self.unlock_fails.load(Ordering::SeqCst) {
            Err(ErrorCode::CustomerLockUnavailable)
        } else {
            self.expire_lock();
            self.releases.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }
    async fn list(&self, _: &PreparedInput) -> CustomerResult<Vec<customers::CustomerResponse>> {
        tokio::task::yield_now().await;
        if self.list_is_slow.load(Ordering::SeqCst) {
            tokio::time::sleep(SLOW_CALL).await;
        }
        self.lists
            .lock()
            .expect("lists")
            .pop_front()
            .expect("unexpected list call")
    }
    async fn create(&self, _: &PreparedInput) -> CustomerResult<customers::CustomerResponse> {
        self.creates.fetch_add(1, Ordering::SeqCst);
        if self.create_is_slow.load(Ordering::SeqCst) {
            tokio::time::sleep(SLOW_CALL).await;
        }
        self.create_result
            .lock()
            .expect("result")
            .clone()
            .expect("create result")
    }
}

async fn migrate<B: CustomerBackend, C: cards::CardBackend>(
    customers: B,
    cards: C,
    rows: Vec<PreparedRow>,
) -> serde_json::Value {
    migrate_within(customers, cards, rows, None, BUDGET).await
}

async fn migrate_within<B: CustomerBackend, C: cards::CardBackend>(
    customers: B,
    cards: C,
    rows: Vec<PreparedRow>,
    token_connector: Option<id_type::MerchantConnectorAccountId>,
    budget: Duration,
) -> serde_json::Value {
    let migrator = Migrator {
        customers,
        cards,
        tenant_id: &tenant("tenant"),
        merchant_id: &merchant("merchant_one"),
        token_connector,
        budget,
    };
    serde_json::to_value(finish(migrator.migrate(rows).await)).expect("results")
}

// ---- Customer lock: status, release and retry for every outcome ----

#[tokio::test]
async fn busy_lock_is_retryable_and_sends_nothing() {
    let backend = FakeBackend::new(vec![Ok(vec![]), Ok(vec![response()])], Ok(response()));
    backend.locked.store(true, Ordering::SeqCst);
    let code = backend.resolve_error().await;
    assert_eq!(code, ErrorCode::CustomerLockUnavailable);
    assert!(code.is_retryable() && !code.is_outcome_uncertain());
    assert_eq!(backend.creates(), 0);
    // The lock belongs to someone else and must not be released here.
    assert!(backend.is_locked());
    backend.expire_lock();
    assert!(backend.resolve().await.is_ok());
    assert_eq!(backend.creates(), 1);
}

#[tokio::test]
async fn waiting_for_the_lock_does_not_use_the_budget() {
    struct SlowLock(FakeBackend);
    #[async_trait::async_trait]
    impl CustomerBackend for SlowLock {
        async fn lock(&self, reference: &id_type::CustomerId) -> CustomerResult<()> {
            tokio::time::sleep(SHORT_BUDGET * 3).await;
            self.0.lock(reference).await
        }
        async fn unlock(&self, reference: &id_type::CustomerId) -> CustomerResult<()> {
            self.0.unlock(reference).await
        }
        async fn list(
            &self,
            input: &PreparedInput,
        ) -> CustomerResult<Vec<customers::CustomerResponse>> {
            self.0.list(input).await
        }
        async fn create(
            &self,
            input: &PreparedInput,
        ) -> CustomerResult<customers::CustomerResponse> {
            self.0.create(input).await
        }
        async fn attempt(&self, input: &PreparedInput) -> CustomerResult<Option<CustomerAttempt>> {
            self.0.attempt(input).await
        }
        async fn remember(
            &self,
            input: &PreparedInput,
            attempt: CustomerAttempt,
        ) -> CustomerResult<()> {
            self.0.remember(input, attempt).await
        }
        async fn forget(&self, input: &PreparedInput) -> CustomerResult<()> {
            self.0.forget(input).await
        }
    }
    let backend = FakeBackend::new(vec![Ok(vec![]), Ok(vec![response()])], Ok(response()));
    let resolved = resolve_customer(&SlowLock(backend), &input(), SHORT_BUDGET).await;
    assert!(resolved.is_ok());
}

#[tokio::test]
async fn timeout_before_the_create_is_not_uncertain_and_releases_the_lock() {
    for (slow_lookup, expected) in [
        (true, ErrorCode::CustomerServiceUnavailable),
        (false, ErrorCode::CustomerJournalUnavailable),
    ] {
        let lists = if slow_lookup {
            vec![Ok(vec![]), Ok(vec![response()])]
        } else {
            vec![Ok(vec![]), Ok(vec![]), Ok(vec![response()])]
        };
        let backend = FakeBackend::new(lists, Ok(response()));
        let slow_call = if slow_lookup {
            &backend.list_is_slow
        } else {
            &backend.marker_is_slow
        };
        slow_call.store(true, Ordering::SeqCst);
        let code = resolve_customer(&backend, &input(), SHORT_BUDGET)
            .await
            .map(|_| ())
            .expect_err("timeout");
        assert_eq!(code, expected);
        assert!(code.is_retryable() && !code.is_outcome_uncertain());
        assert_eq!(backend.creates(), 0);
        assert!(!backend.is_locked(), "lock kept after {code}");
        // A marker left behind would block every retry, although nothing was sent.
        assert!(backend.marker().is_none(), "marker kept after {code}");

        slow_call.store(false, Ordering::SeqCst);
        assert!(backend.resolve().await.expect("retry").1);
        assert_eq!(backend.creates(), 1);
    }
}

#[tokio::test]
async fn timeout_after_the_create_is_uncertain_and_keeps_lock_and_marker() {
    let backend = FakeBackend::new(vec![Ok(vec![]), Ok(vec![response()])], Ok(response()));
    backend.create_is_slow.store(true, Ordering::SeqCst);
    let code = resolve_customer(&backend, &input(), SHORT_BUDGET)
        .await
        .map(|_| ())
        .expect_err("timeout");
    assert_eq!(code, ErrorCode::CustomerCreationUncertain);
    assert!(code.is_retryable() && code.is_outcome_uncertain());
    assert!(backend.is_locked() && backend.marker().is_some());

    // An immediate retry cannot race the request that may still be running.
    assert_eq!(
        backend.resolve_error().await,
        ErrorCode::CustomerLockUnavailable
    );
    // Later the customer is found and reused, without a second create.
    backend.expire_lock();
    let (found, created) = backend.resolve().await.expect("reconciled");
    assert_eq!((found.id, created), (response().id, false));
    assert_eq!(backend.creates(), 1);
}

#[tokio::test]
async fn unlock_failure_after_success_keeps_the_row_successful() {
    let backend = FakeBackend::new(vec![Ok(vec![]), Ok(vec![response()])], Ok(response()));
    backend.unlock_fails.store(true, Ordering::SeqCst);
    let rows = migrate(
        backend.clone(),
        FakeCards::new(vec![Ok(stored())]),
        vec![Ok(input())],
    )
    .await;
    assert_eq!(json_at(&rows, "/0/migration_status"), "Success");
    assert_eq!(json_at(&rows, "/0/customer_created"), true);
    assert_eq!(json_at(&rows, "/0/errors"), serde_json::json!([]));
    assert!(backend.is_locked());

    // The same holds for a failed row: the real reason is reported, not the unlock failure.
    let backend = FakeBackend::new(
        vec![Err(ErrorCode::CustomerServiceUnavailable)],
        Ok(response()),
    );
    backend.unlock_fails.store(true, Ordering::SeqCst);
    assert_eq!(
        backend.resolve_error().await,
        ErrorCode::CustomerServiceUnavailable
    );
}

#[tokio::test]
async fn refused_create_is_a_normal_failure_and_can_be_retried() {
    let backend = FakeBackend::new(
        vec![Ok(vec![]), Ok(vec![]), Ok(vec![]), Ok(vec![response()])],
        Err(ErrorCode::CustomerInputInvalid),
    );
    let code = backend.resolve_error().await;
    assert_eq!(code, ErrorCode::CustomerInputInvalid);
    assert!(!code.is_retryable() && !code.is_outcome_uncertain());
    assert!(!backend.is_locked() && backend.marker().is_none());
    // Once the data is corrected, the same customer can be created right away.
    backend.set_create_result(Ok(response()));
    assert!(backend.resolve().await.expect("corrected").1);
    assert_eq!(backend.creates(), 2);
}

#[tokio::test]
async fn refused_create_reuses_a_customer_that_exists_after_all() {
    let backend = FakeBackend::new(
        vec![Ok(vec![]), Ok(vec![response()])],
        Err(ErrorCode::CustomerInputInvalid),
    );
    let (found, created) = backend.resolve().await.expect("existing customer");
    assert_eq!((found.id, created), (response().id, false));
    assert!(!backend.is_locked());
    assert_eq!(backend.marked_customer(), Some(response().id));
}

#[tokio::test]
async fn refused_create_with_a_failed_check_is_retryable_but_not_uncertain() {
    let backend = FakeBackend::new(
        vec![Ok(vec![]), Err(ErrorCode::CustomerServiceUnavailable)],
        Err(ErrorCode::CustomerInputInvalid),
    );
    let code = backend.resolve_error().await;
    assert_eq!(code, ErrorCode::CustomerServiceUnavailable);
    assert!(code.is_retryable() && !code.is_outcome_uncertain());
    assert!(!backend.is_locked() && backend.marker().is_none());
}

#[tokio::test]
async fn explicit_customer_auth_rejection_can_retry_after_key_replacement() {
    let backend = FakeBackend::new(
        vec![Ok(vec![]), Ok(vec![]), Ok(vec![response()])],
        Err(ErrorCode::CustomerKeyRejected),
    );
    let code = backend.resolve_error().await;
    assert_eq!(code, ErrorCode::CustomerKeyRejected);
    assert!(!code.is_outcome_uncertain());
    assert!(!backend.is_locked() && backend.marker().is_none());
    backend.set_create_result(Ok(response()));
    assert!(backend.resolve().await.is_ok());
    assert_eq!(backend.creates(), 2);
}

#[test]
fn upstream_statuses_are_classified() {
    let classify = |status: u16| {
        customer_error(
            micro_service::MicroserviceClientError {
                operation: "create".to_string(),
                kind: micro_service::MicroserviceClientErrorKind::Upstream {
                    status,
                    body: "must never be returned".to_string(),
                },
            },
            ErrorCode::CustomerInputInvalid,
        )
    };
    for status in [401, 403] {
        assert_eq!(classify(status), ErrorCode::CustomerKeyRejected);
    }
    for status in [400, 404, 405, 412, 413, 422] {
        assert_eq!(
            classify(status),
            ErrorCode::CustomerInputInvalid,
            "{status}"
        );
    }
    // The outcome of these is unknown: an earlier copy of the request may still be running.
    for status in [408, 409, 425, 429, 500, 502, 503, 504] {
        assert_eq!(
            classify(status),
            ErrorCode::CustomerServiceUnavailable,
            "{status}"
        );
    }
}

// ---- Marker ----

#[test]
fn marker_expires_after_one_day() {
    assert_eq!(CUSTOMER_MARKER_TTL_IN_SECONDS, 86_400);
}

#[tokio::test]
async fn uncertain_retries_never_create_again_or_extend_the_marker() {
    let backend = FakeBackend::new(
        vec![Ok(vec![]); 5],
        Err(ErrorCode::CustomerServiceUnavailable),
    );
    assert_eq!(
        backend.resolve_error().await,
        ErrorCode::CustomerCreationUncertain
    );
    let writes = backend.marker_writes.load(Ordering::SeqCst);
    for _ in 0..3 {
        backend.expire_lock();
        assert_eq!(
            backend.resolve_error().await,
            ErrorCode::CustomerCreationUncertain
        );
        // Nothing was sent by this retry, so the lock is free again.
        assert!(!backend.is_locked());
    }
    assert_eq!(backend.creates(), 1);
    assert_eq!(backend.marker_writes.load(Ordering::SeqCst), writes);
}

#[tokio::test]
async fn expired_marker_checks_the_list_first_and_then_creates_normally() {
    let backend = FakeBackend::new(
        vec![Ok(vec![]), Ok(vec![]), Ok(vec![]), Ok(vec![response()])],
        Err(ErrorCode::CustomerServiceUnavailable),
    );
    assert_eq!(
        backend.resolve_error().await,
        ErrorCode::CustomerCreationUncertain
    );
    backend.expire_lock();
    backend.expire_marker();
    backend.set_create_result(Ok(response()));
    assert!(backend.resolve().await.expect("created").1);
    assert_eq!(backend.creates(), 2);

    // If the old create did land, the list finds it and nothing is created.
    let backend = FakeBackend::new(
        vec![Ok(vec![]), Ok(vec![]), Ok(vec![response()])],
        Err(ErrorCode::CustomerServiceUnavailable),
    );
    assert_eq!(
        backend.resolve_error().await,
        ErrorCode::CustomerCreationUncertain
    );
    backend.expire_lock();
    backend.expire_marker();
    assert!(!backend.resolve().await.expect("reused").1);
    assert_eq!(backend.creates(), 1);
}

#[tokio::test]
async fn customer_journal_failure_prevents_post() {
    let backend = FakeBackend::new(vec![Ok(vec![])], Ok(response()));
    backend.marker_fails_at.store(1, Ordering::SeqCst);
    assert_eq!(
        backend.resolve_error().await,
        ErrorCode::CustomerJournalUnavailable
    );
    assert_eq!(backend.creates(), 0);
    assert!(!backend.is_locked());
}

#[tokio::test]
async fn cancelled_customer_creation_keeps_pending_marker_after_lease_expiry() {
    let backend = FakeBackend::new(vec![Ok(vec![]), Ok(vec![])], Ok(response()));
    backend.create_is_slow.store(true, Ordering::SeqCst);
    let cloned = backend.clone();
    let task = tokio::spawn(async move { cloned.resolve().await });
    while backend.creates() == 0 {
        tokio::task::yield_now().await;
    }
    task.abort();
    let _ = task.await;
    assert!(backend.marker().is_some() && backend.is_locked());
    backend.expire_lock();
    assert_eq!(
        backend.resolve_error().await,
        ErrorCode::CustomerCreationUncertain
    );
    assert_eq!(backend.creates(), 1);
}

#[test]
fn customer_attempt_keys_are_stable_scoped_and_contain_no_reference_or_credentials() {
    let reference = record().customer_id;
    let mid = merchant("merchant_one");
    let key = customer_journal_key(&tenant("tenant_one"), &mid, &reference, &[7; 32]);
    assert_eq!(
        key,
        customer_journal_key(&tenant("tenant_one"), &mid, &reference, &[7; 32])
    );
    assert_ne!(
        key,
        customer_journal_key(&tenant("tenant_two"), &mid, &reference, &[7; 32])
    );
    assert_ne!(
        key,
        customer_journal_key(
            &tenant("tenant_one"),
            &merchant("merchant_two"),
            &reference,
            &[7; 32]
        )
    );
    assert!(!key.contains(reference.get_string_repr()));
    assert!(key.starts_with("MODULAR_CUSTOMER_MIGRATION_"));
}

// ---- Customer resolution ----

#[tokio::test]
async fn existing_customer_is_reused_as_is_even_with_different_details() {
    // The merchant's own integration may already have created the customer by reference.
    let mut renamed = response();
    renamed.name = Some("Another Customer".to_string().into());
    let mut other_email = response();
    other_email.email =
        Some(serde_json::from_value(serde_json::json!("another@example.com")).expect("email"));
    for existing in [response(), renamed, other_email] {
        let backend = FakeBackend::new(vec![Ok(vec![existing.clone()])], Ok(response()));
        let (reused, created) = backend.resolve().await.expect("existing customer");
        assert!(!created);
        assert_eq!(reused.id, existing.id);
        assert_eq!(
            reused.name.map(|name| name.peek().clone()),
            existing.name.map(|name| name.peek().clone())
        );
        assert_eq!(backend.creates(), 0);
        assert_eq!(backend.releases.load(Ordering::SeqCst), 1);
    }
}

#[tokio::test]
async fn new_customer_is_confirmed_after_write() {
    let backend = FakeBackend::new(vec![Ok(vec![]), Ok(vec![response()])], Ok(response()));
    let (customer, created) = backend.resolve().await.expect("new");
    assert_eq!((customer.id, created), (response().id, true));
    assert_eq!(backend.creates(), 1);
    assert_eq!(backend.releases.load(Ordering::SeqCst), 1);
    assert_eq!(backend.marked_customer(), Some(response().id));
}

#[tokio::test]
async fn lost_create_response_is_reconciled_without_a_second_post() {
    let backend = FakeBackend::new(
        vec![Ok(vec![]), Ok(vec![response()])],
        Err(ErrorCode::CustomerServiceUnavailable),
    );
    assert!(!backend.resolve().await.expect("reconciled").1);
    assert_eq!(backend.creates(), 1);
    assert!(!backend.is_locked());
}

#[tokio::test]
async fn customer_journal_failure_after_post_is_uncertain_and_reconciles_without_reposting() {
    let backend = FakeBackend::new(vec![Ok(vec![]), Ok(vec![response()])], Ok(response()));
    backend.marker_fails_at.store(2, Ordering::SeqCst);
    assert_eq!(
        backend.resolve_error().await,
        ErrorCode::CustomerCreationUncertain
    );
    assert!(backend.is_locked());
    backend.expire_lock();
    assert!(backend.resolve().await.is_ok());
    assert_eq!(backend.creates(), 1);
    assert_eq!(backend.marked_customer(), Some(response().id));
}

#[tokio::test]
async fn created_customer_id_survives_delayed_confirmation_and_cannot_be_rebound() {
    let backend = FakeBackend::new(
        vec![Ok(vec![]), Ok(vec![]), Ok(vec![other_customer()])],
        Ok(response()),
    );
    assert_eq!(
        backend.resolve_error().await,
        ErrorCode::CustomerCreationUncertain
    );
    assert_eq!(backend.marked_customer(), Some(response().id));
    backend.expire_lock();
    assert_eq!(
        backend.resolve_error().await,
        ErrorCode::CustomerReferenceAmbiguous
    );
    assert_eq!(backend.creates(), 1);
}

#[tokio::test]
async fn changed_customer_identity_is_rejected_before_card_creation() {
    let backend = FakeBackend::new(
        vec![Ok(vec![response()]), Ok(vec![other_customer()])],
        Ok(response()),
    );
    assert!(backend.resolve().await.is_ok());
    let cards = FakeCards::new(vec![Ok(stored())]);
    let rows = migrate(backend.clone(), cards.clone(), vec![Ok(input())]).await;
    assert_eq!(
        json_at(&rows, "/0/migration_error"),
        "migration_customer_reference_ambiguous"
    );
    assert_eq!(cards.creates(), 0);
    assert_eq!(backend.creates(), 0);
}

#[tokio::test]
async fn ambiguous_reference_is_rejected_without_creation() {
    let backend = FakeBackend::new(vec![Ok(vec![response(), response()])], Ok(response()));
    assert_eq!(
        backend.resolve_error().await,
        ErrorCode::CustomerReferenceAmbiguous
    );
    assert_eq!(backend.creates(), 0);
}

#[tokio::test]
async fn concurrent_resolutions_do_not_create_twice() {
    let backend = FakeBackend::new(vec![Ok(vec![]), Ok(vec![response()])], Ok(response()));
    let (first, second) = tokio::join!(backend.resolve(), backend.resolve());
    assert!(first.is_ok());
    assert_eq!(
        second.map(|_| ()).expect_err("busy"),
        ErrorCode::CustomerLockUnavailable
    );
    assert_eq!(backend.creates(), 1);
}

#[tokio::test]
async fn wrong_reference_response_is_not_accepted() {
    let wrong = customer(
        "0a_cus_01926c58bc6e77c09e809964e72af8c8",
        "another_customer",
    );
    let backend = FakeBackend::new(vec![Ok(vec![wrong.clone()])], Ok(response()));
    assert_eq!(
        backend.resolve_error().await,
        ErrorCode::CustomerResponseInvalid
    );
    assert_eq!(backend.creates(), 0);
    // After a create, a reply or confirmation that does not match leaves the outcome unknown.
    for (lists, created) in [
        (vec![Ok(vec![])], Ok(wrong.clone())),
        (vec![Ok(vec![]), Ok(vec![wrong.clone()])], Ok(response())),
        (vec![Ok(vec![]), Ok(vec![])], Ok(response())),
    ] {
        let backend = FakeBackend::new(lists, created);
        let code = backend.resolve_error().await;
        assert_eq!(code, ErrorCode::CustomerCreationUncertain);
        assert!(backend.is_locked() && backend.marker().is_some());
        assert_eq!(
            backend.resolve_error().await,
            ErrorCode::CustomerLockUnavailable
        );
        assert_eq!(backend.creates(), 1);
    }
}

// ---- Request and row validation ----

#[test]
fn merchant_key_owner_and_expiry_are_enforced() {
    let now = date_time::now();
    let mid = merchant("merchant_one");
    assert_eq!(validate_key_owner(&mid, &mid), Ok(()));
    assert_eq!(
        validate_key_owner(&merchant("merchant_two"), &mid),
        Err(ErrorCode::CustomerKeyRejected)
    );
    assert_eq!(
        validate_key_expiry(Some(now + time::Duration::hours(1)), now),
        Ok(())
    );
    for expired in [now, now - time::Duration::seconds(1)] {
        assert_eq!(
            validate_key_expiry(Some(expired), now),
            Err(ErrorCode::CustomerKeyExpired)
        );
    }
    assert_eq!(
        validate_key_expiry(None, now),
        Err(ErrorCode::CustomerKeyRejected)
    );
}

#[test]
fn request_errors_contain_only_the_stable_code() {
    let error = serde_json::to_value(request_error(ErrorCode::CustomerKeyRejected).to_string());
    assert!(error
        .expect("error")
        .to_string()
        .contains("migration_customer_key_rejected"));
}

#[test]
fn customer_name_is_separate_from_cardholder_and_invalid_fields_are_listed() {
    let mid = merchant("merchant_one");
    let invalid = |row: &pm_api::PaymentMethodRecord| {
        let error = customer_request(row, &mid).expect_err("invalid");
        assert_eq!(error.code, ErrorCode::CustomerInputInvalid);
        assert_eq!(error.stage, pm_api::ModularMigrationStage::Input);
        assert!(!error.retryable && !error.outcome_uncertain);
        error.fields
    };
    let mut row = record();
    assert_eq!(
        customer_request(&row, &mid).expect("valid").name.peek(),
        "Customer Name"
    );
    row.name = None;
    assert_eq!(invalid(&row), vec!["name"]);
    row.name = Some("  ".to_string().into());
    assert_eq!(invalid(&row), vec!["name"]);
    row.name = Some("x".repeat(256).into());
    row.email = None;
    row.merchant_id = Some(merchant("merchant_two"));
    assert_eq!(invalid(&row), vec!["name", "email", "merchant_id"]);
}

#[test]
fn mcas_must_resolve_to_one_profile() {
    let profiles = ProfilesByMca::from([
        (mca("mca_one"), Ok(profile("pro_one"))),
        (mca("mca_same"), Ok(profile("pro_one"))),
        (mca("mca_other"), Ok(profile("pro_two"))),
        (mca("mca_down"), Err(ErrorCode::CustomerServiceUnavailable)),
    ]);
    let single = |ids: &[&str]| {
        let ids = ids.iter().map(|id| mca(id)).collect::<Vec<_>>();
        single_profile(&profiles, &ids)
    };
    assert_eq!(single(&["mca_one", "mca_same"]), Ok(profile("pro_one")));
    assert_eq!(
        single(&["mca_one", "mca_other"]),
        Err(ErrorCode::CustomerProfileInvalid)
    );
    assert_eq!(
        single(&["mca_missing"]),
        Err(ErrorCode::CustomerProfileInvalid)
    );
    assert_eq!(single(&[]), Err(ErrorCode::CustomerProfileInvalid));
    // A failed lookup is not the row's fault, so it stays retryable.
    assert_eq!(
        single(&["mca_down"]),
        Err(ErrorCode::CustomerServiceUnavailable)
    );
}

#[test]
fn row_mca_and_fallback_rules_are_explicit() {
    let mut row = record();
    let fallback = [mca("mca_fallback")];
    let ids = |row: &pm_api::PaymentMethodRecord| connector_ids(Some(row), Some(&fallback));
    assert_eq!(ids(&row), Ok(vec![mca("mca_one")]));
    row.merchant_connector_ids = None;
    assert_eq!(ids(&row), Ok(fallback.to_vec()));
    assert_eq!(
        connector_ids(Some(&row), None),
        Err(ErrorCode::CustomerProfileInvalid)
    );
    // An unreadable row still resolves the profile of the form.
    assert_eq!(connector_ids(None, Some(&fallback)), Ok(fallback.to_vec()));
    row.merchant_connector_ids = Some(" , ".into());
    assert_eq!(ids(&row), Err(ErrorCode::CustomerProfileInvalid));
    row.merchant_connector_ids = Some("mca_one".into());
    row.merchant_connector_id = Some(mca("mca_two"));
    assert_eq!(ids(&row), Err(ErrorCode::CustomerProfileInvalid));
}

#[test]
fn unreadable_columns_select_the_matching_error_code() {
    for (column, code) in [
        ("email", ErrorCode::CustomerInputInvalid),
        ("merchant_connector_id", ErrorCode::CustomerProfileInvalid),
        ("billing_address_country", ErrorCode::CardInputInvalid),
    ] {
        let error = unreadable_row(vec![column.to_string()]);
        assert_eq!((error.code, error.fields), (code, vec![column.to_string()]));
    }
    let error = unreadable_row(Vec::new());
    assert_eq!(error.code, ErrorCode::CustomerInputInvalid);
}

#[test]
fn customer_headers_use_the_masked_merchant_key_and_the_row_profile() {
    let key = hyperswitch_masking::StrongSecret::new("synthetic_customer_secret".to_string());
    let headers = customer_headers(&key, &profile("pro_one"));
    assert!(headers.iter().any(|(name, value)| name == "Authorization"
        && matches!(value, hyperswitch_masking::Maskable::Masked(secret) if secret.peek() == "api-key=synthetic_customer_secret")));
    assert!(headers.iter().any(|(name, value)| name == "X-Profile-Id"
        && matches!(value, hyperswitch_masking::Maskable::Normal(value) if value == "pro_one")));
    assert_eq!(headers.len(), 2);
    assert!(!format!("{headers:?}").contains("synthetic_customer_secret"));
}

#[test]
fn capability_contract_keeps_its_keys_and_adds_token_storage() {
    assert_eq!(
        serde_json::to_value(capabilities()).expect("capabilities"),
        serde_json::json!({
            "contract_version": 1, "legacy_migration": true,
            "modular_customer_creation": true, "modular_card_storage": true,
            "modular_connector_token_storage": true
        })
    );
}

#[test]
fn subtype_preflight_reuses_bin_inference_without_guessing() {
    assert!(!is_supported_bin_type(None));
    assert!(!is_supported_bin_type(Some("unknown".into())));
    assert!(is_supported_bin_type(Some(" CREDIT ".into())));
    assert!(is_supported_bin_type(Some("debit".into())));
}

// ---- Batches ----

#[tokio::test]
async fn batch_reuses_customers_and_the_service_returns_one_method_per_card() {
    let backend = FakeBackend::new(vec![Ok(vec![]), Ok(vec![response()])], Ok(response()));
    let cards = FakeCards::new(vec![Ok(stored())]);
    let mut second = input();
    second.line_number = 2;
    second.profile_id = profile("pro_two");
    let rows = migrate(
        backend.clone(),
        cards.clone(),
        vec![Ok(input()), Ok(second)],
    )
    .await;
    assert_eq!(backend.creates(), 1);
    let row = serde_json::json!({
        "line_number": 1, "customer_creation_flow": "modular",
        "merchant_reference_id": "45630_user_one",
        "customer_id": "0a_cus_01926c58bc6e77c09e809964e72af8c8",
        "profile_id": "pro_one", "payment_method_id": stored().payment_method_id,
        "migration_operation_id": json_at(&rows, "/0/migration_operation_id"),
        "customer_created": true, "customer_migration_status": "Success",
        "migration_status": "Success", "migration_error": null, "errors": [],
        "card_migrated": true, "payment_method_migrated": true,
        "network_transaction_id_migrated": false, "connector_mandate_details_migrated": false
    });
    assert_eq!(json_at(&rows, "/0"), row);
    let mut expected = row;
    for (field, value) in [
        ("line_number", serde_json::json!(2)),
        ("profile_id", serde_json::json!("pro_two")),
        ("customer_created", serde_json::json!(false)),
    ] {
        expected
            .as_object_mut()
            .expect("row")
            .insert(field.to_string(), value);
    }
    assert_eq!(json_at(&rows, "/1"), expected);
    // Each row is sent; the service's fingerprint dedup returns the same payment method.
    assert_eq!(cards.creates(), 2);
}

#[tokio::test]
async fn second_card_waits_when_the_first_has_an_unknown_result() {
    let backend = FakeBackend::new(
        vec![Ok(vec![]), Ok(vec![response()]), Ok(vec![response()])],
        Ok(response()),
    );
    let cards = FakeCards::new(vec![
        Err(ErrorCode::CardStorageUncertain),
        Ok(stored()),
        Ok(stored()),
    ]);
    let rows = || {
        let mut second = input();
        second.line_number = 2;
        vec![Ok(input()), Ok(second)]
    };
    let first = migrate(backend.clone(), cards.clone(), rows()).await;
    for row in ["/0", "/1"] {
        assert_eq!(
            json_at(&first, &format!("{row}/customer_migration_status")),
            "Success"
        );
        assert_eq!(json_at(&first, &format!("{row}/card_migrated")), false);
        assert_eq!(json_at(&first, &format!("{row}/errors/0/stage")), "card");
        assert_eq!(json_at(&first, &format!("{row}/errors/0/retryable")), true);
    }
    assert_eq!(
        json_at(&first, "/0/migration_error"),
        "migration_card_storage_uncertain"
    );
    assert_eq!(json_at(&first, "/0/errors/0/outcome_uncertain"), true);
    // The second card was never sent: it is a plain retry, not an uncertain one.
    assert_eq!(
        json_at(&first, "/1/migration_error"),
        "migration_card_lock_unavailable"
    );
    assert_eq!(json_at(&first, "/1/errors/0/outcome_uncertain"), false);
    assert_eq!(cards.creates(), 1);

    cards.expire_lock();
    let retry = migrate(backend.clone(), cards.clone(), rows()).await;
    for row in ["/0", "/1"] {
        assert_eq!(
            json_at(&retry, &format!("{row}/migration_status")),
            "Success"
        );
        assert_eq!(json_at(&retry, &format!("{row}/customer_created")), false);
    }
    assert_eq!(backend.creates(), 1);
    assert_eq!(cards.creates(), 3);
}

#[tokio::test]
async fn refused_card_does_not_block_the_next_card_of_the_customer() {
    let backend = FakeBackend::new(vec![Ok(vec![response()])], Ok(response()));
    let cards = FakeCards::new(vec![Err(ErrorCode::CardInputInvalid), Ok(stored())]);
    let mut second = input();
    second.line_number = 2;
    let rows = migrate(backend, cards.clone(), vec![Ok(input()), Ok(second)]).await;
    assert_eq!(
        json_at(&rows, "/0/errors/0"),
        serde_json::json!({
            "stage": "card", "code": "migration_card_input_invalid",
            "retryable": false, "outcome_uncertain": false, "fields": []
        })
    );
    assert_eq!(json_at(&rows, "/1/migration_status"), "Success");
    assert_eq!(cards.creates(), 2);
}

#[tokio::test]
async fn refused_details_of_one_row_do_not_fail_the_next_row() {
    let backend = FakeBackend::new(
        vec![Ok(vec![]), Ok(vec![]), Ok(vec![response()])],
        Err(ErrorCode::CustomerInputInvalid),
    );
    let cards = FakeCards::new(vec![Ok(stored())]);
    let mut second = input();
    second.line_number = 2;
    let rows = migrate(backend.clone(), cards, vec![Ok(input()), Ok(second)]).await;
    assert_eq!(json_at(&rows, "/0/errors/0/stage"), "customer");
    assert_eq!(
        json_at(&rows, "/0/errors/0/code"),
        "migration_customer_input_invalid"
    );
    assert_eq!(json_at(&rows, "/0/customer_id"), serde_json::Value::Null);
    assert_eq!(json_at(&rows, "/1/migration_status"), "Success");
}

#[tokio::test]
async fn rejected_card_key_retry_does_not_recreate_customer() {
    let backend = FakeBackend::new(
        vec![Ok(vec![]), Ok(vec![response()]), Ok(vec![response()])],
        Ok(response()),
    );
    let cards = FakeCards::new(vec![Err(ErrorCode::CardAuthRejected), Ok(stored())]);
    let first = migrate(backend.clone(), cards.clone(), vec![Ok(input())]).await;
    assert_eq!(json_at(&first, "/0/customer_created"), true);
    assert_eq!(
        json_at(&first, "/0/errors/0/code"),
        "migration_card_auth_rejected"
    );
    assert_eq!(json_at(&first, "/0/errors/0/outcome_uncertain"), false);
    let retry = migrate(backend.clone(), cards.clone(), vec![Ok(input())]).await;
    assert_eq!(json_at(&retry, "/0/migration_status"), "Success");
    assert_eq!(
        json_at(&retry, "/0/customer_id"),
        json_at(&first, "/0/customer_id")
    );
    assert_eq!(backend.creates(), 1);
    assert_eq!(cards.creates(), 2);
}

/// Modular service with state per customer. It fails the test if two calls of the same customer
/// overlap, and records how many customers were active at the same time.
#[derive(Default)]
struct ServiceState {
    customers: Mutex<collections::HashMap<id_type::CustomerId, customers::CustomerResponse>>,
    markers: Mutex<collections::HashMap<id_type::CustomerId, CustomerAttempt>>,
    active: Mutex<collections::HashSet<String>>,
    max_active: AtomicUsize,
    customer_creates: Mutex<Vec<id_type::CustomerId>>,
    cards: Mutex<collections::HashMap<String, Vec<String>>>,
}

#[derive(Clone, Default)]
struct FakeService(Arc<ServiceState>);

fn customer_number(number: usize) -> (String, String) {
    (
        format!("45630_user_{number}"),
        format!("0a_cus_{number:032x}"),
    )
}

impl FakeService {
    async fn call(&self, customer_id: &str) {
        {
            let mut active = self.0.active.lock().expect("active");
            assert!(
                active.insert(customer_id.to_string()),
                "calls of {customer_id} overlap"
            );
            self.0.max_active.fetch_max(active.len(), Ordering::SeqCst);
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
        self.0.active.lock().expect("active").remove(customer_id);
    }

    fn customer_id(reference: &id_type::CustomerId) -> String {
        reference
            .get_string_repr()
            .strip_prefix("45630_user_")
            .and_then(|number| number.parse().ok())
            .map(|number| customer_number(number).1)
            .expect("test reference")
    }
}

#[async_trait::async_trait]
impl CustomerBackend for FakeService {
    async fn lock(&self, _: &id_type::CustomerId) -> CustomerResult<()> {
        Ok(())
    }
    async fn unlock(&self, _: &id_type::CustomerId) -> CustomerResult<()> {
        Ok(())
    }
    async fn list(
        &self,
        input: &PreparedInput,
    ) -> CustomerResult<Vec<customers::CustomerResponse>> {
        let reference = &input.customer.merchant_reference_id;
        self.call(&Self::customer_id(reference)).await;
        let customers = self.0.customers.lock().expect("customers");
        Ok(customers.get(reference).cloned().into_iter().collect())
    }
    async fn create(&self, input: &PreparedInput) -> CustomerResult<customers::CustomerResponse> {
        let reference = &input.customer.merchant_reference_id;
        let id = Self::customer_id(reference);
        self.call(&id).await;
        let created = customer(&id, reference.get_string_repr());
        self.0
            .customer_creates
            .lock()
            .expect("creates")
            .push(reference.clone());
        self.0
            .customers
            .lock()
            .expect("customers")
            .insert(reference.clone(), created.clone());
        Ok(created)
    }
    async fn attempt(&self, input: &PreparedInput) -> CustomerResult<Option<CustomerAttempt>> {
        let markers = self.0.markers.lock().expect("markers");
        Ok(markers.get(&input.customer.merchant_reference_id).cloned())
    }
    async fn remember(
        &self,
        input: &PreparedInput,
        attempt: CustomerAttempt,
    ) -> CustomerResult<()> {
        self.0
            .markers
            .lock()
            .expect("markers")
            .insert(input.customer.merchant_reference_id.clone(), attempt);
        Ok(())
    }
    async fn forget(&self, input: &PreparedInput) -> CustomerResult<()> {
        self.0
            .markers
            .lock()
            .expect("markers")
            .remove(&input.customer.merchant_reference_id);
        Ok(())
    }
}

#[async_trait::async_trait]
impl cards::CardBackend for FakeService {
    async fn lock(&self, _: &str) -> Result<(), ErrorCode> {
        Ok(())
    }
    async fn unlock(&self, _: &str) -> Result<(), ErrorCode> {
        Ok(())
    }
    async fn create(
        &self,
        _: &id_type::ProfileId,
        customer: &id_type::GlobalCustomerId,
        card: &card_migration::MigrationCardInput,
    ) -> Result<cards::StoredCard, ErrorCode> {
        self.call(customer.get_string_repr()).await;
        let nick_name = card.card.nick_name.as_ref().map(|name| name.peek().clone());
        self.0
            .cards
            .lock()
            .expect("cards")
            .entry(customer.get_string_repr().to_string())
            .or_default()
            .push(nick_name.unwrap_or_default());
        Ok(stored())
    }
    async fn update(
        &self,
        _: &id_type::ProfileId,
        _: &str,
        payload: &client::update::UpdatePaymentMethodV1Payload,
    ) -> Result<cards::StoredDetails, ErrorCode> {
        Ok(cards::StoredDetails {
            network_transaction_id: payload.network_transaction_id.is_some(),
            connector_token: payload.connector_token_details.is_some(),
        })
    }
}

#[tokio::test]
async fn customers_run_in_parallel_and_rows_of_one_customer_in_order() {
    const CUSTOMERS: usize = 35;
    const CARDS: usize = 3;
    let service = FakeService::default();
    // Interleave the customers, so that the rows of one customer are far apart.
    let rows = (0..CUSTOMERS * CARDS)
        .map(|index| {
            let mut row = input();
            row.line_number = i64::try_from(index + 1).expect("line");
            row.customer.merchant_reference_id = reference(&customer_number(index % CUSTOMERS).0);
            row.card.card.nick_name = Some(format!("card {}", index / CUSTOMERS).into());
            Ok(row)
        })
        .collect();
    let results = migrate(service.clone(), service.clone(), rows).await;

    let results = results.as_array().expect("rows");
    assert_eq!(results.len(), CUSTOMERS * CARDS);
    for (index, row) in results.iter().enumerate() {
        let (reference, customer_id) = customer_number(index % CUSTOMERS);
        assert_eq!(json_at(row, "/line_number"), index + 1);
        assert_eq!(json_at(row, "/merchant_reference_id"), reference);
        assert_eq!(json_at(row, "/customer_id"), customer_id);
        assert_eq!(json_at(row, "/migration_status"), "Success");
        assert_eq!(json_at(row, "/customer_created"), index < CUSTOMERS);
    }
    let created = service.0.customer_creates.lock().expect("creates").clone();
    assert_eq!(created.len(), CUSTOMERS);
    assert_eq!(
        created.iter().collect::<collections::HashSet<_>>().len(),
        CUSTOMERS
    );
    for cards in service.0.cards.lock().expect("cards").values() {
        assert_eq!(cards, &["card 0", "card 1", "card 2"]);
    }
    // `call` already failed the test if two calls of one customer overlapped.
    assert_eq!(service.0.max_active.load(Ordering::SeqCst), MAX_PARALLELISM);
    assert_eq!(MAX_PARALLELISM, 10);
}

// ---- Contract with the migration tool ----

/// Writes real results for the tool's `checked_response` when DERIVCO_CONTRACT_DIR is set.
fn export(name: &str, value: &serde_json::Value) {
    if let Ok(directory) = std::env::var("DERIVCO_CONTRACT_DIR") {
        let directory = std::path::Path::new(&directory);
        std::fs::create_dir_all(directory).expect("contract directory");
        std::fs::write(
            directory.join(name),
            serde_json::to_vec_pretty(value).expect("JSON"),
        )
        .expect("contract fixture");
    }
}

#[tokio::test]
async fn synthetic_wire_contract_exports_real_rust_results_for_the_tool() {
    use actix_multipart::form::{bytes, text};
    let fixture = std::env::var("DERIVCO_CONTRACT_INPUT")
        .map(|path| std::fs::read_to_string(path).expect("tool-generated synthetic CSV"))
        .unwrap_or_else(|_| include_str!("fixtures/contract_row.csv").to_string());
    let form = migration::PaymentMethodsMigrateForm {
        file: bytes::Bytes {
            data: actix_web::web::Bytes::copy_from_slice(fixture.as_bytes()),
            content_type: None,
            file_name: Some("row.csv".to_string()),
        },
        merchant_id: text::Text(merchant("merchant_one")),
        merchant_connector_id: None,
        merchant_connector_ids: Some(text::Text("mca_one".to_string())),
        use_modular_customer_creation: Some(text::Text(true)),
    };
    let key = "synthetic_temporary_secret".to_string();
    let (mid, batch, mcas) = form
        .validate_and_get_payment_method_records(Some(key.into()))
        .expect("real form validation");
    assert!(!format!("{batch:?}").contains("synthetic_temporary_secret"));
    let migration::MigrationBatch::Modular(batch) = batch else {
        panic!("modular batch expected");
    };
    let rows = batch.parse_rows().expect("CSV");
    let row = validate(rows, &mid, mcas.as_deref())
        .into_iter()
        .next()
        .expect("row");
    assert_eq!(row.mca_ids, Ok(vec![mca("mca_one")]));
    let (request, card) = row.details.expect("valid row");
    let input = PreparedInput {
        line_number: row.line_number,
        profile_id: profile("pro_one"),
        customer: request.clone(),
        card,
    };
    let mut created = response();
    created.merchant_reference_id = Some(request.merchant_reference_id.clone());
    created.name = Some(request.name.clone());
    created.email = Some(request.email.clone());
    let payload =
        serde_json::to_value(input.card.payload(created.id.clone())).expect("card payload");

    let success = migrate(
        FakeBackend::new(
            vec![Ok(vec![]), Ok(vec![created.clone()])],
            Ok(created.clone()),
        ),
        FakeCards::new(vec![Ok(stored())]),
        vec![Ok(input.clone())],
    )
    .await;
    assert_eq!(
        json_at(&success, "/0/merchant_reference_id"),
        "45630_qa_contract"
    );
    assert_eq!(json_at(&success, "/0/line_number"), 1);
    assert_eq!(json_at(&success, "/0/migration_status"), "Success");
    assert!(json_at(&payload, "/payment_method_data/card/card_cvc").is_null());
    export("success.json", &success);
    if let Ok(directory) = std::env::var("DERIVCO_CONTRACT_DIR") {
        std::fs::write(std::path::Path::new(&directory).join("input.csv"), &fixture)
            .expect("input fixture");
    }

    for (name, code) in [
        ("card_failed.json", ErrorCode::CardStorageUncertain),
        ("card_refused.json", ErrorCode::CardInputInvalid),
        ("card_busy.json", ErrorCode::CardLockUnavailable),
    ] {
        let rows = migrate(
            FakeBackend::new(vec![Ok(vec![created.clone()])], Ok(created.clone())),
            FakeCards::new(vec![Err(code)]),
            vec![Ok(input.clone())],
        )
        .await;
        export(name, &rows);
    }
    for (name, code) in [
        (
            "customer_uncertain.json",
            ErrorCode::CustomerServiceUnavailable,
        ),
        ("customer_refused.json", ErrorCode::CustomerInputInvalid),
        ("customer_key_rejected.json", ErrorCode::CustomerKeyRejected),
    ] {
        let rows = migrate(
            FakeBackend::new(vec![Ok(vec![]), Ok(vec![])], Err(code)),
            FakeCards::new(vec![Ok(stored())]),
            vec![Ok(input.clone())],
        )
        .await;
        export(name, &rows);
    }
    let rejected = pm_api::ModularMigrationResult::new(
        1,
        Some(request.merchant_reference_id.clone()),
        Some(profile("pro_one")),
    )
    .with_errors(vec![unreadable_row(vec![
        "email".to_string(),
        "billing_address_country".to_string(),
    ])]);
    export(
        "row_invalid.json",
        &migrate(
            FakeBackend::new(vec![], Ok(created)),
            FakeCards::new(vec![]),
            vec![Err(Box::new(rejected))],
        )
        .await,
    );
    export(
        "capabilities.json",
        &serde_json::to_value(capabilities()).expect("capabilities"),
    );
    export("card_request.json", &payload);
    export(
        "customer_request.json",
        &serde_json::to_value(request).expect("customer"),
    );
}

// ---- Network transaction ID and connector token ----

const NTID: &str = "123456789012345";
const TOKEN: &str = "pm_synthetic_token_one";
const CONNECTOR_CUSTOMER: &str = "cus_synthetic_one";

fn record_with(fields: serde_json::Value) -> pm_api::PaymentMethodRecord {
    let mut value = serde_json::to_value(record()).expect("record");
    value
        .as_object_mut()
        .expect("record")
        .extend(fields.as_object().expect("fields").clone());
    serde_json::from_value(value).expect("record")
}

fn input_with(fields: serde_json::Value) -> PreparedInput {
    PreparedInput {
        card: card_migration::MigrationCardInput::try_from(&record_with(fields)).expect("card"),
        ..input()
    }
}

fn ntid() -> serde_json::Value {
    serde_json::json!({ "original_transaction_id": NTID })
}

fn token() -> serde_json::Value {
    serde_json::json!({ "payment_instrument_id": TOKEN, "connector_customer_id": CONNECTOR_CUSTOMER })
}

fn both() -> serde_json::Value {
    serde_json::json!({
        "original_transaction_id": NTID,
        "payment_instrument_id": TOKEN, "connector_customer_id": CONNECTOR_CUSTOMER
    })
}

/// One row of an existing customer, in a request whose one connector is `mca_one`.
async fn migrate_details(
    cards: &FakeCards,
    input: PreparedInput,
    budget: Duration,
) -> serde_json::Value {
    migrate_within(
        FakeBackend::new(vec![Ok(vec![response()])], Ok(response())),
        cards.clone(),
        vec![Ok(input)],
        Some(mca("mca_one")),
        budget,
    )
    .await
}

fn flags(rows: &serde_json::Value) -> (serde_json::Value, serde_json::Value) {
    (
        json_at(rows, "/0/network_transaction_id_migrated"),
        json_at(rows, "/0/connector_mandate_details_migrated"),
    )
}

#[tokio::test]
async fn rows_without_connector_details_make_no_update_call() {
    let cards = FakeCards::new(vec![Ok(stored())]);
    let rows = migrate_details(&cards, input(), BUDGET).await;
    assert_eq!(json_at(&rows, "/0/migration_status"), "Success");
    assert_eq!(flags(&rows), (false.into(), false.into()));
    assert_eq!(cards.update_count(), 0);
}

#[tokio::test]
async fn ntid_only_row_stores_only_the_ntid() {
    let cards = FakeCards::new(vec![Ok(stored())]);
    let rows = migrate_details(&cards, input_with(ntid()), BUDGET).await;
    assert_eq!(json_at(&rows, "/0/migration_status"), "Success");
    assert_eq!(flags(&rows), (true.into(), false.into()));
    let updates = cards.updates();
    assert_eq!(cards.update_count(), 1);
    assert_eq!(json_at(&updates, "/0/network_transaction_id"), NTID);
    assert!(json_at(&updates, "/0/connector_token_details").is_null());
}

#[tokio::test]
async fn token_only_row_stores_the_token_under_the_request_connector() {
    let cards = FakeCards::new(vec![Ok(stored())]);
    let rows = migrate_details(&cards, input_with(token()), BUDGET).await;
    assert_eq!(json_at(&rows, "/0/migration_status"), "Success");
    assert_eq!(flags(&rows), (false.into(), true.into()));
    let updates = cards.updates();
    assert_eq!(cards.update_count(), 1);
    assert!(json_at(&updates, "/0/network_transaction_id").is_null());
    for (pointer, value) in [
        ("/connector_token_details/connector_id", "mca_one"),
        ("/connector_token_details/token_type", "multi_use"),
        ("/connector_token_details/status", "active"),
        ("/connector_token_details/token", TOKEN),
        (
            "/connector_token_details/connector_customer_id",
            CONNECTOR_CUSTOMER,
        ),
    ] {
        assert_eq!(
            json_at(&updates, &format!("/0{pointer}")),
            value,
            "{pointer}"
        );
    }
}

#[tokio::test]
async fn ntid_and_token_are_stored_in_one_update() {
    let cards = FakeCards::new(vec![Ok(stored())]);
    let rows = migrate_details(&cards, input_with(both()), BUDGET).await;
    assert_eq!(json_at(&rows, "/0/migration_status"), "Success");
    assert_eq!(json_at(&rows, "/0/errors"), serde_json::json!([]));
    assert_eq!(flags(&rows), (true.into(), true.into()));
    let updates = cards.updates();
    assert_eq!(cards.update_count(), 1);
    assert_eq!(json_at(&updates, "/0/network_transaction_id"), NTID);
    assert_eq!(json_at(&updates, "/0/connector_token_details/token"), TOKEN);
}

fn assert_card_kept_but_details_failed(rows: &serde_json::Value) {
    for (pointer, value) in [
        ("/0/migration_status", serde_json::json!("Failed")),
        ("/0/customer_migration_status", serde_json::json!("Success")),
        ("/0/card_migrated", serde_json::json!(true)),
        ("/0/payment_method_migrated", serde_json::json!(true)),
        (
            "/0/payment_method_id",
            serde_json::json!(stored().payment_method_id),
        ),
        (
            "/0/network_transaction_id_migrated",
            serde_json::json!(false),
        ),
        (
            "/0/connector_mandate_details_migrated",
            serde_json::json!(false),
        ),
        (
            "/0/migration_error",
            serde_json::json!("migration_card_connector_details_failed"),
        ),
        (
            "/0/errors",
            serde_json::json!([{
                "stage": "card", "code": "migration_card_connector_details_failed",
                "retryable": true, "outcome_uncertain": false, "fields": []
            }]),
        ),
    ] {
        assert_eq!(json_at(rows, pointer), value, "{pointer}: {rows}");
    }
    assert!(json_at(rows, "/0/migration_operation_id").is_string());
}

#[tokio::test]
async fn failed_update_keeps_the_stored_card_and_is_retryable() {
    let cards = FakeCards::new(vec![Ok(stored())]);
    cards.fail_next_update(ErrorCode::CardConnectorDetailsFailed);
    let rows = migrate_details(&cards, input_with(both()), BUDGET).await;
    assert_card_kept_but_details_failed(&rows);
}

#[tokio::test]
async fn timed_out_update_keeps_the_stored_card_and_is_retryable() {
    let cards = FakeCards::new(vec![Ok(stored())]);
    cards.slow_updates(true);
    let rows = migrate_details(&cards, input_with(both()), SHORT_BUDGET).await;
    assert_card_kept_but_details_failed(&rows);
}

#[tokio::test]
async fn retry_after_a_partial_success_reaches_the_same_card() {
    let cards = FakeCards::new(vec![Ok(stored())]);
    cards.fail_next_update(ErrorCode::CardConnectorDetailsFailed);
    let first = migrate_details(&cards, input_with(both()), BUDGET).await;
    assert_card_kept_but_details_failed(&first);

    // The service returns the same payment method for the same card, and the update repeats.
    let retry = migrate_details(&cards, input_with(both()), BUDGET).await;
    assert_eq!(json_at(&retry, "/0/migration_status"), "Success");
    assert_eq!(flags(&retry), (true.into(), true.into()));
    for field in ["/0/payment_method_id", "/0/migration_operation_id"] {
        assert_eq!(json_at(&retry, field), json_at(&first, field));
    }
    assert_eq!(cards.creates(), 2);
    assert_eq!(cards.update_count(), 2);
    let updates = cards.updates();
    assert_eq!(json_at(&updates, "/0"), json_at(&updates, "/1"));
}

fn validated(records: Vec<serde_json::Value>, fallback: Option<Vec<&str>>) -> Vec<ValidatedRow> {
    let rows = records
        .into_iter()
        .zip(1..)
        .map(|(fields, line_number)| migration::ModularMigrationRow {
            line_number,
            record: Some(record_with(fields)),
            invalid_columns: Some(vec![]),
        })
        .collect();
    let fallback = fallback.map(|ids| ids.into_iter().map(mca).collect::<Vec<_>>());
    validate(rows, &merchant("merchant_one"), fallback.as_deref())
}

fn is_connector_rejection(
    result: Result<Option<id_type::MerchantConnectorAccountId>, errors::ApiErrorResponse>,
) -> bool {
    matches!(
        result,
        Err(errors::ApiErrorResponse::InvalidRequestData { message })
            if message == "migration_card_token_connector_invalid"
    )
}

#[test]
fn a_request_with_tokens_needs_exactly_one_connector() {
    let no_column = serde_json::json!({ "merchant_connector_ids": null });
    let with = |extra: serde_json::Value, base: serde_json::Value| {
        let mut value = base;
        value
            .as_object_mut()
            .expect("fields")
            .extend(extra.as_object().expect("extra").clone());
        value
    };
    // No connector at all.
    assert!(is_connector_rejection(token_connector(&validated(
        vec![with(no_column.clone(), token())],
        None
    ))));
    // Two connectors, in the form or in a row.
    assert!(is_connector_rejection(token_connector(&validated(
        vec![with(no_column.clone(), token())],
        Some(vec!["mca_one", "mca_two"])
    ))));
    assert!(is_connector_rejection(token_connector(&validated(
        vec![with(
            serde_json::json!({ "merchant_connector_ids": "mca_one,mca_two" }),
            token()
        )],
        None
    ))));
    // A row without a token still counts: the request names two connectors.
    assert!(is_connector_rejection(token_connector(&validated(
        vec![
            token(),
            serde_json::json!({ "merchant_connector_ids": "mca_two" })
        ],
        None
    ))));
    assert_eq!(
        token_connector(&validated(vec![token(), ntid()], None)).ok(),
        Some(Some(mca("mca_one")))
    );
    assert_eq!(
        token_connector(&validated(
            vec![with(no_column.clone(), token())],
            Some(vec!["mca_one"])
        ))
        .ok(),
        Some(Some(mca("mca_one")))
    );
    // Without tokens the connector rules of today apply unchanged.
    assert_eq!(
        token_connector(&validated(
            vec![with(no_column, ntid())],
            Some(vec!["mca_one", "mca_two"])
        ))
        .ok(),
        Some(None)
    );
}

fn row_errors(row: ValidatedRow) -> serde_json::Value {
    let result = pm_api::ModularMigrationResult::new(
        row.line_number,
        row.merchant_reference_id,
        Some(profile("pro_one")),
    )
    .with_errors(match row.details {
        Err(errors) => errors,
        Ok(_) => panic!("invalid row expected"),
    });
    serde_json::to_value(result).expect("result")
}

#[test]
fn token_without_its_connector_customer_fails_only_its_row() {
    let rows = validated(
        vec![
            serde_json::json!({ "payment_instrument_id": TOKEN }),
            both(),
        ],
        None,
    );
    // The request itself is accepted: it has one connector.
    assert_eq!(token_connector(&rows).ok(), Some(Some(mca("mca_one"))));
    let mut rows = rows.into_iter();
    let invalid = row_errors(rows.next().expect("first row"));
    assert_eq!(json_at(&invalid, "/line_number"), 1);
    assert_eq!(
        json_at(&invalid, "/errors"),
        serde_json::json!([{
            "stage": "input", "code": "migration_card_input_invalid",
            "retryable": false, "outcome_uncertain": false, "fields": ["connector_customer_id"]
        }])
    );
    assert!(rows.next().expect("second row").details.is_ok());
}

#[test]
fn bad_connector_values_report_line_and_field_without_the_value() {
    let rows = validated(
        vec![
            serde_json::json!({ "original_transaction_id": "1045 secret NTID" }),
            serde_json::json!({
                "payment_instrument_id": "pm_secret\u{0000}token", "connector_customer_id": CONNECTOR_CUSTOMER
            }),
            serde_json::json!({
                "payment_instrument_id": TOKEN, "connector_customer_id": "cus_secret_".repeat(20)
            }),
        ],
        None,
    );
    let expected = [
        (1, "original_transaction_id"),
        (2, "payment_instrument_id"),
        (3, "connector_customer_id"),
    ];
    for (row, (line_number, field)) in rows.into_iter().zip(expected) {
        let result = row_errors(row);
        assert_eq!(json_at(&result, "/line_number"), line_number);
        assert_eq!(
            json_at(&result, "/errors/0/fields"),
            serde_json::json!([field])
        );
        assert_eq!(
            json_at(&result, "/migration_error"),
            "migration_card_input_invalid"
        );
        assert!(!result.to_string().contains("secret"), "leaked: {result}");
    }
}
