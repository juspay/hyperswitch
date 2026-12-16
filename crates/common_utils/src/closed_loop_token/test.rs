#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::num::NonZeroUsize;

use time::macros::datetime;

use super::*;

const NOW: PrimitiveDateTime = datetime!(2026-01-10 12:00);
const LATER: PrimitiveDateTime = datetime!(2026-01-11 12:00);

/// Candidate-token bound used throughout the pure state-machine tests.
const MAX_CANDIDATE_TOKENS: NonZeroUsize = NonZeroUsize::new(2).unwrap();

fn token(value: &str) -> ClosedLoopToken {
    ClosedLoopToken::new(value.to_string())
}

#[test]
fn rotate_adds_a_candidate_and_leaves_the_active_token_untouched() {
    let set = TokenSet::mint(token("old"), NOW).add_candidate(
        token("new"),
        LATER,
        MAX_CANDIDATE_TOKENS,
        None,
    );
    assert_eq!(set.active_token().peek(), "old");
    assert!(!set.has_retiring());
    assert_eq!(set.candidate_count(), 1);
    assert_eq!(set.verify("old", LATER), VerifyOutcome::MatchedActive);
    assert_eq!(set.verify("new", LATER), VerifyOutcome::MatchedCandidate);
    assert_eq!(set.verify("wrong", LATER), VerifyOutcome::NoMatch);
    assert_eq!(set.verify("", LATER), VerifyOutcome::NoMatch);
}

#[test]
fn rotate_evicts_the_oldest_candidate_beyond_the_bound() {
    let mut set = TokenSet::mint(token("t1"), datetime!(2026-01-01 0:00));
    for (value, minted_at) in [
        ("c1", datetime!(2026-01-02 0:00)),
        ("c2", datetime!(2026-01-03 0:00)),
        ("c3", datetime!(2026-01-04 0:00)),
    ] {
        set = set.add_candidate(token(value), minted_at, MAX_CANDIDATE_TOKENS, None);
    }
    assert_eq!(set.active_token().peek(), "t1");
    assert_eq!(set.candidate_count(), MAX_CANDIDATE_TOKENS.get());
    assert_eq!(set.verify("c1", LATER), VerifyOutcome::NoMatch);
    assert_eq!(set.verify("c2", LATER), VerifyOutcome::MatchedCandidate);
    assert_eq!(set.verify("c3", LATER), VerifyOutcome::MatchedCandidate);
}

#[test]
fn eviction_is_by_mint_order_even_when_the_clock_steps_backwards() {
    let set = TokenSet::mint(token("t1"), NOW)
        .add_candidate(token("c1"), NOW, MAX_CANDIDATE_TOKENS, None)
        .add_candidate(token("c2"), NOW, MAX_CANDIDATE_TOKENS, None)
        // The clock steps backwards; the just-minted candidate must survive.
        .add_candidate(
            token("c3"),
            NOW - Duration::hours(1),
            MAX_CANDIDATE_TOKENS,
            None,
        );
    assert_eq!(set.verify("c1", LATER), VerifyOutcome::NoMatch);
    assert_eq!(set.verify("c2", LATER), VerifyOutcome::MatchedCandidate);
    assert_eq!(set.verify("c3", LATER), VerifyOutcome::MatchedCandidate);
}

#[test]
fn promotion_swaps_the_verified_candidate_in_and_drops_the_rest() {
    let set = TokenSet::mint(token("old"), NOW)
        .add_candidate(token("new"), NOW, MAX_CANDIDATE_TOKENS, None)
        .add_candidate(token("stale"), NOW, MAX_CANDIDATE_TOKENS, None);

    let promoted = set.promote_candidate("new", NOW, None).unwrap();
    assert_eq!(promoted.active_token().peek(), "new");
    assert!(promoted.has_retiring());
    assert_eq!(promoted.candidate_count(), 0);
    assert_eq!(promoted.verify("new", LATER), VerifyOutcome::MatchedActive);
    // The demoted token keeps verifying (the grace period).
    assert_eq!(
        promoted.verify("old", LATER),
        VerifyOutcome::MatchedRetiring
    );
    // The unverified candidate is gone.
    assert_eq!(promoted.verify("stale", LATER), VerifyOutcome::NoMatch);
}

#[test]
fn promotion_requires_a_matching_live_candidate() {
    let set = TokenSet::mint(token("old"), NOW).add_candidate(
        token("new"),
        NOW,
        MAX_CANDIDATE_TOKENS,
        None,
    );
    // Only candidates are promotable: not the active token, not unknown values.
    assert!(set.clone().promote_candidate("old", NOW, None).is_none());
    assert!(set.clone().promote_candidate("wrong", NOW, None).is_none());
    assert!(set.clone().promote_candidate("", NOW, None).is_none());

    // Nor the retiring token.
    let set = set
        .promote_candidate("new", NOW, None)
        .unwrap()
        .add_candidate(token("next"), NOW, MAX_CANDIDATE_TOKENS, None);
    assert!(set.promote_candidate("old", NOW, None).is_none());
}

