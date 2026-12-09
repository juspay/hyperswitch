pub use common_types::observability::notify::chat::MessageId;
use hyperswitch_masking::Secret;
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotifyRequest {
    pub destination: NotifyDestination,
    pub alert: AlertNotification,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum NotifyDestination {
    Chat {
        id: String,
        #[serde(default)]
        placement: ChatPlacement,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ChatPlacement {
    #[default]
    New,
    InThread {
        message_id: MessageId,
    },
    Replace {
        message_id: MessageId,
    },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlertNotification {
    pub severity: AlertSeverity,
    pub headings: Vec<String>,
    pub body: Secret<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertSeverity {
    Sev1,
    Sev2,
    Sev3,
    Resolved,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NotifyStatus {
    Delivered,
    Refused,
}

#[derive(Debug, Serialize)]
pub struct NotifyResponse {
    pub status: NotifyStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference: Option<MessageId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_after_seconds: Option<u64>,
}
