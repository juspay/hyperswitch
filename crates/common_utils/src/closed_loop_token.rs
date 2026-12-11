//! A generic framework for "closed loop" tokens: secrets shared only between a
//! merchant, a connector, and Hyperswitch, and never exposed anywhere else.
//!
//! The framework is a pure state machine over a serializable [`TokenSet`] — it
//! performs no I/O, holds no clock, and generates no randomness. Each use case
//! (purpose) implements [`TokenSetStore`], which supplies the token generator
//! and persistence (typically an encrypted JSON column next to the owning
//! entity); the orchestration functions read the clock themselves, while
//! verification takes `now` from the caller.
//!
//! Lifecycle: a set holds exactly one active token, at most one retiring
//! token, and a bounded number of candidate tokens. Rotation is a two-phase
//! handoff:
//!
//! 1. [`rotate_token_set`] mints a **candidate** token; the active token is
//!    untouched, so nothing breaks if the counterparty never adopts it.
//! 2. Once the candidate is seen working — the counterparty presents it and
//!    [`TokenSet::verify`] reports [`VerifyOutcome::MatchedCandidate`] —
//!    [`promote_candidate_token_set`] promotes it to active. The previously
//!    active token becomes the retiring token (it keeps verifying — the grace
//!    period, optionally time-bounded by
//!    [`TokenSetStore::RETIRING_GRACE_PERIOD`]), and the remaining candidates
//!    are dropped.
//! 3. [`revoke_retiring_token_set`] drops the retiring token once the
//!    counterparty has fully switched over.

use hyperswitch_masking::{PeekInterface, Secret};
use subtle::ConstantTimeEq;
use time::{Duration, PrimitiveDateTime};

/// An opaque closed-loop token value.
///
/// The state machine never generates token values; values come from
/// [`TokenSetStore::generate_token`], which defaults to a UUIDv4 and can be
/// overridden per purpose.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct ClosedLoopToken(Secret<String>);

impl ClosedLoopToken {
    /// Wraps a freshly generated token value.
    pub fn new(value: String) -> Self {
        Self(Secret::new(value))
    }

    /// Returns the token value for embedding into an outbound artifact (e.g. a
    /// webhook URL). Treat the returned value as a secret.
    pub fn peek(&self) -> &str {
        self.0.peek()
    }

    /// Constant-time comparison against a presented value.
    ///
    /// `subtle`'s slice comparison already yields an unconditional `false` for
    /// length mismatches; the length itself is not considered secret.
    fn ct_matches(&self, presented: &str) -> bool {
        bool::from(self.0.peek().as_bytes().ct_eq(presented.as_bytes()))
    }
}

/// One token together with its lifecycle metadata.
///
/// A record carries no status field: whether a token is active, retiring, or
/// a candidate is positional — it depends on which field of the owning
/// [`TokenSet`] holds it.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct TokenRecord {
    /// The token value.
    pub token: ClosedLoopToken,
    /// When this token was minted.
    #[serde(with = "crate::custom_serde::iso8601")]
    pub created_at: PrimitiveDateTime,
    /// Hard cutoff after which this token stops verifying. `None` means the
    /// token never expires on its own (it only dies by revocation or
    /// eviction).
    #[serde(
        default,
        with = "crate::custom_serde::iso8601::option",
        skip_serializing_if = "Option::is_none"
    )]
    pub expires_at: Option<PrimitiveDateTime>,
}

impl TokenRecord {
    /// Whether this token is still alive (not expired) at `now`.
    fn is_live(&self, now: PrimitiveDateTime) -> bool {
        self.expires_at.is_none_or(|expires_at| now < expires_at)
    }
}

/// The outcome of verifying a presented value against a [`TokenSet`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerifyOutcome {
    /// The presented value matched the active token.
    MatchedActive,
    /// The presented value matched a candidate token: authentication succeeds,
    /// and the candidate has now been seen working — the signal to promote it
    /// via [`promote_candidate_token_set`].
    MatchedCandidate,
    /// The presented value matched the retiring token: authentication
    /// succeeds, but the counterparty has not yet fully switched to the
    /// active token.
    MatchedRetiring,
    /// The presented value matched no live token.
    NoMatch,
}

impl VerifyOutcome {
    /// Whether this outcome authenticates the presented value.
    pub fn is_match(&self) -> bool {
        matches!(
            self,
            Self::MatchedActive | Self::MatchedCandidate | Self::MatchedRetiring
        )
    }
}

/// A set of closed-loop tokens for one owner and purpose.
///
/// The shape encodes the invariants: a set always holds exactly one active
/// record and at most one retiring record, and the transition methods keep
/// `candidates` within the bound passed to the last rotation. A payload with
/// no active token (or more than one of anything singular) cannot even be
/// deserialized.
///
/// Sets are created and transitioned exclusively through the [`TokenSetStore`]
/// orchestration functions ([`rotate_token_set`],
/// [`promote_candidate_token_set`], [`revoke_retiring_token_set`]); the
/// constructor and the transition methods are private to this module.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct TokenSet {
    /// The current token: the one the counterparty is expected to present.
    active: TokenRecord,
    /// The token demoted by the last promotion, still accepted during the
    /// rotation grace period.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    retiring: Option<TokenRecord>,
    /// Freshly minted tokens advertised to the counterparty but not yet seen
    /// working; promotion swaps one of these in as the active token.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    candidates: Vec<TokenRecord>,
}

