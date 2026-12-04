//! Card storage relies on the modular service's fingerprint dedup: create once per row,
//! serialize per customer, keep the lease only while the outcome is unknown.
use std::{
    collections::VecDeque,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};

use super::*;

pub(crate) fn stored() -> StoredCard {
    StoredCard {
        payment_method_id: "0a_pm_01926c58bc6e77c09e809964e72af8c8".to_string(),
    }
}

/// Each create takes the next queued result; the last one repeats.
pub(crate) struct FakeCards {
    results: tokio::sync::Mutex<VecDeque<Result<StoredCard, CardError>>>,
    pub(crate) creates: AtomicUsize,
    locked: AtomicBool,
}

impl FakeCards {
    pub(crate) fn new(results: Vec<Result<StoredCard, CardError>>) -> Self {
        Self {
            results: tokio::sync::Mutex::new(results.into()),
            creates: AtomicUsize::new(0),
            locked: AtomicBool::new(false),
        }
    }

    pub(crate) async fn set_create_result(&self, result: Result<StoredCard, CardError>) {
        *self.results.lock().await = VecDeque::from([result]);
    }

    pub(crate) fn is_locked(&self) -> bool {
        self.locked.load(Ordering::SeqCst)
    }

    /// Simulates the Redis lease expiring after an unknown outcome.
    pub(crate) fn expire_lock(&self) {
        self.locked.store(false, Ordering::SeqCst);
    }
}

#[async_trait::async_trait]
impl CardBackend for FakeCards {
    async fn lock(&self, _: &str) -> Result<(), CardError> {
        self.locked
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .map(|_| ())
            .map_err(|_| CardError::LockUnavailable)
    }
    async fn unlock(&self, _: &str) -> Result<(), CardError> {
        self.locked.store(false, Ordering::SeqCst);
        Ok(())
    }
    async fn create(
        &self,
        _: &id_type::ProfileId,
        _: &id_type::GlobalCustomerId,
        _: &MigrationCardInput,
    ) -> Result<StoredCard, CardError> {
        self.creates.fetch_add(1, Ordering::SeqCst);
        let mut results = self.results.lock().await;
        if results.len() > 1 {
            results
                .pop_front()
                .unwrap_or(Err(CardError::InvalidResponse))
        } else {
            results
                .front()
                .cloned()
                .unwrap_or(Err(CardError::InvalidResponse))
        }
    }
}

fn card() -> MigrationCardInput {
    let record: api_models::payment_methods::PaymentMethodRecord =
        serde_json::from_value(serde_json::json!({
            "customer_id": "45630_user_one", "name": "Customer Name", "email": "customer@example.com",
            "raw_card_number": "4242424242424242", "card_expiry_month": "7", "card_expiry_year": "35",
            "payment_method": "card", "payment_method_type": "credit"
        }))
        .expect("fixture");
    MigrationCardInput::try_from(&record).expect("card")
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

async fn run(cards: &FakeCards) -> Result<StoredCard, CardError> {
    store(cards, "lock", &profile(), &customer('a'), &card()).await
}

#[tokio::test]
async fn stored_card_is_created_once_and_releases_the_lock() {
    let cards = FakeCards::new(vec![Ok(stored())]);
    assert_eq!(run(&cards).await, Ok(stored()));
    assert_eq!(cards.creates.load(Ordering::SeqCst), 1);
    assert!(!cards.is_locked());
}

#[tokio::test]
async fn repeated_card_is_sent_again_and_the_service_returns_the_same_method() {
    // The modular create path deduplicates by fingerprint; migration keeps no local cache.
    let cards = FakeCards::new(vec![Ok(stored())]);
    assert_eq!(run(&cards).await, Ok(stored()));
    assert_eq!(run(&cards).await, Ok(stored()));
    assert_eq!(cards.creates.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn auth_rejection_releases_the_lock_and_is_safe_to_retry() {
    let cards = FakeCards::new(vec![Err(CardError::AuthRejected)]);
    assert_eq!(run(&cards).await, Err(CardError::AuthRejected));
    assert!(!cards.is_locked());
    assert!(CardError::AuthRejected.retryable() && !CardError::AuthRejected.uncertain());
}

#[tokio::test]
async fn unknown_outcome_keeps_the_lease_until_it_expires() {
    for error in [CardError::UncertainStorage, CardError::InvalidResponse] {
        let cards = FakeCards::new(vec![Err(error), Ok(stored())]);
        assert_eq!(run(&cards).await, Err(error));
        assert!(cards.is_locked(), "lease kept after {error:?}");
        assert!(error.uncertain());
        // An immediate retry cannot race the in-flight create.
        assert_eq!(run(&cards).await, Err(CardError::LockUnavailable));
        assert_eq!(cards.creates.load(Ordering::SeqCst), 1);
        // After expiry the retry is deduplicated by the service.
        cards.expire_lock();
        assert_eq!(run(&cards).await, Ok(stored()));
    }
    assert!(CardError::UncertainStorage.retryable());
    assert!(!CardError::InvalidResponse.retryable());
}

#[tokio::test]
async fn busy_lock_prevents_the_create() {
    let cards = FakeCards::new(vec![Ok(stored())]);
    assert_eq!(cards.lock("lock").await, Ok(()));
    assert_eq!(run(&cards).await, Err(CardError::LockUnavailable));
    assert_eq!(cards.creates.load(Ordering::SeqCst), 0);
    assert!(!CardError::LockUnavailable.uncertain() && CardError::LockUnavailable.retryable());
}

#[test]
fn lock_key_and_operation_id_carry_no_card_data() {
    let mid = merchant();
    // Same customer, any card: one lock. The key depends only on tenant, merchant and customer.
    assert_eq!(
        lock_key("tenant", &mid, &customer('a')),
        lock_key("tenant", &mid, &customer('a'))
    );
    assert_ne!(
        lock_key("tenant", &mid, &customer('a')),
        lock_key("tenant", &mid, &customer('b'))
    );
    assert_ne!(
        lock_key("tenant", &mid, &customer('a')),
        lock_key("other", &mid, &customer('a'))
    );
    let key = lock_key("tenant", &mid, &customer('a'));
    assert!(key.starts_with("modular_migration_card_") && !key.contains("4242"));

    let pm = stored().payment_method_id;
    let id = operation_id("tenant", &mid, &customer('a'), &pm);
    // Same format callers already validate: MODULAR_CARD_MIGRATION_ + 64 lowercase hex.
    let hex = id.strip_prefix("MODULAR_CARD_MIGRATION_").expect("prefix");
    assert!(
        hex.len() == 64
            && hex
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    );
    assert_eq!(id, operation_id("tenant", &mid, &customer('a'), &pm));
    assert_ne!(id, operation_id("tenant", &mid, &customer('b'), &pm));
    assert_ne!(
        id,
        operation_id(
            "tenant",
            &mid,
            &customer('a'),
            "0a_pm_ffffffffffffffffffffffffffffffff"
        )
    );
}

#[test]
fn error_codes_are_stable() {
    assert_eq!(
        CardError::InvalidResponse.code(),
        "migration_card_response_invalid"
    );
    assert_eq!(
        CardError::UncertainStorage.code(),
        "migration_card_storage_uncertain"
    );
    assert_eq!(
        CardError::LockUnavailable.code(),
        "migration_card_lock_unavailable"
    );
    assert_eq!(
        CardError::AuthRejected.code(),
        "migration_card_auth_rejected"
    );
}
