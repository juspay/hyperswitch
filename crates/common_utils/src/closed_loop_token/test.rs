#![allow(clippy::unwrap_used, clippy::expect_used)]

use time::macros::datetime;

use super::*;

const NOW: PrimitiveDateTime = datetime!(2026-01-10 12:00);
const LATER: PrimitiveDateTime = datetime!(2026-01-11 12:00);

/// Retiring-token bound used throughout the pure state-machine tests.
const MAX_RETIRING_TOKENS: usize = 2;

fn token(value: &str) -> ClosedLoopToken {
    ClosedLoopToken::new(value.to_string())
}

#[test]
fn rotate_keeps_the_old_token_verifying_and_activates_the_new_one() {
    let set =
        TokenSet::mint(token("old"), NOW).rotate(token("new"), LATER, MAX_RETIRING_TOKENS, None);
    assert_eq!(set.active_token().peek(), "new");
    assert_eq!(set.retiring_count(), 1);
    assert_eq!(set.verify("old", LATER), VerifyOutcome::MatchedRetiring);
    assert_eq!(set.verify("new", LATER), VerifyOutcome::MatchedActive);
    assert_eq!(set.verify("wrong", LATER), VerifyOutcome::NoMatch);
    assert_eq!(set.verify("", LATER), VerifyOutcome::NoMatch);
}

#[test]
fn rotate_evicts_the_oldest_retiring_token_beyond_the_bound() {
    let mut set = TokenSet::mint(token("t1"), datetime!(2026-01-01 0:00));
    for (value, minted_at) in [
        ("t2", datetime!(2026-01-02 0:00)),
        ("t3", datetime!(2026-01-03 0:00)),
        ("t4", datetime!(2026-01-04 0:00)),
    ] {
        set = set.rotate(token(value), minted_at, MAX_RETIRING_TOKENS, None);
    }
    assert_eq!(set.active_token().peek(), "t4");
    assert_eq!(set.retiring_count(), MAX_RETIRING_TOKENS);
    assert_eq!(set.verify("t1", LATER), VerifyOutcome::NoMatch);
    assert_eq!(set.verify("t2", LATER), VerifyOutcome::MatchedRetiring);
    assert_eq!(set.verify("t3", LATER), VerifyOutcome::MatchedRetiring);
}

#[test]
fn revoke_retiring_drops_only_retiring_tokens_and_is_idempotent() {
    let set = TokenSet::mint(token("old"), NOW)
        .rotate(token("new"), LATER, MAX_RETIRING_TOKENS, None)
        .revoke_retiring()
        .revoke_retiring();
    assert_eq!(set.retiring_count(), 0);
    assert_eq!(set.verify("old", LATER), VerifyOutcome::NoMatch);
    assert_eq!(set.verify("new", LATER), VerifyOutcome::MatchedActive);
}

#[test]
fn rotate_grace_period_expires_demoted_tokens_and_never_extends_a_deadline() {
    const GRACE: Duration = Duration::hours(2);

    let set =
        TokenSet::mint(token("t1"), NOW).rotate(token("t2"), NOW, MAX_RETIRING_TOKENS, Some(GRACE));
    assert_eq!(
        set.verify("t1", NOW + Duration::hours(1)),
        VerifyOutcome::MatchedRetiring
    );
    assert_eq!(set.verify("t1", NOW + GRACE), VerifyOutcome::NoMatch);
    // The new active token is not time-bounded.
    assert_eq!(set.verify("t2", NOW + GRACE), VerifyOutcome::MatchedActive);

    // A later rotation stamps the new cutoff on the newly demoted record
    // only; the already-retiring record keeps its own (earlier) deadline.
    let set = set.rotate(
        token("t3"),
        NOW + Duration::hours(1),
        MAX_RETIRING_TOKENS,
        Some(GRACE),
    );
    assert_eq!(set.verify("t1", NOW + GRACE), VerifyOutcome::NoMatch);
    assert_eq!(
        set.verify("t2", NOW + Duration::hours(2)),
        VerifyOutcome::MatchedRetiring
    );
    assert_eq!(
        set.verify("t2", NOW + Duration::hours(3)),
        VerifyOutcome::NoMatch
    );
}

#[test]
fn a_payload_without_an_active_token_is_rejected() {
    assert!(serde_json::from_value::<TokenSet>(serde_json::json!({ "retiring": [] })).is_err());
}

