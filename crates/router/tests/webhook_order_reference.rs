#![cfg(feature = "v1")]

use api_models::{
    disputes::DisputeResponse, refunds::RefundResponse, webhooks::OutgoingWebhookContent,
};
use hyperswitch_masking::{PeekInterface, Secret};
use router::types::transformers::ForeignFrom;
use serde_json::{json, Value};

fn refund() -> diesel_models::Refund {
    serde_json::from_value(json!({
        "internal_reference_id": "internal_webhook_reference",
        "refund_id": "ref_webhook_reference",
        "payment_id": "pay_webhook_reference",
        "merchant_id": "merchant_webhook_reference",
        "connector_transaction_id": {"TxnId": "txn_webhook_reference"},
        "connector_refund_id": {"TxnId": "connector_refund_reference"},
        "connector": "fiuu",
        "refund_type": "instant_refund",
        "total_amount": 1000,
        "currency": "USD",
        "refund_amount": 500,
        "refund_status": "success",
        "sent_to_gateway": true,
        "created_at": "2026-11-30T00:00:00Z",
        "modified_at": "2026-11-30T00:00:00Z",
        "attempt_id": "attempt_webhook_reference",
        "updated_by": "postgres_only",
        "organization_id": "org_webhook_reference"
    }))
    .expect("valid refund fixture")
}

fn dispute() -> diesel_models::Dispute {
    serde_json::from_value(json!({
        "dispute_id": "dp_webhook_reference",
        "payment_id": "pay_webhook_reference",
        "attempt_id": "attempt_webhook_reference",
        "merchant_id": "merchant_webhook_reference",
        "amount": "500",
        "dispute_amount": 500,
        "currency": "USD",
        "dispute_currency": "USD",
        "dispute_stage": "dispute",
        "dispute_status": "dispute_opened",
        "connector_status": "needs_response",
        "connector_dispute_id": "connector_dispute_reference",
        "connector": "stripe",
        "challenge_required_by": null,
        "connector_created_at": null,
        "connector_updated_at": null,
        "evidence": {},
        "created_at": "2026-11-30T00:00:00Z",
        "modified_at": "2026-11-30T00:00:00Z",
        "organization_id": "org_webhook_reference"
    }))
    .expect("valid dispute fixture")
}

fn refund_payload(order_reference: Option<String>) -> Value {
    let response = RefundResponse::foreign_from((
        refund(),
        Some(Secret::new("raw refund response".to_owned())),
        order_reference,
    ));
    assert_eq!(
        response
            .raw_connector_response
            .as_ref()
            .map(|raw| raw.peek().as_str()),
        Some("raw refund response")
    );
    serde_json::to_value(OutgoingWebhookContent::RefundDetails(Box::new(response)))
        .expect("serializable refund webhook")
}

fn dispute_payload(order_reference: Option<String>) -> Value {
    let response = DisputeResponse::foreign_from((dispute(), order_reference));
    serde_json::to_value(OutgoingWebhookContent::DisputeDetails(Box::new(response)))
        .expect("serializable dispute webhook")
}

#[test]
fn refund_webhook_includes_payment_order_reference() {
    let payload = refund_payload(Some("order_refund_123".to_owned()));
    assert_eq!(payload["type"], "refund_details");
    assert_eq!(
        payload["object"]["merchant_order_reference_id"],
        "order_refund_123"
    );
    assert_eq!(
        payload["object"]["connector_refund_id"],
        "connector_refund_reference"
    );
    assert_eq!(payload["object"]["amount"], 500);
}

#[test]
fn refund_webhook_omits_missing_payment_order_reference() {
    let payload = refund_payload(None);
    assert!(payload["object"]
        .get("merchant_order_reference_id")
        .is_none());
}

#[test]
fn dispute_webhook_includes_payment_order_reference() {
    let payload = dispute_payload(Some("order_dispute_123".to_owned()));
    assert_eq!(payload["type"], "dispute_details");
    assert_eq!(
        payload["object"]["merchant_order_reference_id"],
        "order_dispute_123"
    );
    assert_eq!(
        payload["object"]["connector_dispute_id"],
        "connector_dispute_reference"
    );
    assert_eq!(payload["object"]["dispute_status"], "dispute_opened");
}

#[test]
fn dispute_webhook_omits_missing_payment_order_reference() {
    let payload = dispute_payload(None);
    assert!(payload["object"]
        .get("merchant_order_reference_id")
        .is_none());
}