#[test]
fn an_expired_candidate_neither_verifies_nor_promotes() {
    const TTL: Duration = Duration::hours(2);

    let set = TokenSet::mint(token("t1"), NOW).add_candidate(
        token("c1"),
        NOW,
        MAX_CANDIDATE_TOKENS,
        Some(TTL),
    );
    // Live strictly before the cutoff, dead at/after.
    assert_eq!(
        set.verify("c1", NOW + Duration::hours(1)),
        VerifyOutcome::MatchedCandidate
    );
    assert_eq!(set.verify("c1", NOW + TTL), VerifyOutcome::NoMatch);
    assert!(set
        .clone()
        .promote_candidate("c1", NOW + TTL, None)
        .is_none());
    assert!(set.promote_candidate("c1", NOW, None).is_some());
}

#[test]
fn promotion_replaces_the_previous_retiring_token() {
    let set = TokenSet::mint(token("t1"), NOW)
        .add_candidate(token("t2"), NOW, MAX_CANDIDATE_TOKENS, None)
        .promote_candidate("t2", NOW, None)
        .unwrap()
        .add_candidate(token("t3"), NOW, MAX_CANDIDATE_TOKENS, None)
        .promote_candidate("t3", NOW, None)
        .unwrap();
    assert_eq!(set.active_token().peek(), "t3");
    assert_eq!(set.verify("t2", LATER), VerifyOutcome::MatchedRetiring);
    // Only one retiring slot: the older demoted token stopped verifying.
    assert_eq!(set.verify("t1", LATER), VerifyOutcome::NoMatch);
}

#[test]
fn promotion_grace_period_expires_the_demoted_token() {
    const GRACE: Duration = Duration::hours(2);

    let set = TokenSet::mint(token("old"), NOW)
        .add_candidate(token("new"), NOW, MAX_CANDIDATE_TOKENS, None)
        .promote_candidate("new", NOW, Some(GRACE))
        .unwrap();
    // Live strictly before the cutoff, dead at/after.
    assert_eq!(
        set.verify("old", NOW + Duration::hours(1)),
        VerifyOutcome::MatchedRetiring
    );
    assert_eq!(set.verify("old", NOW + GRACE), VerifyOutcome::NoMatch);
    // The promoted token is not time-bounded.
    assert_eq!(set.verify("new", NOW + GRACE), VerifyOutcome::MatchedActive);
}

#[test]
fn revoke_retiring_drops_only_the_retiring_token_and_is_idempotent() {
    let set = TokenSet::mint(token("old"), NOW)
        .add_candidate(token("new"), NOW, MAX_CANDIDATE_TOKENS, None)
        .add_candidate(token("pending"), NOW, MAX_CANDIDATE_TOKENS, None)
        .promote_candidate("new", NOW, None)
        .unwrap()
        .add_candidate(token("pending"), NOW, MAX_CANDIDATE_TOKENS, None)
        .revoke_retiring()
        .revoke_retiring();
    assert!(!set.has_retiring());
    assert_eq!(set.verify("old", LATER), VerifyOutcome::NoMatch);
    assert_eq!(set.verify("new", LATER), VerifyOutcome::MatchedActive);
    assert_eq!(
        set.verify("pending", LATER),
        VerifyOutcome::MatchedCandidate
    );
}

#[test]
fn retiring_token_accessor_tracks_the_lifecycle_and_hides_expiry() {
    let set = TokenSet::mint(token("old"), NOW).add_candidate(
        token("new"),
        NOW,
        MAX_CANDIDATE_TOKENS,
        None,
    );
    assert!(set.retiring_token(LATER).is_none());

    let promoted = set.promote_candidate("new", NOW, None).unwrap();
    assert_eq!(promoted.retiring_token(LATER).unwrap().peek(), "old");
    assert!(promoted
        .clone()
        .revoke_retiring()
        .retiring_token(LATER)
        .is_none());

    // A grace-period expiry hides the retiring token once it stops verifying.
    let promoted = TokenSet::mint(token("old"), NOW)
        .add_candidate(token("new"), NOW, MAX_CANDIDATE_TOKENS, None)
        .promote_candidate("new", NOW, Some(Duration::hours(1)))
        .unwrap();
    assert_eq!(promoted.retiring_token(NOW).unwrap().peek(), "old");
    assert!(promoted.retiring_token(LATER).is_none());
}

#[test]
fn a_payload_without_an_active_token_is_rejected() {
    assert!(serde_json::from_value::<TokenSet>(serde_json::json!({ "candidates": [] })).is_err());
}