#[test]
fn serialization_round_trips_through_the_object_shape() {
    let set =
        TokenSet::mint(token("old"), NOW).rotate(token("new"), LATER, MAX_RETIRING_TOKENS, None);
    let value = serde_json::to_value(&set).unwrap();
    assert!(
        value.get("active").is_some() && value.get("retiring").is_some(),
        "expected object shape, got {value}"
    );

    let round_tripped: TokenSet = serde_json::from_value(value).unwrap();
    assert_eq!(round_tripped.active_token().peek(), "new");
    assert_eq!(round_tripped.retiring_count(), 1);
    assert_eq!(
        round_tripped.verify("old", LATER),
        VerifyOutcome::MatchedRetiring
    );
    assert_eq!(round_tripped.active.created_at, LATER);
}

#[test]
fn masked_serialization_does_not_leak_token_values() {
    let set = TokenSet::mint(token("super-secret-token"), NOW);
    let masked = hyperswitch_masking::masked_serialize(&set).unwrap();
    assert!(!masked.to_string().contains("super-secret-token"));
    let debugged = format!("{set:?}");
    assert!(!debugged.contains("super-secret-token"));
}

#[cfg(feature = "async_ext")]
mod store {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    };

    use super::*;

    /// In-memory store: the owner is a version counter so tests can see that
    /// orchestration returns the owner the store produced, and tokens are
    /// minted deterministically as `minted-1`, `minted-2`, ...
    struct MemStore {
        set: Mutex<Option<TokenSet>>,
        minted: AtomicUsize,
    }

    impl MemStore {
        fn new() -> Self {
            Self {
                set: Mutex::new(None),
                minted: AtomicUsize::new(0),
            }
        }
    }

    #[async_trait::async_trait]
    impl TokenSetStore for MemStore {
        type Owner = u32;
        type Error = std::convert::Infallible;

        const MAX_RETIRING_TOKENS: usize = 2;

        fn generate_token(&self) -> ClosedLoopToken {
            let count = self.minted.fetch_add(1, Ordering::Relaxed) + 1;
            token(&format!("minted-{count}"))
        }

        fn token_set(&self, _owner: &Self::Owner) -> Option<TokenSet> {
            self.set.lock().unwrap().clone()
        }

        async fn store_token_set(
            &self,
            owner: Self::Owner,
            token_set: TokenSet,
        ) -> Result<Self::Owner, Self::Error> {
            *self.set.lock().unwrap() = Some(token_set);
            Ok(owner + 1)
        }
    }

    #[test]
    fn the_default_generator_mints_uuid_v4_values() {
        struct DefaultGen;

        #[async_trait::async_trait]
        impl TokenSetStore for DefaultGen {
            type Owner = ();
            type Error = std::convert::Infallible;

            const MAX_RETIRING_TOKENS: usize = 2;

            fn token_set(&self, _owner: &Self::Owner) -> Option<TokenSet> {
                None
            }

            async fn store_token_set(
                &self,
                owner: Self::Owner,
                _token_set: TokenSet,
            ) -> Result<Self::Owner, Self::Error> {
                Ok(owner)
            }
        }

        let minted = DefaultGen.generate_token();
        let parsed = uuid::Uuid::parse_str(minted.peek()).unwrap();
        assert_eq!(parsed.get_version_num(), 4);
    }

    #[test]
    fn rotate_mints_then_rotates_through_the_store() {
        futures::executor::block_on(async {
            let store = MemStore::new();

            let outcome = rotate_token_set(&store, 0).await.unwrap();
            assert_eq!(outcome.owner, 1);
            assert_eq!(outcome.active_token.peek(), "minted-1");
            let set = store.token_set(&0).unwrap();
            assert_eq!(set.active_token().peek(), "minted-1");
            assert_eq!(set.retiring_count(), 0);

            let outcome = rotate_token_set(&store, outcome.owner).await.unwrap();
            assert_eq!(outcome.owner, 2);
            assert_eq!(outcome.active_token.peek(), "minted-2");
            let set = store.token_set(&0).unwrap();
            assert_eq!(set.active_token().peek(), "minted-2");
            assert_eq!(
                set.verify("minted-1", LATER),
                VerifyOutcome::MatchedRetiring
            );
        });
    }

    #[test]
    fn revoke_reports_the_count_and_skips_unconfigured_owners() {
        futures::executor::block_on(async {
            let store = MemStore::new();
            assert!(revoke_retiring_token_set(&store, 0)
                .await
                .unwrap()
                .is_none());

            rotate_token_set(&store, 0).await.unwrap();
            rotate_token_set(&store, 1).await.unwrap();
            let outcome = revoke_retiring_token_set(&store, 2).await.unwrap().unwrap();
            assert_eq!(outcome.owner, 3);
            assert_eq!(outcome.revoked_count, 1);
            let set = store.token_set(&0).unwrap();
            assert_eq!(set.verify("minted-1", LATER), VerifyOutcome::NoMatch);
            assert_eq!(set.verify("minted-2", LATER), VerifyOutcome::MatchedActive);
        });
    }
}
