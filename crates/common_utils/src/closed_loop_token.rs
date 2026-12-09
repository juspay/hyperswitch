//! A generic framework for "closed loop" tokens: secrets shared only between a
//! merchant, a connector, and Hyperswitch, and never exposed anywhere else.
//!
//! The framework is a pure state machine over a serializable [`TokenSet`] — it
//! performs no I/O, holds no clock, and generates no randomness. Each use case
//! (purpose) supplies its own token generator, passes `now` into every
//! transition, and persists the set wherever it likes (typically as an
//! encrypted JSON column next to the owning entity).
//!
//! Lifecycle: a set holds at most one [`TokenStatus::Active`] token and a
//! bounded number of [`TokenStatus::Retiring`] tokens. [`TokenSet::rotate`]
//! demotes the active token to retiring (it keeps verifying — the grace
//! period) and mints a new active one; [`TokenSet::revoke_retiring`] drops the
//! retiring tokens once the counterparty has switched over.

use hyperswitch_masking::{PeekInterface, Secret};
use subtle::ConstantTimeEq;
use time::PrimitiveDateTime;

/// Maximum number of retiring tokens kept in a set; rotating beyond this bound
/// evicts the oldest retiring token, which stops verifying immediately.
pub const MAX_RETIRING_TOKENS: usize = 2;

/// An opaque closed-loop token value.
///
/// The framework never generates token values; each purpose supplies its own
/// generator (e.g. the connector webhook purpose uses
/// [`crate::generate_uuid_v4`]).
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

/// Lifecycle status of a single token within a [`TokenSet`].
///
/// Forward-compatibility hazard: readers deserialize the whole set strictly,
/// so an unknown status written by a newer binary makes older binaries fail to
/// load the owning entity entirely. Do not add variants without a rollout plan
/// that deploys readers before writers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenStatus {
    /// The current token: the one advertised to the counterparty.
    Active,
    /// A previous token still accepted during the rotation grace period.
    Retiring,
}

/// One token together with its lifecycle metadata.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct TokenRecord {
    /// The token value.
    pub token: ClosedLoopToken,
    /// Lifecycle status of this token.
    pub status: TokenStatus,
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
/// Invariants (maintained by the transition methods): at most one
/// [`TokenStatus::Active`] record and at most [`MAX_RETIRING_TOKENS`]
/// [`TokenStatus::Retiring`] records.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct TokenSet {
    records: Vec<TokenRecord>,
}

impl TokenSet {
    /// Creates a set holding a single active token minted at `now`.
    pub fn new(token: ClosedLoopToken, now: PrimitiveDateTime) -> Self {
        Self {
            records: vec![TokenRecord {
                token,
                status: TokenStatus::Active,
                created_at: now,
                expires_at: None,
            }],
        }
    }

    /// Rotates the set: every existing record is demoted to
    /// [`TokenStatus::Retiring`] (and keeps verifying — the grace period), and
    /// `new_token` becomes the active token. Retiring records beyond
    /// [`MAX_RETIRING_TOKENS`] are evicted oldest-first and stop verifying
    /// immediately.
    pub fn rotate(self, new_token: ClosedLoopToken, now: PrimitiveDateTime) -> Self {
        let mut retiring = self
            .records
            .into_iter()
            .map(|mut record| {
                record.status = TokenStatus::Retiring;
                record
            })
            .collect::<Vec<_>>();
        retiring.sort_by_key(|record| record.created_at);
        let keep_from = retiring.len().saturating_sub(MAX_RETIRING_TOKENS);
        let mut records = retiring.split_off(keep_from);
        records.push(TokenRecord {
            token: new_token,
            status: TokenStatus::Active,
            created_at: now,
            expires_at: None,
        });
        Self { records }
    }

    /// Drops every retiring record, ending the grace period. The active token
    /// is never touched. Idempotent.
    pub fn revoke_retiring(self) -> Self {
        Self {
            records: self
                .records
                .into_iter()
                .filter(|record| matches!(record.status, TokenStatus::Active))
                .collect(),
        }
    }

    /// Verifies a presented value against every live record.
    ///
    /// The scan is constant-time per candidate and never returns early, so the
    /// response time does not reveal which record (if any) matched. An active
    /// match takes precedence over a retiring one.
    pub fn verify(&self, presented: &str, now: PrimitiveDateTime) -> VerifyOutcome {
        let mut matched_active = false;
        let mut matched_retiring = false;
        for record in &self.records {
            let matched = record.token.ct_matches(presented) && record.is_live(now);
            match record.status {
                TokenStatus::Active => matched_active |= matched,
                TokenStatus::Retiring => matched_retiring |= matched,
            }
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
    pub fn active_token(&self) -> Option<&ClosedLoopToken> {
        self.records
            .iter()
            .find(|record| matches!(record.status, TokenStatus::Active))
            .map(|record| &record.token)
    }

    /// Number of retiring records currently held.
    pub fn retiring_count(&self) -> usize {
        self.records
            .iter()
            .filter(|record| matches!(record.status, TokenStatus::Retiring))
            .count()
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

    /// Reads the owner's current token set, if one is configured.
    fn token_set(&self, owner: &Self::Owner) -> Option<TokenSet>;

    /// Persists the token set on the owner, returning the updated owner.
    async fn store_token_set(
        &self,
        owner: Self::Owner,
        token_set: TokenSet,
    ) -> Result<Self::Owner, Self::Error>;
}

/// Rotates the owner's token set and persists it: mints a fresh set when none
/// is configured, otherwise demotes the active token to retiring and activates
/// `new_token`. Returns the updated owner.
#[cfg(feature = "async_ext")]
pub async fn rotate_token_set<S>(
    store: &S,
    owner: S::Owner,
    new_token: ClosedLoopToken,
    now: PrimitiveDateTime,
) -> Result<S::Owner, S::Error>
where
    S: TokenSetStore + Sync,
{
    let token_set = match store.token_set(&owner) {
        Some(existing) => existing.rotate(new_token, now),
        None => TokenSet::new(new_token, now),
    };
    store.store_token_set(owner, token_set).await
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
