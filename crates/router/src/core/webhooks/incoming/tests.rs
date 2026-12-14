use actix_web::http::{header::HeaderMap, Method, Uri};
use error_stack::report;
use hyperswitch_domain_models::api::WebhookResponse;
use hyperswitch_interfaces::webhooks::IncomingWebhookRequestDetails;

use super::handle_incoming_webhook_error;
use crate::{core::errors, types::api::ConnectorData};

/// The acknowledgement sent to `connector_name` when the incoming webhook flow failed with
/// `error`, or the error itself when the failure is not acknowledged.
fn acknowledgement_for(
    connector_name: &str,
    error: errors::ApiErrorResponse,
) -> errors::RouterResult<WebhookResponse<serde_json::Value>> {
    let connector = ConnectorData::convert_connector(connector_name)?;
    let headers = HeaderMap::new();
    let request_details = IncomingWebhookRequestDetails {
        method: Method::POST,
        uri: Uri::from_static("/webhooks/merchant_id/merchant_connector_id"),
        headers: &headers,
        query_params: String::new(),
        body: b"{}",
    };

    handle_incoming_webhook_error(
        report!(error),
        &connector,
        connector_name,
        &request_details,
        &common_utils::id_type::MerchantId::default(),
    )
    .map(|(response, _, _)| response)
}

#[test]
fn stripe_acknowledges_a_webhook_for_an_unknown_resource() {
    for error in [
        errors::ApiErrorResponse::WebhookResourceNotFound,
        errors::ApiErrorResponse::PaymentNotFound,
        errors::ApiErrorResponse::RefundNotFound,
    ] {
        assert_eq!(
            acknowledgement_for("stripe", error).unwrap(),
            WebhookResponse::StatusCode(200)
        );
    }
}

#[test]
fn stripe_returns_every_other_flow_failure_as_an_error() {
    assert!(matches!(
        acknowledgement_for("stripe", errors::ApiErrorResponse::InternalServerError)
            .unwrap_err()
            .current_context(),
        errors::ApiErrorResponse::InternalServerError
    ));
    assert!(matches!(
        acknowledgement_for("stripe", errors::ApiErrorResponse::WebhookProcessingFailure)
            .unwrap_err()
            .current_context(),
        errors::ApiErrorResponse::WebhookProcessingFailure
    ));
    assert!(matches!(
        acknowledgement_for(
            "stripe",
            errors::ApiErrorResponse::WebhookAuthenticationFailed
        )
        .unwrap_err()
        .current_context(),
        errors::ApiErrorResponse::WebhookAuthenticationFailed
    ));
}

#[test]
fn adyen_still_acknowledges_every_flow_failure() {
    for error in [
        errors::ApiErrorResponse::WebhookResourceNotFound,
        errors::ApiErrorResponse::InternalServerError,
    ] {
        assert_eq!(
            acknowledgement_for("adyen", error).unwrap(),
            WebhookResponse::TextPlain("[accepted]".to_string())
        );
    }
}

#[test]
fn a_rate_limited_webhook_is_never_acknowledged() {
    for connector_name in ["stripe", "adyen"] {
        assert!(matches!(
            acknowledgement_for(connector_name, errors::ApiErrorResponse::WebhookRateLimited)
                .unwrap_err()
                .current_context(),
            errors::ApiErrorResponse::WebhookRateLimited
        ));
    }
}

#[test]
fn other_connectors_return_an_unknown_resource_as_an_error() {
    assert!(matches!(
        acknowledgement_for(
            "checkout",
            errors::ApiErrorResponse::WebhookResourceNotFound
        )
        .unwrap_err()
        .current_context(),
        errors::ApiErrorResponse::WebhookResourceNotFound
    ));
}
