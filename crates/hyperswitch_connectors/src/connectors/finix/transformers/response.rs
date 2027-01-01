use std::collections::HashMap;

use common_enums::Currency;
use common_utils::types::MinorUnit;
use serde::{Deserialize, Serialize};
use strum::Display;
use time::PrimitiveDateTime;

use super::*;
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct FinixPaymentsResponse {
    pub id: String,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    pub application: Option<Secret<String>>,
    pub amount: MinorUnit,
    pub captured_amount: Option<MinorUnit>,
    pub currency: Currency,
    pub is_void: Option<bool>,
    pub void_state: Option<FinixVoidState>,
    pub source: Option<Secret<String>>,
    pub state: FinixState,
    pub failure_code: Option<String>,
    pub messages: Option<Vec<String>>,
    pub failure_message: Option<String>,
    pub transfer: Option<String>,
    pub tags: Option<FinixTags>,
    #[serde(rename = "type")]
    pub payment_type: Option<FinixPaymentType>,
    // pub trace_id: String,
    pub three_d_secure: Option<FinixThreeDSecure>,
    pub address_verification: Option<String>,
    pub network_details: Option<FinixNetworkDetails>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub enum FinixVoidState {
    UNATTEMPTED,
    PENDING,
    SUCCEEDED,
    FAILED,
    CANCELED,
    #[serde(other)]
    UNKNOWN,
}

impl FinixPaymentsResponse {
    pub(super) fn effective_void_state(&self) -> Option<FinixState> {
        match self.void_state {
            Some(FinixVoidState::UNATTEMPTED) => None,
            Some(FinixVoidState::PENDING) => Some(FinixState::PENDING),
            Some(FinixVoidState::SUCCEEDED) => Some(FinixState::SUCCEEDED),
            Some(FinixVoidState::FAILED | FinixVoidState::CANCELED | FinixVoidState::UNKNOWN) => {
                Some(FinixState::FAILED)
            }
            // Older responses used is_void and state to signal the void outcome.
            None if self.is_void == Some(true) => Some(self.state.clone()),
            None => None,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct FinixNetworkDetails {
    pub brand: Option<String>,
    pub authorization_code: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(untagged)]
pub enum FinixCombinedPaymentResponse {
    SyncResponse(Box<FinixPaymentsResponse>),
    WebhookResponse(Box<FinixEmbedded>),
    WebhookEnvelope {
        #[serde(rename = "_embedded")]
        embedded: Box<FinixEmbedded>,
    },
}
impl FinixCombinedPaymentResponse {
    pub fn get_payment_response(&self) -> Result<FinixPaymentsResponse, ConnectorError> {
        match self {
            Self::SyncResponse(txn_res) => Ok(*txn_res.clone()),
            Self::WebhookResponse(embedded) | Self::WebhookEnvelope { embedded } => {
                match embedded.as_ref() {
                    FinixEmbedded::Authorizations { authorizations } => {
                        authorizations.get_first_event()
                    }
                    FinixEmbedded::Transfers { transfers } => transfers.get_first_event(),
                    FinixEmbedded::Disputes { .. } | FinixEmbedded::Evidences { .. } => {
                        Err(ConnectorError::ResponseHandlingFailed)
                    }
                }
            }
        }
    }
}
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct FinixIdentityResponse {
    pub id: String,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    pub application: Option<String>,
    pub entity: Option<HashMap<String, serde_json::Value>>,
    pub tags: Option<FinixTags>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct FinixInstrumentResponse {
    pub id: String,
    pub created_at: String,
    pub updated_at: String,
    pub application: String,
    pub created_via: Option<String>,
    pub identity: Option<String>,
    #[serde(rename = "type")]
    pub instrument_type: FinixPaymentInstrumentType,
    pub tags: Option<FinixTags>,
    pub card_type: Option<FinixCardType>,
    pub card_brand: Option<String>,
    pub fingerprint: Option<String>,
    pub address: Option<FinixAddress>,
    pub address_verification: Option<String>,
    pub disabled_code: Option<String>,
    pub disabled_message: Option<String>,
    pub enabled: Option<bool>,
    pub name: Option<Secret<String>>,
    pub currency: Option<Currency>,
    pub security_code_verification: Option<String>,
}

#[derive(Default, Debug, Serialize, Deserialize, PartialEq)]
pub struct FinixErrorResponse {
    // pub status_code: u16,
    pub total: Option<i64>,
    #[serde(rename = "_embedded")]
    pub embedded: Option<FinixErrorEmbedded>,
}

#[derive(Default, Debug, Serialize, Deserialize, PartialEq)]
pub struct FinixErrorEmbedded {
    pub errors: Option<Vec<FinixError>>,
}

#[derive(Default, Debug, Serialize, Deserialize, PartialEq)]
pub struct FinixError {
    // pub logref: Option<String>,
    pub message: Option<String>,
    pub code: Option<String>,
}

//------------------- WEBHOOKS

#[derive(Clone, Display, Debug, Serialize, Deserialize)]
pub enum FinixDisputeState {
    INQUIRY,
    PENDING,
    LOST,
    WON,
}
#[derive(Clone, Debug, Serialize, Deserialize)]

pub struct FinixDisputes {
    pub reason: Option<String>,
    pub amount: MinorUnit,
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    pub created_at: Option<PrimitiveDateTime>,
    pub message: Option<String>,
    pub tags: Option<FinixTags>,
    pub occurred_at: Option<String>,
    pub dispute_details: Option<FinixDisputeDetails>,
    pub transfer: String,
    pub application: Option<String>,
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    pub updated_at: Option<PrimitiveDateTime>,
    pub identity: Option<String>,
    pub action: Option<String>,
    pub id: String,
    pub state: FinixDisputeState,
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    pub respond_by: Option<PrimitiveDateTime>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FinixDisputeDetails {
    pub arn: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FinixEvidence {
    pub dispute: String,
    pub id: String,
    pub state: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SingleEventType<T>(Vec<T>);
impl<T: Clone> SingleEventType<T> {
    pub fn get_first_event(&self) -> Result<T, ConnectorError> {
        self.0
            .first()
            .cloned()
            .ok_or(ConnectorError::WebhookBodyDecodingFailed)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum FinixEmbedded {
    Authorizations {
        authorizations: SingleEventType<FinixPaymentsResponse>,
    },
    Transfers {
        transfers: SingleEventType<FinixPaymentsResponse>,
    },
    Disputes {
        disputes: SingleEventType<FinixDisputes>,
    },
    Evidences {
        evidences: SingleEventType<FinixEvidence>,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize)]

pub struct FinixWebhookBody {
    #[serde(rename = "type")]
    pub webhook_type: String,
    pub entity: String,
    #[serde(rename = "_embedded")]
    pub webhook_embedded: FinixEmbedded,
}

//--------------

#[derive(Debug, serde::Deserialize)]
pub struct FinixWebhookSignature {
    pub timestamp: String,
    pub sig: Vec<u8>,
}
