use super::*;

#[test]
fn token_validation_enforces_each_rollout_mode() {
    let token = uuid::Uuid::parse_str("12345678-1234-4234-8234-123456789abc").unwrap();
    let presented = token.to_string();
    let wrong = uuid::Uuid::nil().to_string();

    for mode in [
        ConnectorWebhookTokenMode::Legacy,
        ConnectorWebhookTokenMode::Migration,
        ConnectorWebhookTokenMode::Enforced,
    ] {
        let allows_legacy = mode != ConnectorWebhookTokenMode::Enforced;
        for expected in [None, Some(token)] {
            assert_eq!(verify_token(mode, None, expected).is_ok(), allows_legacy);
        }
        for _ in 0..2 {
            assert!(verify_token(mode, Some(&presented), Some(token)).is_ok());
        }
        for invalid in [&wrong[..], "invalid"] {
            assert!(verify_token(mode, Some(invalid), Some(token)).is_err());
        }
        assert!(verify_token(mode, Some(&presented), None).is_err());
    }
}

#[test]
fn token_failures_report_webhook_authentication_error_with_reason() {
    let token = uuid::Uuid::nil();
    for (presented, expected, reason) in [
        (None, None, "Webhook token is required"),
        (
            Some("invalid"),
            None,
            "Webhook token is not configured for connector account",
        ),
        (
            Some("invalid"),
            Some(token),
            "Webhook token is invalid or does not match connector account",
        ),
    ] {
        let error =
            verify_token(ConnectorWebhookTokenMode::Enforced, presented, expected).unwrap_err();
        assert!(matches!(
            error.current_context(),
            errors::ApiErrorResponse::WebhookAuthenticationFailed
        ));
        assert!(format!("{error:?}").contains(reason));
    }
}

#[test]
fn replacing_the_expected_token_invalidates_the_old_token() {
    let old_token = uuid::Uuid::nil();
    let new_token = uuid::Uuid::parse_str("12345678-1234-4234-8234-123456789abc").unwrap();
    for mode in [
        ConnectorWebhookTokenMode::Legacy,
        ConnectorWebhookTokenMode::Migration,
        ConnectorWebhookTokenMode::Enforced,
    ] {
        assert!(verify_token(mode, Some(&old_token.to_string()), Some(old_token)).is_ok());
        assert!(verify_token(mode, Some(&old_token.to_string()), Some(new_token)).is_err());
        assert!(verify_token(mode, Some(&new_token.to_string()), Some(new_token)).is_ok());
    }
}
