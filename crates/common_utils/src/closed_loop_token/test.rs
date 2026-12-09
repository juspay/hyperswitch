#![allow(clippy::unwrap_used, clippy::expect_used)]

use time::macros::datetime;

use super::*;

const NOW: PrimitiveDateTime = datetime!(2026-01-10 12:00);
const LATER: PrimitiveDateTime = datetime!(2026-01-11 12:00);

fn token(value: &str) -> ClosedLoopToken {
    ClosedLoopToken::new(value.to_string())
}

#[test]
fn new_set_has_a_single_active_token() {
    let set = TokenSet::new(token("t1"), NOW);
    assert_eq!(set.active_token().unwrap().peek(), "t1");
    assert_eq!(set.retiring_count(), 0);
    let record = set.records.first().unwrap();
    assert_eq!(record.created_at, NOW);
    assert_eq!(record.expires_at, None);
}

#[test]
fn rotate_keeps_the_old_token_verifying_and_activates_the_new_one() {
    let set = TokenSet::new(token("old"), NOW).rotate(token("new"), LATER);
    assert_eq!(set.active_token().unwrap().peek(), "new");
    assert_eq!(set.retiring_count(), 1);
    assert_eq!(set.verify("old", LATER), VerifyOutcome::MatchedRetiring);
    assert_eq!(set.verify("new", LATER), VerifyOutcome::MatchedActive);
}

#[test]
fn rotate_evicts_the_oldest_retiring_token_beyond_the_bound() {
    let mut set = TokenSet::new(token("t1"), datetime!(2026-01-01 0:00));
    for (value, minted_at) in [
        ("t2", datetime!(2026-01-02 0:00)),
        ("t3", datetime!(2026-01-03 0:00)),
        ("t4", datetime!(2026-01-04 0:00)),
    ] {
        set = set.rotate(token(value), minted_at);
    }
    assert_eq!(set.active_token().unwrap().peek(), "t4");
    assert_eq!(set.retiring_count(), MAX_RETIRING_TOKENS);
    assert_eq!(set.verify("t1", LATER), VerifyOutcome::NoMatch);
    assert_eq!(set.verify("t2", LATER), VerifyOutcome::MatchedRetiring);
    assert_eq!(set.verify("t3", LATER), VerifyOutcome::MatchedRetiring);
}

#[test]
fn revoke_retiring_drops_only_retiring_tokens_and_is_idempotent() {
    let set = TokenSet::new(token("old"), NOW)
        .rotate(token("new"), LATER)
        .revoke_retiring()
        .revoke_retiring();
    assert_eq!(set.retiring_count(), 0);
    assert_eq!(set.verify("old", LATER), VerifyOutcome::NoMatch);
    assert_eq!(set.verify("new", LATER), VerifyOutcome::MatchedActive);
}

#[test]
fn verify_rejects_wrong_and_expired_tokens() {
    let mut set = TokenSet::new(token("old"), NOW).rotate(token("new"), NOW);
    assert_eq!(set.verify("wrong", NOW), VerifyOutcome::NoMatch);
    assert_eq!(set.verify("", NOW), VerifyOutcome::NoMatch);

    // Expire the retiring record: live strictly before, dead at/after.
    set.records.first_mut().unwrap().expires_at = Some(LATER);
    assert_eq!(set.verify("old", NOW), VerifyOutcome::MatchedRetiring);
    assert_eq!(set.verify("old", LATER), VerifyOutcome::NoMatch);

    // An expired active token also stops verifying.
    set.records.get_mut(1).unwrap().expires_at = Some(LATER);
    assert_eq!(set.verify("new", LATER), VerifyOutcome::NoMatch);
}

#[test]
fn a_bare_string_payload_is_rejected() {
    assert!(serde_json::from_value::<TokenSet>(serde_json::json!(
        "d9dc53cc-0f30-4bd3-a9e0-cbdf9c7a3d8f"
    ))
    .is_err());
}

#[test]
fn serialization_round_trips_through_the_object_shape() {
    let set = TokenSet::new(token("old"), NOW).rotate(token("new"), LATER);
    let value = serde_json::to_value(&set).unwrap();
    assert!(
        value.get("records").is_some(),
        "expected object shape, got {value}"
    );

    let round_tripped: TokenSet = serde_json::from_value(value).unwrap();
    assert_eq!(round_tripped.active_token().unwrap().peek(), "new");
    assert_eq!(round_tripped.retiring_count(), 1);
    assert_eq!(
        round_tripped.verify("old", LATER),
        VerifyOutcome::MatchedRetiring
    );
    assert_eq!(round_tripped.records.get(1).unwrap().created_at, LATER);
}

#[test]
fn masked_serialization_does_not_leak_token_values() {
    let set = TokenSet::new(token("super-secret-token"), NOW);
    let masked = hyperswitch_masking::masked_serialize(&set).unwrap();
    assert!(!masked.to_string().contains("super-secret-token"));
    let debugged = format!("{set:?}");
    assert!(!debugged.contains("super-secret-token"));
}

#[cfg(feature = "async_ext")]
mod store {
    use std::sync::Mutex;

    use super::*;

    /// In-memory store: the owner is a version counter so tests can see
    /// that orchestration returns the owner the store produced.
    struct MemStore(Mutex<Option<TokenSet>>);

    #[async_trait::async_trait]
    impl TokenSetStore for MemStore {
        type Owner = u32;
        type Error = std::convert::Infallible;

        fn token_set(&self, _owner: &Self::Owner) -> Option<TokenSet> {
            self.0.lock().unwrap().clone()
        }

        async fn store_token_set(
            &self,
            owner: Self::Owner,
            token_set: TokenSet,
        ) -> Result<Self::Owner, Self::Error> {
            *self.0.lock().unwrap() = Some(token_set);
            Ok(owner + 1)
        }
    }

    #[test]
    fn rotate_mints_then_rotates_through_the_store() {
        futures::executor::block_on(async {
            let store = MemStore(Mutex::new(None));

            let owner = rotate_token_set(&store, 0, token("first"), NOW)
                .await
                .unwrap();
            assert_eq!(owner, 1);
            let set = store.token_set(&0).unwrap();
            assert_eq!(set.active_token().unwrap().peek(), "first");
            assert_eq!(set.retiring_count(), 0);

            let owner = rotate_token_set(&store, owner, token("second"), LATER)
                .await
                .unwrap();
            assert_eq!(owner, 2);
            let set = store.token_set(&0).unwrap();
            assert_eq!(set.active_token().unwrap().peek(), "second");
            assert_eq!(set.verify("first", LATER), VerifyOutcome::MatchedRetiring);
        });
    }

    #[test]
    fn revoke_reports_the_count_and_skips_unconfigured_owners() {
        futures::executor::block_on(async {
            let store = MemStore(Mutex::new(None));
            assert!(revoke_retiring_token_set(&store, 0)
                .await
                .unwrap()
                .is_none());

            rotate_token_set(&store, 0, token("first"), NOW)
                .await
                .unwrap();
            rotate_token_set(&store, 1, token("second"), LATER)
                .await
                .unwrap();
            let outcome = revoke_retiring_token_set(&store, 2).await.unwrap().unwrap();
            assert_eq!(outcome.owner, 3);
            assert_eq!(outcome.revoked_count, 1);
            let set = store.token_set(&0).unwrap();
            assert_eq!(set.verify("first", LATER), VerifyOutcome::NoMatch);
            assert_eq!(set.verify("second", LATER), VerifyOutcome::MatchedActive);
        });
    }
}