#[test]
fn serialization_round_trips_through_the_object_shape() {
    let set = TokenSet::mint(token("old"), NOW)
        .add_candidate(token("new"), LATER, MAX_CANDIDATE_TOKENS, None)
        .promote_candidate("new", LATER, None)
        .unwrap();
    let value = serde_json::to_value(&set).unwrap();
    assert!(
        value.get("active").is_some() && value.get("retiring").is_some(),
        "expected object shape, got {value}"
    );

    let round_tripped: TokenSet = serde_json::from_value(value).unwrap();
    assert_eq!(round_tripped.active_token().peek(), "new");
    assert!(round_tripped.has_retiring());
    assert_eq!(round_tripped.candidate_count(), 0);
    assert_eq!(
        round_tripped.verify("old", LATER),
        VerifyOutcome::MatchedRetiring
    );
    assert_eq!(round_tripped.active.created_at, LATER);
}

#[test]
fn a_minimal_payload_with_only_an_active_token_is_accepted() {
    let set: TokenSet = serde_json::from_value(serde_json::json!({
        "active": { "token": "t1", "created_at": "2026-01-10T12:00:00.000Z" },
    }))
    .unwrap();
    assert_eq!(set.active_token().peek(), "t1");
    assert!(!set.has_retiring());
    assert_eq!(set.candidate_count(), 0);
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

        fn max_candidate_tokens(&self) -> NonZeroUsize {
            MAX_CANDIDATE_TOKENS
        }

        fn generate_token(&self) -> ClosedLoopToken {
            let count = self.minted.fetch_add(1, Ordering::Relaxed) + 1;
            token(&format!("minted-{count}"))
        }

        fn load_token_set(&self, _owner: &Self::Owner) -> Option<TokenSet> {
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

            fn max_candidate_tokens(&self) -> NonZeroUsize {
                MAX_CANDIDATE_TOKENS
            }

            fn load_token_set(&self, _owner: &Self::Owner) -> Option<TokenSet> {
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
    fn rotate_mints_an_active_token_first_and_candidates_after() {
        futures::executor::block_on(async {
            let store = MemStore::new();

            let outcome = mint_token(&store, 0).await.unwrap();
            assert_eq!(outcome.owner, 1);
            assert_eq!(outcome.new_token.peek(), "minted-1");
            assert!(!outcome.pending_verification);
            let set = store.load_token_set(&0).unwrap();
            assert_eq!(set.active_token().peek(), "minted-1");
            assert_eq!(set.candidate_count(), 0);

            let outcome = mint_token(&store, outcome.owner).await.unwrap();
            assert_eq!(outcome.owner, 2);
            assert_eq!(outcome.new_token.peek(), "minted-2");
            assert!(outcome.pending_verification);
            let set = store.load_token_set(&0).unwrap();
            // The active token is untouched until the candidate is promoted.
            assert_eq!(set.active_token().peek(), "minted-1");
            assert_eq!(
                set.verify("minted-2", LATER),
                VerifyOutcome::MatchedCandidate
            );
        });
    }

    #[test]
    fn promote_swaps_the_verified_candidate_through_the_store() {
        futures::executor::block_on(async {
            let store = MemStore::new();
            // No set configured: nothing to promote, nothing written.
            assert!(promote_candidate_token_set(&store, 0, "minted-1")
                .await
                .unwrap()
                .is_none());

            mint_token(&store, 0).await.unwrap();
            mint_token(&store, 1).await.unwrap();

            // A non-candidate value does not promote.
            assert!(promote_candidate_token_set(&store, 2, "minted-1")
                .await
                .unwrap()
                .is_none());

            let outcome = promote_candidate_token_set(&store, 2, "minted-2")
                .await
                .unwrap()
                .unwrap();
            assert_eq!(outcome.owner, 3);
            let set = store.load_token_set(&0).unwrap();
            assert_eq!(set.active_token().peek(), "minted-2");
            assert_eq!(
                set.verify("minted-1", LATER),
                VerifyOutcome::MatchedRetiring
            );
        });
    }

    #[test]
    fn revoke_reports_whether_a_retiring_token_was_dropped() {
        futures::executor::block_on(async {
            let store = MemStore::new();
            assert!(revoke_retiring_token_set(&store, 0)
                .await
                .unwrap()
                .is_none());

            mint_token(&store, 0).await.unwrap();
            // Nothing retiring yet: the write happens but revokes nothing.
            let outcome = revoke_retiring_token_set(&store, 1).await.unwrap().unwrap();
            assert!(!outcome.revoked);

            mint_token(&store, 2).await.unwrap();
            promote_candidate_token_set(&store, 3, "minted-2")
                .await
                .unwrap()
                .unwrap();
            let outcome = revoke_retiring_token_set(&store, 4).await.unwrap().unwrap();
            assert_eq!(outcome.owner, 5);
            assert!(outcome.revoked);
            let set = store.load_token_set(&0).unwrap();
            assert_eq!(set.verify("minted-1", LATER), VerifyOutcome::NoMatch);
            assert_eq!(set.verify("minted-2", LATER), VerifyOutcome::MatchedActive);
        });
    }
}
