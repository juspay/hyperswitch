pub mod chat;
pub mod email;

use api_models::observability::notifier::{
    AlertNotification, MessageId, NotifyResponse, NotifyStatus,
};

use crate::errors::notifier::NotifierResult;

// Only used inside this crate, where the futures need not be `Send`.
#[allow(async_fn_in_trait)]
pub trait Notifier {
    type Destination;

    async fn notify(
        &self,
        to: &Self::Destination,
        alert: &AlertNotification,
    ) -> NotifierResult<Outcome>;
}

pub struct AlertNotifier<'a, C, S> {
    pub client: C,
    pub style: &'a S,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Delivered { reference: Option<MessageId> },
    Refused(Refusal),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub code: String,
    pub retry_after_seconds: Option<u64>,
}

impl From<Outcome> for NotifyResponse {
    fn from(outcome: Outcome) -> Self {
        match outcome {
            Outcome::Delivered { reference } => Self {
                status: NotifyStatus::Delivered,
                reference,
                error_code: None,
                retry_after_seconds: None,
            },
            Outcome::Refused(Refusal {
                code,
                retry_after_seconds,
            }) => Self {
                status: NotifyStatus::Refused,
                reference: None,
                error_code: Some(code),
                retry_after_seconds,
            },
        }
    }
}
