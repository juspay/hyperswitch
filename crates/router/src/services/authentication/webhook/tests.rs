use common_utils::closed_loop_token::{ClosedLoopToken, TokenRecord};
use time::macros::datetime;

use super::*;

const NOW: time::PrimitiveDateTime = datetime!(2026-01-10 12:00);

/// Serializes as both position shapes: `TokenRecord` (active) directly, and
/// `ExpirableTokenRecord` (retiring/candidates) through its `expires_at`
/// serde default.
fn record(token: &str) -> serde_json::Value {
    serde_json::to_value(TokenRecord {
        token: ClosedLoopToken::new(token.to_string()),
        created_at: NOW,
    })
    .expect("serialize token record")
}

/// Builds a token set through its wire format: construction is private to the
/// closed loop token framework, and deserialization is how a set is obtained
/// from stored state.
fn token_set(active: &str, retiring: Option<&str>, candidates: &[&str]) -> TokenSet {
    serde_json::from_value(serde_json::json!({
        "active": record(active),
        "retiring": retiring.map(record),
        "candidates": candidates.iter().copied().map(record).collect::<Vec<_>>(),
    }))
    .expect("deserialize token set")
}

fn single(token: &str) -> TokenSet {
    token_set(token, None, &[])
}

const MODES: [ConnectorWebhookTokenMode; 3] = [
    ConnectorWebhookTokenMode::Legacy,
    ConnectorWebhookTokenMode::Migration,
    ConnectorWebhookTokenMode::Enforced,
];

#[test]
fn token_validation_enforces_each_rollout_mode() {
    let presented = "12345678-1234-4234-8234-123456789abc";
    let set = single(presented);
    let wrong = uuid::Uuid::nil().to_string();

    for mode in MODES {
        let allows_legacy = mode != ConnectorWebhookTokenMode::Enforced;
        for token_set in [None, Some(&set)] {
            assert_eq!(
                verify_token(mode, None, token_set, NOW).is_ok(),
                allows_legacy
            );
        }
        for _ in 0..2 {
            assert_eq!(
                verify_token(mode, Some(presented), Some(&set), NOW).unwrap(),
                Some(VerifyOutcome::MatchedActive)
            );
        }
        for invalid in [&wrong[..], "invalid"] {
            assert!(verify_token(mode, Some(invalid), Some(&set), NOW).is_err());
        }
        assert!(verify_token(mode, Some(presented), None, NOW).is_err());
    }
}

#[test]
fn token_failures_report_webhook_authentication_error_with_reason() {
    let set = single(&uuid::Uuid::nil().to_string());
    for (presented, token_set, reason) in [
        (None, None, "Webhook token is required"),
        (
            Some("invalid"),
            None,
            "Webhook token is not configured for connector account",
        ),
        (
            Some("invalid"),
            Some(&set),
            "Webhook token is invalid or does not match connector account",
        ),
    ] {
        let error = verify_token(
            ConnectorWebhookTokenMode::Enforced,
            presented,
            token_set,
            NOW,
        )
        .unwrap_err();
        assert!(matches!(
            error.current_context(),
            errors::ApiErrorResponse::WebhookAuthenticationFailed
        ));
        assert!(format!("{error:?}").contains(reason));
    }
}

#[test]
fn rotation_handoff_verifies_both_tokens_at_every_phase() {
    let old_token = uuid::Uuid::nil().to_string();
    let new_token = "12345678-1234-4234-8234-123456789abc";
    for mode in MODES {
        // Phase 1: rotation minted a candidate; the old token stays active.
        let rotated = token_set(&old_token, None, &[new_token]);
        assert_eq!(
            verify_token(mode, Some(&old_token), Some(&rotated), NOW).unwrap(),
            Some(VerifyOutcome::MatchedActive)
        );
        assert_eq!(
            verify_token(mode, Some(new_token), Some(&rotated), NOW).unwrap(),
            Some(VerifyOutcome::MatchedCandidate)
        );

        // Phase 2: the candidate was seen working and promoted; the old token
        // keeps verifying as the retiring token.
        let promoted = token_set(new_token, Some(&old_token), &[]);
        assert_eq!(
            verify_token(mode, Some(&old_token), Some(&promoted), NOW).unwrap(),
            Some(VerifyOutcome::MatchedRetiring)
        );
        assert_eq!(
            verify_token(mode, Some(new_token), Some(&promoted), NOW).unwrap(),
            Some(VerifyOutcome::MatchedActive)
        );

        // Phase 3: the retiring token was revoked; only the new token is left.
        let revoked = token_set(new_token, None, &[]);
        let error = verify_token(mode, Some(&old_token), Some(&revoked), NOW).unwrap_err();
        assert!(format!("{error:?}")
            .contains("Webhook token is invalid or does not match connector account"));
        assert_eq!(
            verify_token(mode, Some(new_token), Some(&revoked), NOW).unwrap(),
            Some(VerifyOutcome::MatchedActive)
        );
    }
}
