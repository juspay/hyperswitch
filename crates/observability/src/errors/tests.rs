use actix_web::ResponseError;
use api_models::errors::types::ApiErrorResponse;
use common_utils::errors::ErrorSwitch;

use super::alert_manager::AlertManagerError;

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
