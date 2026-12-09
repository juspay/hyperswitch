use time::macros::datetime;

use super::*;

const NOW: time::PrimitiveDateTime = datetime!(2026-01-10 12:00);

/// Builds a token set from its serialized shape: `TokenSet` is only
/// constructed through the framework's store orchestration in production code,
/// so tests assemble the states those transitions produce.
fn set(active: &str, retiring: &[&str]) -> TokenSet {
    serde_json::from_value(serde_json::json!({
        "active": { "token": active, "created_at": "2026-01-10T12:00:00Z" },
        "retiring": retiring
            .iter()
            .map(|token| serde_json::json!({ "token": token, "created_at": "2026-01-09T12:00:00Z" }))
            .collect::<Vec<_>>(),
    }))
    .unwrap()
}

#[test]
fn token_validation_enforces_each_rollout_mode() {
    let presented = "12345678-1234-4234-8234-123456789abc";
    let token_set = set(presented, &[]);
    let wrong = uuid::Uuid::nil().to_string();

    for mode in [
        ConnectorWebhookTokenMode::Legacy,
        ConnectorWebhookTokenMode::Migration,
        ConnectorWebhookTokenMode::Enforced,
    ] {
        let allows_legacy = mode != ConnectorWebhookTokenMode::Enforced;
        for expected in [None, Some(&token_set)] {
            assert_eq!(
                verify_token(mode, None, expected, NOW).is_ok(),
                allows_legacy
            );
        }
        for _ in 0..2 {
            assert_eq!(
                verify_token(mode, Some(presented), Some(&token_set), NOW).unwrap(),
                Some(VerifyOutcome::MatchedActive)
            );
        }
        for invalid in [&wrong[..], "invalid"] {
            assert!(verify_token(mode, Some(invalid), Some(&token_set), NOW).is_err());
        }
        assert!(verify_token(mode, Some(presented), None, NOW).is_err());
    }
}

#[test]
fn token_failures_report_webhook_authentication_error_with_reason() {
    let token_set = set(&uuid::Uuid::nil().to_string(), &[]);
    for (presented, expected, reason) in [
        (None, None, "Webhook token is required"),
        (
            Some("invalid"),
            None,
            "Webhook token is not configured for connector account",
        ),
        (
            Some("invalid"),
            Some(&token_set),
            "Webhook token is invalid or does not match connector account",
        ),
    ] {
        let error = verify_token(
            ConnectorWebhookTokenMode::Enforced,
            presented,
            expected,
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
        let rotated = set(new_token, &[&old_token]);
        assert_eq!(
            verify_token(mode, Some(&old_token), Some(&rotated), NOW).unwrap(),
            Some(VerifyOutcome::MatchedRetiring)
        );
        assert_eq!(
            verify_token(mode, Some(new_token), Some(&rotated), NOW).unwrap(),
            Some(VerifyOutcome::MatchedActive)
        );

        let revoked = set(new_token, &[]);
        let error = verify_token(mode, Some(&old_token), Some(&revoked), NOW).unwrap_err();
        assert!(format!("{error:?}")
            .contains("Webhook token is invalid or does not match connector account"));
        assert_eq!(
            verify_token(mode, Some(new_token), Some(&revoked), NOW).unwrap(),
            Some(VerifyOutcome::MatchedActive)
        );
    }
}
