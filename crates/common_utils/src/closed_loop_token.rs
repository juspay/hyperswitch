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
//! Lifecycle: a set holds exactly one active token and a bounded number of
//! retiring tokens. [`rotate_token_set`] demotes the active token to retiring
//! (it keeps verifying — the grace period, optionally time-bounded by
//! [`TokenSetStore::RETIRING_GRACE_PERIOD`]) and mints a new active one;
//! [`revoke_retiring_token_set`] drops the retiring tokens once the
//! counterparty has switched over.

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
/// A record carries no status field: whether a token is active or retiring is
/// positional — it depends on which field of the owning [`TokenSet`] holds it.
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
    /// The presented value matched a retiring token: authentication succeeds,
    /// but the counterparty has not yet switched to the active token.
    MatchedRetiring,
    /// The presented value matched no live token.
    NoMatch,
}

impl VerifyOutcome {
    /// Whether this outcome authenticates the presented value.
    pub fn is_match(&self) -> bool {
        matches!(self, Self::MatchedActive | Self::MatchedRetiring)
    }
}

/// A set of closed-loop tokens for one owner and purpose.
///
/// The shape encodes the invariants: a set always holds exactly one active
/// record, and the transition methods keep `retiring` within the bound passed
/// to the last rotation. A payload with no active token (or more than one)
/// cannot even be deserialized.
///
/// Sets are created and transitioned exclusively through the [`TokenSetStore`]
/// orchestration functions ([`rotate_token_set`],
/// [`revoke_retiring_token_set`]), which supply the storage implementation's
/// [`TokenSetStore::MAX_RETIRING_TOKENS`] as the bound; the constructor and
/// the transition methods are private to this module.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct TokenSet {
    /// The current token: the one advertised to the counterparty.
    active: TokenRecord,
    /// Previous tokens still accepted during the rotation grace period.
    retiring: Vec<TokenRecord>,
}

impl TokenSet {
    /// Creates a set holding a single active token minted at `now`. Private:
    /// public creation goes through [`rotate_token_set`].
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
            retiring: Vec::new(),
        }
    }

    /// Rotates the set: the active record is demoted to retiring (it keeps
    /// verifying — the grace period), and `new_token` becomes the active
    /// token. Retiring records beyond `max_retiring_tokens` are evicted
    /// oldest-first and stop verifying immediately.
    ///
    /// With a `retiring_grace_period`, the demoted record is given an expiry
    /// of `now + grace` (an active record is always unbounded, so nothing is
    /// overwritten); records demoted by earlier rotations keep the deadlines
    /// they were stamped with.
    #[allow(dead_code)]
    fn rotate(
        self,
        new_token: ClosedLoopToken,
        now: PrimitiveDateTime,
        max_retiring_tokens: usize,
        retiring_grace_period: Option<Duration>,
    ) -> Self {
        let mut demoted = self.active;
        demoted.expires_at = retiring_grace_period.map(|grace| now + grace);
        let mut retiring = self
            .retiring
            .into_iter()
            .chain(std::iter::once(demoted))
            .collect::<Vec<_>>();
        retiring.sort_by_key(|record| record.created_at);
        let keep_from = retiring.len().saturating_sub(max_retiring_tokens);
        Self {
            active: TokenRecord {
                token: new_token,
                created_at: now,
                expires_at: None,
            },
            retiring: retiring.split_off(keep_from),
        }
    }

    /// Drops every retiring record, ending the grace period. The active token
    /// is never touched. Idempotent.
    #[allow(dead_code)]
    fn revoke_retiring(self) -> Self {
        Self {
            retiring: Vec::new(),
            ..self
        }
    }

    /// Verifies a presented value against every live record.
    ///
    /// The scan is constant-time per candidate and never returns early, so the
    /// response time does not reveal which record (if any) matched. An active
    /// match takes precedence over a retiring one.
    pub fn verify(&self, presented: &str, now: PrimitiveDateTime) -> VerifyOutcome {
        let matched_active = self.active.token.ct_matches(presented) && self.active.is_live(now);
        let mut matched_retiring = false;
        for record in &self.retiring {
            matched_retiring |= record.token.ct_matches(presented) && record.is_live(now);
        }
        if matched_active {
            VerifyOutcome::MatchedActive
        } else if matched_retiring {
            VerifyOutcome::MatchedRetiring
        } else {
            VerifyOutcome::NoMatch
        }
    }

    /// Returns the active token, the one to advertise to the counterparty.
    pub fn active_token(&self) -> &ClosedLoopToken {
        &self.active.token
    }

    /// Number of retiring records currently held.
    pub fn retiring_count(&self) -> usize {
        self.retiring.len()
    }
}

/// Persistence contract for a [`TokenSet`].
///
/// The framework never talks to storage itself; each purpose implements this
/// trait over wherever its token set lives (e.g. the connector webhook purpose
/// stores it as an encrypted column on the merchant connector account), and the
/// lifecycle orchestration functions ([`rotate_token_set`],
/// [`revoke_retiring_token_set`]) read and write exclusively through it.
#[cfg(feature = "async_ext")]
#[async_trait::async_trait]
pub trait TokenSetStore {
    /// The entity the token set belongs to (already loaded by the caller).
    type Owner: Send;
    /// The storage error type.
    type Error;

    /// Maximum number of retiring tokens this store keeps in a set; rotating
    /// beyond this bound evicts the oldest retiring token, which stops
    /// verifying immediately.
    const MAX_RETIRING_TOKENS: usize;

    /// How long a demoted token keeps verifying after the rotation that
    /// demoted it. `None` (the default) means retiring tokens only die by
    /// revocation or eviction.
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
    /// The freshly minted active token, ready to advertise to the
    /// counterparty.
    pub active_token: ClosedLoopToken,
}

/// Rotates the owner's token set and persists it: generates a token via
/// [`TokenSetStore::generate_token`], mints a fresh set around it when none is
/// configured, and otherwise demotes the active token to retiring and
/// activates it. Returns the updated owner together with the new active token.
#[cfg(feature = "async_ext")]
pub async fn rotate_token_set<S>(
    store: &S,
    owner: S::Owner,
) -> Result<RotateOutcome<S::Owner>, S::Error>
where
    S: TokenSetStore + Sync,
{
    let now = crate::date_time::now();
    let new_token = store.generate_token();
    let active_token = new_token.clone();
    let token_set = match store.token_set(&owner) {
        Some(existing) => existing.rotate(
            new_token,
            now,
            S::MAX_RETIRING_TOKENS,
            S::RETIRING_GRACE_PERIOD,
        ),
        None => TokenSet::mint(new_token, now),
    };
    let owner = store.store_token_set(owner, token_set).await?;
    Ok(RotateOutcome {
        owner,
        active_token,
    })
}

/// The result of [`revoke_retiring_token_set`].
#[cfg(feature = "async_ext")]
#[derive(Debug)]
pub struct RevokeRetiringOutcome<Owner> {
    /// The updated owner.
    pub owner: Owner,
    /// How many retiring tokens were revoked (possibly zero).
    pub revoked_count: usize,
}

/// Drops the retiring tokens from the owner's token set and persists it,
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
    let revoked_count = token_set.retiring_count();
    let owner = store
        .store_token_set(owner, token_set.revoke_retiring())
        .await?;
    Ok(Some(RevokeRetiringOutcome {
        owner,
        revoked_count,
    }))
}

#[cfg(test)]
mod test;
