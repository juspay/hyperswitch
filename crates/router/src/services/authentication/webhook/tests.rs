use common_utils::closed_loop_token::ClosedLoopToken;
use time::macros::datetime;

use super::*;

const NOW: time::PrimitiveDateTime = datetime!(2026-01-10 12:00);

fn single(token: &str) -> TokenSet {
    TokenSet::new(ClosedLoopToken::new(token.to_string()), NOW)
}

#[test]
fn token_validation_enforces_each_rollout_mode() {
    let presented = "12345678-1234-4234-8234-123456789abc";
    let set = single(presented);
    let wrong = uuid::Uuid::nil().to_string();

    for mode in [
        ConnectorWebhookTokenMode::Legacy,
        ConnectorWebhookTokenMode::Migration,
        ConnectorWebhookTokenMode::Enforced,
    ] {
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
fn rotation_keeps_the_old_token_verifying_until_revoked() {
    let old_token = uuid::Uuid::nil().to_string();
    let new_token = "12345678-1234-4234-8234-123456789abc";
    for mode in [
        ConnectorWebhookTokenMode::Legacy,
        ConnectorWebhookTokenMode::Migration,
        ConnectorWebhookTokenMode::Enforced,
    ] {
        let rotated = single(&old_token).rotate(ClosedLoopToken::new(new_token.to_string()), NOW);
        assert_eq!(
            verify_token(mode, Some(&old_token), Some(&rotated), NOW).unwrap(),
            Some(VerifyOutcome::MatchedRetiring)
        );
        assert_eq!(
            verify_token(mode, Some(new_token), Some(&rotated), NOW).unwrap(),
            Some(VerifyOutcome::MatchedActive)
        );

        let revoked = rotated.revoke_retiring();
        let error = verify_token(mode, Some(&old_token), Some(&revoked), NOW).unwrap_err();
        assert!(format!("{error:?}")
            .contains("Webhook token is invalid or does not match connector account"));
        assert_eq!(
            verify_token(mode, Some(new_token), Some(&revoked), NOW).unwrap(),
            Some(VerifyOutcome::MatchedActive)
        );
    }
}