impl TokenSet {
    /// Creates a set holding a single active token minted at `now` (no
    /// retiring token, no candidates). Private: public creation goes through
    /// [`rotate_token_set`].
    // The transition methods are only reachable through the `async_ext`-gated
    // orchestration functions (and the tests), so an `async_ext`-less build
    // sees them as dead code.
    #[allow(dead_code)]
    fn mint(token: ClosedLoopToken, now: PrimitiveDateTime) -> Self {
        Self {
            active: TokenRecord {
                token,
                created_at: now,
                expires_at: None,
            },
            retiring: None,
            candidates: Vec::new(),
        }
    }

    /// Adds a candidate token minted at `now`. The active and retiring tokens
    /// are untouched. Candidates beyond `max_candidate_tokens` are evicted
    /// oldest-first and stop verifying immediately.
    #[allow(dead_code)]
    fn add_candidate(
        mut self,
        token: ClosedLoopToken,
        now: PrimitiveDateTime,
        max_candidate_tokens: usize,
    ) -> Self {
        self.candidates.push(TokenRecord {
            token,
            created_at: now,
            expires_at: None,
        });
        self.candidates.sort_by_key(|record| record.created_at);
        let excess = self.candidates.len().saturating_sub(max_candidate_tokens);
        self.candidates.drain(..excess);
        self
    }

    /// Promotes the candidate matching `presented` to active: the previously
    /// active token becomes the retiring token (replacing any token already
    /// retiring, which stops verifying), and every other candidate is dropped.
    /// Returns `None` (leaving nothing to persist) when no live candidate
    /// matches.
    ///
    /// With a `retiring_grace_period`, the demoted record is given an expiry
    /// of `now + grace` (an active record is always unbounded, so nothing is
    /// overwritten).
    #[allow(dead_code)]
    fn promote_candidate(
        mut self,
        presented: &str,
        now: PrimitiveDateTime,
        retiring_grace_period: Option<Duration>,
    ) -> Option<Self> {
        let index = self
            .candidates
            .iter()
            .position(|record| record.token.ct_matches(presented) && record.is_live(now))?;
        let promoted = self.candidates.swap_remove(index);
        let mut demoted = self.active;
        demoted.expires_at = retiring_grace_period.map(|grace| now + grace);
        Some(Self {
            active: promoted,
            retiring: Some(demoted),
            candidates: Vec::new(),
        })
    }

    /// Drops the retiring token, ending the grace period. The active token
    /// and the candidates are never touched. Idempotent.
    #[allow(dead_code)]
    fn revoke_retiring(self) -> Self {
        Self {
            retiring: None,
            ..self
        }
    }

    /// Verifies a presented value against every live record.
    ///
    /// The scan is constant-time per candidate and never returns early, so the
    /// response time does not reveal which record (if any) matched. An active
    /// match takes precedence over a candidate match, which takes precedence
    /// over a retiring match.
    pub fn verify(&self, presented: &str, now: PrimitiveDateTime) -> VerifyOutcome {
        let check =
            |record: &TokenRecord| record.token.ct_matches(presented) && record.is_live(now);
        let matched_active = check(&self.active);
        let mut matched_retiring = false;
        if let Some(record) = &self.retiring {
            matched_retiring = check(record);
        }
        let mut matched_candidate = false;
        for record in &self.candidates {
            matched_candidate |= check(record);
        }
        if matched_active {
            VerifyOutcome::MatchedActive
        } else if matched_candidate {
            VerifyOutcome::MatchedCandidate
        } else if matched_retiring {
            VerifyOutcome::MatchedRetiring
        } else {
            VerifyOutcome::NoMatch
        }
    }

    /// Returns the active token, the one the counterparty is expected to
    /// present.
    pub fn active_token(&self) -> &ClosedLoopToken {
        &self.active.token
    }

    /// Whether a retiring token is currently held.
    pub fn has_retiring(&self) -> bool {
        self.retiring.is_some()
    }

    /// Number of candidate tokens currently held.
    pub fn candidate_count(&self) -> usize {
        self.candidates.len()
    }
}

/// Persistence contract for a [`TokenSet`].
///
/// The framework never talks to storage itself; each purpose implements this
/// trait over wherever its token set lives (e.g. the connector webhook purpose
/// stores it as an encrypted column on the merchant connector account), and the
/// lifecycle orchestration functions ([`rotate_token_set`],
/// [`promote_candidate_token_set`], [`revoke_retiring_token_set`]) read and
/// write exclusively through it.
#[cfg(feature = "async_ext")]
#[async_trait::async_trait]
pub trait TokenSetStore {
    /// The entity the token set belongs to (already loaded by the caller).
    type Owner: Send;
    /// The storage error type.
    type Error;

