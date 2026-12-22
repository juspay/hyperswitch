pub mod chat;

use api_models::observability::notifier::{
    AlertNotification, MessageId, NotifyResponse, NotifyStatus,
};

use crate::errors::notifier::NotifierResult;

const UNRECOGNISED_REFUSAL: &str = "unrecognised_refusal";
const REFUSAL_CODE_MAX_CHARS: usize = 64;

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

impl Refusal {
    pub fn stored_code(&self) -> String {
        // A provider can answer with a code this service has never seen, and only something
        // shaped like a code is stored.
        let is_shaped_like_a_code = self.code.chars().count() <= REFUSAL_CODE_MAX_CHARS
            && self
                .code
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || character == '_');
        if is_shaped_like_a_code {
            self.code.clone()
        } else {
            UNRECOGNISED_REFUSAL.to_owned()
        }
    }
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
