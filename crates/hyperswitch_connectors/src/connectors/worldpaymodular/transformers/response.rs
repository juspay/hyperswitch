use hyperswitch_domain_models::{router_request_types::*, router_response_types::*};
use hyperswitch_interfaces::errors::ConnectorError;
use hyperswitch_masking::{ExposeInterface as _, Secret};
use serde::{Deserialize, Serialize};

use crate::utils::ForeignTryFrom;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldpaymodularPaymentsResponse {
    pub outcome: PaymentOutcome,
    /// Any risk factors which have been identified for the authorization. This section will not appear if no risks are identified.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub risk_factors: Option<Vec<RiskFactorsInner>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub issuer: Option<Issuer>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scheme: Option<PaymentsResponseScheme>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payment_instrument: Option<PaymentsResPaymentInstrument>,
    #[serde(rename = "_links")]
    pub links: PaymentLinks,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldpayModularRefundResponse {
    pub payment_id: String,
    #[serde(rename = "_links")]
    pub links: PaymentLinks,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PaymentOutcome {
    #[serde(alias = "authorized", alias = "Authorized")]
    Authorized,
    Refused,
    #[serde(alias = "Sent for Settlement")]
    SentForSettlement,
    #[serde(alias = "Sent for Refund")]
    SentForRefund,
    #[serde(alias = "Sent for Cancellation")]
    SentForCancellation,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum RefundOutcome {
    #[serde(alias = "Sent for Refund")]
    SentForRefund,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldpaymodularEventResponse {
    pub last_event: EventType,
    #[serde(rename = "_links", skip_serializing_if = "Option::is_none")]
    pub links: Option<EventLinks>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WroldpayModularActualPsyncResponseObj {
    pub last_event: PaymentOutcome,
    pub value: super::PaymentValue,
}

// Sent for settlement plays totally differnt role in worldpaymodular in webhooks and psync
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum WorldpayModularPsyncObjResponse {
    PsyncResponse(WroldpayModularActualPsyncResponseObj),
    Webhook(WorldpaymodularWebhookEventType),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldpaymodularCaptureResponse {
    pub payment_id: String,
    #[serde(rename = "_links")]
    pub links: PaymentLinks,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldpaymodularVoidResponse {
    #[serde(rename = "_links", skip_serializing_if = "Option::is_none")]
    pub links: Option<PaymentLinks>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EventType {
    #[serde(alias = "sentForAuthorization", alias = "Sent for Authorization")]
    SentForAuthorization,
    #[serde(alias = "Authorized", alias = "authorized")]
    Authorized,
    #[serde(alias = "Sent for Settlement", alias = "sentForSettlement")]
    SentForSettlement,
    #[serde(alias = "Settlement Failed", alias = "settlementFailed")]
    SettlementFailed,
    #[serde(alias = "Settlement Rejected", alias = "settlementRejected")]
    SettlementRejected,
    Cancelled,
    Error,
    Expired,
    Refused,
    #[serde(alias = "Sent for Refund", alias = "sentForRefund")]
    SentForRefund,
    RefundFailed,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct PaymentLinks {
    #[serde(
        rename = "cardPayments:events",
        skip_serializing_if = "Option::is_none"
    )]
    pub events: Option<PaymentLink>,
    #[serde(
        rename = "cardPayments:settle",
        skip_serializing_if = "Option::is_none"
    )]
    pub settle_event: Option<PaymentLink>,
    #[serde(
        rename = "cardPayments:partialSettle",
        skip_serializing_if = "Option::is_none"
    )]
    pub partial_settle_event: Option<PaymentLink>,
    #[serde(
        rename = "cardPayments:refund",
        skip_serializing_if = "Option::is_none"
    )]
    pub refund_event: Option<PaymentLink>,
    #[serde(
        rename = "cardPayments:partialRefund",
        skip_serializing_if = "Option::is_none"
    )]
    pub partial_refund_event: Option<PaymentLink>,
    #[serde(
        rename = "cardPayments:reverse",
        skip_serializing_if = "Option::is_none"
    )]
    pub reverse_event: Option<PaymentLink>,
    #[serde(rename = "tokens:token", skip_serializing_if = "Option::is_none")]
    pub token: Option<SecretPaymentLink>,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct EventLinks {
    #[serde(rename = "payments:events", skip_serializing_if = "Option::is_none")]
    pub events: Option<String>,
}

impl PaymentLinks {
    pub fn get_resource_id(&self) -> Result<ResponseId, error_stack::Report<ConnectorError>> {
        self.events
            .clone()
            .ok_or(
                ConnectorError::MissingRequiredField {
                    field_name: "href resource id".into(),
                }
                .into(),
            )
            .and_then(|event| event.get_response_id())
    }
    pub fn get_response_id_str(
        &self,
    ) -> Result<ResponseIdStr, error_stack::Report<ConnectorError>> {
        self.events
            .clone()
            .ok_or(
                ConnectorError::MissingRequiredField {
                    field_name: "href resource id".into(),
                }
                .into(),
            )
            .and_then(|event| event.get_response_id_str())
    }
    pub fn get_mandate_id(&self) -> Option<MandateReference> {
        self.token.clone().map(|mandate_id| MandateReference {
            connector_mandate_id: Some(mandate_id.href.expose()),
            payment_method_id: None,
            mandate_metadata: None,
            connector_mandate_request_reference_id: None,
        })
    }
}

