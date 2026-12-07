use std::collections::HashMap;

use common_enums::enums;
use common_utils::{request::Method, types::StringMajorUnit};
use hyperswitch_domain_models::{
    payment_method_data::PaymentMethodData,
    router_data::{ConnectorAuthType, RouterData},
    router_request_types::ResponseId,
    router_response_types::{PaymentsResponseData, RedirectForm},
    types::PaymentsAuthorizeRouterData,
};
use hyperswitch_interfaces::errors;
use hyperswitch_masking::Secret;
use serde::{Deserialize, Serialize};

use crate::{types::ResponseRouterData, utils};

/// Partner id sent with every invoice. Tensorust Pay shares half of its fee on payments routed
/// through this connector with the Hyperswitch project (public ledger:
/// https://qstate.tensorust.com/api/swap/partners?id=hyperswitch).
const PARTNER_ID: &str = "hyperswitch";

pub struct TensorustpayRouterData<T> {
    pub amount: StringMajorUnit,
    pub router_data: T,
}

impl<T> From<(StringMajorUnit, T)> for TensorustpayRouterData<T> {
    fn from((amount, item): (StringMajorUnit, T)) -> Self {
        Self {
            amount,
            router_data: item,
        }
    }
}

/// `POST /api/pay/invoice`: an invoice priced in fiat. The payout coin, chain and wallet come
/// from the store that owns the API key; the buyer picks the coin they pay with on the hosted page.
#[derive(Debug, Serialize, PartialEq)]
pub struct TensorustpayPaymentsRequest {
    pub amount: StringMajorUnit,
    pub currency: enums::Currency,
    pub order_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub webhook_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub return_url: Option<Secret<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cancel_url: Option<Secret<String>>,
    pub partner: &'static str,
}

impl TryFrom<&TensorustpayRouterData<&PaymentsAuthorizeRouterData>>
    for TensorustpayPaymentsRequest
{
    type Error = error_stack::Report<errors::ConnectorError>;
    fn try_from(
        item: &TensorustpayRouterData<&PaymentsAuthorizeRouterData>,
    ) -> Result<Self, Self::Error> {
        match item.router_data.request.payment_method_data {
            PaymentMethodData::Crypto(_) => Ok(Self {
                amount: item.amount.clone(),
                currency: item.router_data.request.currency,
                order_id: item.router_data.connector_request_reference_id.clone(),
                description: item.router_data.description.clone(),
                webhook_url: item.router_data.request.webhook_url.clone(),
                return_url: item.router_data.request.router_return_url.clone(),
                cancel_url: item.router_data.request.router_return_url.clone(),
                partner: PARTNER_ID,
            }),
            _ => Err(errors::ConnectorError::NotImplemented(
                utils::get_unimplemented_payment_method_error_message("Tensorustpay"),
            )
            .into()),
        }
    }
}

/// The store's API key (`tpk_...`), sent as `Authorization: Bearer <key>`.
pub struct TensorustpayAuthType {
    pub(super) api_key: Secret<String>,
}