    /// Maximum number of unverified candidate tokens this store keeps in a
    /// set; rotating beyond this bound evicts the oldest candidate, which
    /// stops verifying immediately.
    const MAX_CANDIDATE_TOKENS: usize;

    /// How long the demoted token keeps verifying after the promotion that
    /// demoted it. `None` (the default) means the retiring token only dies by
    /// revocation or by being replaced at the next promotion.
    const RETIRING_GRACE_PERIOD: Option<Duration> = None;

    /// Mints a fresh token value for this purpose: a UUIDv4 by default.
    /// Override to change the format, length, or entropy source.
    fn generate_token(&self) -> ClosedLoopToken {
        ClosedLoopToken::new(crate::generate_uuid_v4().to_string())
    }

    /// Reads the owner's current token set, if one is configured.
    fn token_set(&self, owner: &Self::Owner) -> Option<TokenSet>;

    /// Persists the token set on the owner, returning the updated owner.
    async fn store_token_set(
        &self,
        owner: Self::Owner,
        token_set: TokenSet,
    ) -> Result<Self::Owner, Self::Error>;
}

/// The result of [`rotate_token_set`].
#[cfg(feature = "async_ext")]
#[derive(Debug)]
pub struct RotateOutcome<Owner> {
    /// The updated owner.
    pub owner: Owner,
    /// The freshly minted token, ready to advertise to the counterparty: the
    /// new active token when the owner had no set configured, otherwise a
    /// candidate awaiting verification.
    pub new_token: ClosedLoopToken,
    /// Whether the minted token is a candidate that still has to be seen
    /// working (and then promoted) before it becomes the active token.
    pub pending_verification: bool,
}

/// Rotates the owner's token set and persists it: generates a token via
/// [`TokenSetStore::generate_token`] and adds it as a candidate — the active
/// token is untouched until the candidate is verified and promoted via
/// [`promote_candidate_token_set`]. When the owner has no set configured, the
/// generated token directly becomes the active token of a fresh set.
#[cfg(feature = "async_ext")]
pub async fn rotate_token_set<S>(
    store: &S,
    owner: S::Owner,
) -> Result<RotateOutcome<S::Owner>, S::Error>
where
    S: TokenSetStore + Sync,
{
    let now = crate::date_time::now();
    let generated = store.generate_token();
    let new_token = generated.clone();
    let (token_set, pending_verification) = match store.token_set(&owner) {
        Some(existing) => (
            existing.add_candidate(generated, now, S::MAX_CANDIDATE_TOKENS),
            true,
        ),
        None => (TokenSet::mint(generated, now), false),
    };
    let owner = store.store_token_set(owner, token_set).await?;
    Ok(RotateOutcome {
        owner,
        new_token,
        pending_verification,
    })
}

/// The result of [`promote_candidate_token_set`].
#[cfg(feature = "async_ext")]
#[derive(Debug)]
pub struct PromoteOutcome<Owner> {
    /// The updated owner.
    pub owner: Owner,
}

/// Promotes the candidate matching `presented` to the active token and
/// persists the set: call this once the candidate has been verified in use
/// ([`TokenSet::verify`] returned [`VerifyOutcome::MatchedCandidate`]). The
/// previously active token becomes the retiring token and the remaining
/// candidates are dropped. Returns `None` (without writing) when the owner has
/// no token set configured or no live candidate matches.
#[cfg(feature = "async_ext")]
pub async fn promote_candidate_token_set<S>(
    store: &S,
    owner: S::Owner,
    presented: &str,
) -> Result<Option<PromoteOutcome<S::Owner>>, S::Error>
where
    S: TokenSetStore + Sync,
{
    let now = crate::date_time::now();
    let Some(token_set) = store.token_set(&owner) else {
        return Ok(None);
    };
    let Some(promoted) = token_set.promote_candidate(presented, now, S::RETIRING_GRACE_PERIOD)
    else {
        return Ok(None);
    };
    let owner = store.store_token_set(owner, promoted).await?;
    Ok(Some(PromoteOutcome { owner }))
}

/// The result of [`revoke_retiring_token_set`].
#[cfg(feature = "async_ext")]
#[derive(Debug)]
pub struct RevokeRetiringOutcome<Owner> {
    /// The updated owner.
    pub owner: Owner,
    /// Whether a retiring token was actually revoked.
    pub revoked: bool,
}

/// Drops the retiring token from the owner's token set and persists it,
/// ending the rotation grace period. Returns `None` (without writing) when the
/// owner has no token set configured.
#[cfg(feature = "async_ext")]
pub async fn revoke_retiring_token_set<S>(
    store: &S,
    owner: S::Owner,
) -> Result<Option<RevokeRetiringOutcome<S::Owner>>, S::Error>
where
    S: TokenSetStore + Sync,
{
    let Some(token_set) = store.token_set(&owner) else {
        return Ok(None);
    };
    let revoked = token_set.has_retiring();
    let owner = store
        .store_token_set(owner, token_set.revoke_retiring())
        .await?;
    Ok(Some(RevokeRetiringOutcome { owner, revoked }))
}

#[cfg(test)]
mod test;
