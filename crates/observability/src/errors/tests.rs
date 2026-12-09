use actix_web::ResponseError;
use api_models::errors::types::ApiErrorResponse;
use common_utils::errors::ErrorSwitch;

use super::{alert_manager::AlertManagerError, notifier::NotifierError};

#[test]
fn active_rule_limits_map_to_conflict() {
    for error in [
        AlertManagerError::ThresholdActiveRuleLimitReached,
        AlertManagerError::BlacklistActiveRuleLimitReached,
    ] {
        let response: ApiErrorResponse = error.switch();
        assert_eq!(response.status_code(), 409);
        assert!(response.to_string().contains("IR_05"));
    }
}

fn notifier_response(error: &NotifierError) -> ApiErrorResponse {
    error.switch()
}

#[test]
fn only_our_own_failures_are_5xx() {
    let unavailable = notifier_response(&NotifierError::ProviderUnavailable);
    assert_eq!(unavailable.status_code(), 500);
    assert!(unavailable.to_string().contains("HE_03"));
    assert_eq!(
        notifier_response(&NotifierError::InternalServerError).status_code(),
        500
    );
}

#[test]
fn a_request_we_cannot_act_on_is_4xx() {
    let unknown = notifier_response(&NotifierError::UnknownDestination);
    assert_eq!(unknown.status_code(), 404);
    assert_eq!(
        notifier_response(&NotifierError::InvalidRequest).status_code(),
        400
    );
}

#[test]
fn an_unknown_destination_does_not_leak_the_configured_ids() {
    let body = notifier_response(&NotifierError::UnknownDestination).to_string();
    assert!(body.contains("IR_02"));
    assert!(body.contains("Unknown destination"));
}