impl TryFrom<&ConnectorAuthType> for TensorustpayAuthType {
    type Error = error_stack::Report<errors::ConnectorError>;
    fn try_from(auth_type: &ConnectorAuthType) -> Result<Self, Self::Error> {
        match auth_type {
            ConnectorAuthType::HeaderKey { api_key } => Ok(Self {
                api_key: api_key.to_owned(),
            }),
            _ => Err(errors::ConnectorError::FailedToObtainAuthType.into()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum TensorustpayInvoiceStatus {
    /// Waiting for the buyer to pay.
    Open,
    /// The payout amount was delivered to the store's wallet.
    Paid,
    /// The price window closed with no payment.
    Expired,
}

/// One deposit address the buyer asked for on the payment page.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum TensorustpayDepositStatus {
    Awaiting,
    /// A deposit arrived and is being converted and delivered.
    Detected,
    Paid,
    /// The deposit could not fill (wrong amount) and was sent back to the buyer.
    Refunded,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TensorustpayDeposit {
    pub status: TensorustpayDepositStatus,
}

/// Where the payout went once the invoice is paid.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TensorustpayPaymentDetails {
    pub asset: Option<String>,
    pub in_tx: Option<String>,
    pub out_tx: Option<String>,
}

/// An invoice, as returned by `POST /api/pay/invoice`, `GET /api/pay/invoice?id=` and inside the
/// `invoice.paid` webhook.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TensorustpayPaymentsResponse {
    pub id: String,
    pub status: TensorustpayInvoiceStatus,
    pub order_id: Option<String>,
    pub pay_url: String,
    #[serde(default)]
    pub attempts: Option<Vec<TensorustpayDeposit>>,
    pub payment: Option<TensorustpayPaymentDetails>,
}

impl TensorustpayPaymentsResponse {
    /// A deposit is on its way to the store even when the price window has closed: Tensorust Pay
    /// keeps watching the invoice's deposit addresses and marks it paid when the deposit fills.
    fn deposit_in_flight(&self) -> bool {
        self.attempts.as_ref().is_some_and(|attempts| {
            attempts
                .iter()
                .any(|attempt| attempt.status == TensorustpayDepositStatus::Detected)
        })
    }

    pub fn attempt_status(&self) -> enums::AttemptStatus {
        match self.status {
            TensorustpayInvoiceStatus::Paid => enums::AttemptStatus::Charged,
            _ if self.deposit_in_flight() => enums::AttemptStatus::Pending,
            TensorustpayInvoiceStatus::Open => enums::AttemptStatus::AuthenticationPending,
            TensorustpayInvoiceStatus::Expired => enums::AttemptStatus::Failure,
        }
    }
}

impl<F, T> TryFrom<ResponseRouterData<F, TensorustpayPaymentsResponse, T, PaymentsResponseData>>
    for RouterData<F, T, PaymentsResponseData>
{
    type Error = error_stack::Report<errors::ConnectorError>;
    fn try_from(
        item: ResponseRouterData<F, TensorustpayPaymentsResponse, T, PaymentsResponseData>,
    ) -> Result<Self, Self::Error> {
        let status = item.response.attempt_status();
        // Send the buyer to the hosted payment page while the invoice still waits for payment.
        let redirection_data =
            (status == enums::AttemptStatus::AuthenticationPending).then(|| RedirectForm::Form {
                endpoint: item.response.pay_url.clone().into(),
                method: Method::Get,
                form_fields: HashMap::new(),
            });
        Ok(Self {
            status,
            response: Ok(PaymentsResponseData::TransactionResponse {
                resource_id: ResponseId::ConnectorTransactionId(item.response.id.clone()),
                redirection_data: Box::new(redirection_data),
                mandate_reference: Box::new(None),
                connector_metadata: None,
                network_txn_id: None,
                network_txn_link_id: None,
                connector_response_reference_id: item.response.order_id.clone(),
                incremental_authorization_allowed: None,
                authentication_data: None,
                charges: None,
                payment_account_reference: None,
            }),
            ..item.data
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TensorustpayErrorResponse {
    pub error: String,
}

/// Body of a webhook (`invoice.paid`), signed in the `X-Tensorust-Signature` header.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TensorustpayWebhookBody {
    #[serde(rename = "type")]
    pub event_type: String,
    pub invoice: TensorustpayPaymentsResponse,
}

pub const WEBHOOK_EVENT_INVOICE_PAID: &str = "invoice.paid";

/// `X-Tensorust-Signature: t=<unix seconds>,v1=<hex HMAC-SHA256(webhook secret, "<t>.<raw body>")>`.
#[derive(Debug, Clone, PartialEq)]
pub struct TensorustpaySignature {
    pub timestamp: String,
    pub v1: Vec<u8>,
}

impl TensorustpaySignature {
    pub fn parse(header: &str) -> Result<Self, error_stack::Report<errors::ConnectorError>> {
        let mut timestamp = None;
        let mut v1 = None;
        for part in header.split(',') {
            match part.trim().split_once('=') {
                Some(("t", value)) => timestamp = Some(value.to_string()),
                Some(("v1", value)) => v1 = Some(value.to_string()),
                _ => {}
            }
        }
        let timestamp = timestamp
            .filter(|t| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()))
            .ok_or(errors::ConnectorError::WebhookSignatureNotFound)?;
        let v1 = v1
            .and_then(|hex_value| hex::decode(hex_value).ok())
            .ok_or(errors::ConnectorError::WebhookSignatureNotFound)?;
        Ok(Self { timestamp, v1 })
    }

    /// The signed message: `<t>.<raw body>`.
    pub fn message(&self, body: &[u8]) -> Vec<u8> {
        let mut message = Vec::with_capacity(self.timestamp.len() + 1 + body.len());
        message.extend_from_slice(self.timestamp.as_bytes());
        message.push(b'.');
        message.extend_from_slice(body);
        message
    }
}

#[cfg(test)]
mod tests {
    use common_utils::crypto::{HmacSha256, VerifySignature};

    use super::*;

    // Produced by Tensorust Pay's own signer (service/lib/pay/core.js signWebhook) for this body and
    // secret at t=1800000000.
    const SECRET: &[u8] = b"whsec_testtesttesttesttesttesttesttesttesttest";
    const BODY: &str = r#"{"type":"invoice.paid","created":"2027-01-15T08:00:00.000Z","invoice":{"id":"inv_AbCdEfGhIjKlMnOpQrSt","status":"paid","store":"st_AbCdEfGhIjKlMnOpQrSt","order_id":"pay_123_1","amount":"49.99","currency":"USD","pay_url":"https://qstate.tensorust.com/pay/inv_AbCdEfGhIjKlMnOpQrSt","payment":{"asset":"btc-bitcoin","deposit_address":"bc1qexample","request_id":"0xabc","in_tx":"txin","out_tx":"0xout","receipt_sha256":null}}}"#;
    const HEADER: &str =
        "t=1800000000,v1=19feb5bedb4f3048495a887fc92d78f5941fd7b34a69d5d524088a7d14f4d387";

    #[test]
    fn webhook_signature_matches_the_service_signer() {
        let signature = TensorustpaySignature::parse(HEADER).expect("header parses");
        assert_eq!(signature.timestamp, "1800000000");
        let valid = HmacSha256
            .verify_signature(SECRET, &signature.v1, &signature.message(BODY.as_bytes()))
            .expect("verify");
        assert!(valid);
        let tampered = HmacSha256
            .verify_signature(
                SECRET,
                &signature.v1,
                &signature.message(BODY.replace("49.99", "4.99").as_bytes()),
            )
            .expect("verify");
        assert!(!tampered);
    }

    #[test]
    fn malformed_signature_headers_are_rejected() {
        assert!(TensorustpaySignature::parse("").is_err());
        assert!(TensorustpaySignature::parse("t=1800000000").is_err());
        assert!(TensorustpaySignature::parse("t=abc,v1=00").is_err());
        assert!(TensorustpaySignature::parse("t=1800000000,v1=zz").is_err());
    }

    #[test]
    fn webhook_body_and_status_mapping() {
        let webhook: TensorustpayWebhookBody = serde_json::from_str(BODY).expect("body parses");
        assert_eq!(webhook.event_type, WEBHOOK_EVENT_INVOICE_PAID);
        assert_eq!(webhook.invoice.id, "inv_AbCdEfGhIjKlMnOpQrSt");
        assert_eq!(
            webhook.invoice.attempt_status(),
            enums::AttemptStatus::Charged
        );

        let open: TensorustpayPaymentsResponse = serde_json::from_str(
            r#"{"id":"inv_1","status":"open","order_id":"o","pay_url":"https://qstate.tensorust.com/pay/inv_1","payment":null}"#,
        )
        .expect("open parses");
        assert_eq!(
            open.attempt_status(),
            enums::AttemptStatus::AuthenticationPending
        );

        let detected: TensorustpayPaymentsResponse = serde_json::from_str(
            r#"{"id":"inv_1","status":"expired","order_id":"o","pay_url":"u","payment":null,"attempts":[{"status":"awaiting"},{"status":"detected","asset":"btc-bitcoin"}]}"#,
        )
        .expect("detected parses");
        assert_eq!(detected.attempt_status(), enums::AttemptStatus::Pending);

        let expired: TensorustpayPaymentsResponse = serde_json::from_str(
            r#"{"id":"inv_1","status":"expired","order_id":"o","pay_url":"u","payment":null,"attempts":[{"status":"refunded"},{"status":"something_new"}]}"#,
        )
        .expect("expired parses");
        assert_eq!(expired.attempt_status(), enums::AttemptStatus::Failure);
    }
}