impl SecretPaymentLink {
    #[cfg_attr(feature = "deja", deja::auto(host = router_env::deja_stand_in::Host, site = "SecretPaymentLink::get_event_data"))]
    pub fn get_event_data(&self) -> Option<String> {
        self.href
            .clone()
            .expose()
            .rsplit_once('/')
            .map(|h| h.1.to_string())
    }
}
impl PaymentLink {
    pub fn get_event_data(&self) -> Option<String> {
        self.href.rsplit_once('/').map(|h| h.1.to_string())
    }

    pub fn get_response_id_str(
        &self,
    ) -> Result<ResponseIdStr, error_stack::Report<ConnectorError>> {
        let id = self.href.rsplit_once('/').map(|h| h.1.to_string()).ok_or(
            ConnectorError::MissingRequiredField {
                field_name: "href resource id".into(),
            },
        )?;
        Ok(ResponseIdStr { id })
    }

    pub fn get_response_id(&self) -> Result<ResponseId, error_stack::Report<ConnectorError>> {
        let id = self.href.rsplit_once('/').map(|h| h.1.to_string()).ok_or(
            ConnectorError::MissingRequiredField {
                field_name: "href resource id".into(),
            },
        )?;
        Ok(ResponseId::ConnectorTransactionId(id))
    }
}
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct PaymentLink {
    pub href: String,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct SecretPaymentLink {
    pub href: Secret<String>,
}

fn get_resource_id<T, F>(
    links: Option<PaymentLinks>,
    transform_fn: F,
) -> Result<T, error_stack::Report<ConnectorError>>
where
    F: Fn(String) -> T,
{
    let reference_id = links
        .and_then(|l| l.events)
        .and_then(|e| e.href.rsplit_once('/').map(|h| h.1.to_string()))
        .map(transform_fn);
    reference_id.ok_or_else(|| {
        ConnectorError::MissingRequiredField {
            field_name: "links.events".into(),
        }
        .into()
    })
}

pub struct ResponseIdStr {
    pub id: String,
}

impl TryFrom<Option<PaymentLinks>> for ResponseIdStr {
    type Error = error_stack::Report<ConnectorError>;
    fn try_from(links: Option<PaymentLinks>) -> Result<Self, Self::Error> {
        get_resource_id(links, |id| Self { id })
    }
}

impl ForeignTryFrom<Option<PaymentLinks>> for ResponseId {
    type Error = error_stack::Report<ConnectorError>;
    fn foreign_try_from(links: Option<PaymentLinks>) -> Result<Self, Self::Error> {
        get_resource_id(links, Self::ConnectorTransactionId)
    }
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Issuer {
    pub authorization_code: Secret<String>,
}

impl Issuer {
    #[cfg_attr(feature = "deja", deja::auto(host = router_env::deja_stand_in::Host, site = "Issuer::new", makes))]
    pub fn new(code: String) -> Self {
        Self {
            authorization_code: Secret::new(code),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaymentsResPaymentInstrument {
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub payment_instrument_type: Option<String>,
    pub card_bin: Option<String>,
    pub last_four: Option<String>,
    pub category: Option<String>,
    // pub expiry_date: Option<ExpiryDate>,
    pub card_brand: Option<String>,
    pub funding_type: Option<String>,
    pub issuer_name: Option<String>,
    pub payment_account_reference: Option<String>,
}

impl PaymentsResPaymentInstrument {
    pub fn new() -> Self {
        Self {
            payment_instrument_type: None,
            card_bin: None,
            last_four: None,
            category: None,
            // expiry_date: None,
            card_brand: None,
            funding_type: None,
            issuer_name: None,
            payment_account_reference: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RiskFactorsInner {
    #[serde(rename = "type")]
    pub risk_type: RiskType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<Detail>,
    pub risk: Risk,
}

impl RiskFactorsInner {
    pub fn new(risk_type: RiskType, risk: Risk) -> Self {
        Self {
            risk_type,
            detail: None,
            risk,
        }
    }
}

#[derive(
    Clone, Copy, Default, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum RiskType {
    #[default]
    Avs,
    Cvc,
    RiskProfile,
}

#[derive(
    Clone, Copy, Default, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum Detail {
    #[default]
    Address,
    Postcode,
}

#[derive(
    Clone, Copy, Default, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum Risk {
    #[default]
    NotChecked,
    NotMatched,
    NotSupplied,
    VerificationFailed,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct PaymentsResponseScheme {
    pub reference: String,
}

impl PaymentsResponseScheme {
    pub fn new(reference: String) -> Self {
        Self { reference }
    }
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WorldpaymodularErrorResponse {
    pub error_name: String,
    pub message: String,
    pub validation_errors: Option<serde_json::Value>,
}

impl WorldpaymodularErrorResponse {
    pub fn default(status_code: u16) -> Self {
        match status_code {
            code @ 404 => Self {
                error_name: format!("{} Not found", code),
                message: "Resource not found".to_string(),
                validation_errors: None,
            },
            code => Self {
                error_name: code.to_string(),
                message: "Unknown error".to_string(),
                validation_errors: None,
            },
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldpaymodularWebhookTransactionId {
    pub event_details: EventDetails,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventDetails {
    pub transaction_reference: String,
    #[serde(rename = "type")]
    pub event_type: EventType,
    pub reference: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldpaymodularWebhookEventType {
    pub event_id: String,
    pub event_timestamp: String,
    pub event_details: EventDetails,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum WorldpaymodularWebhookStatus {
    SentForSettlement,
    Authorized,
    SentForAuthorization,
    Cancelled,
    Error,
    Expired,
    Refused,
    SentForRefund,
    RefundFailed,
}
