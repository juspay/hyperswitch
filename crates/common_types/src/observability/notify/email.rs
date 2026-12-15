use common_utils::pii;
use serde::{Deserialize, Serialize};

/// Email addresses a notification is sent to, in one email.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmailDestination {
    /// Recipients.
    pub to: Vec<pii::Email>,
    /// Copied recipients.
    #[serde(default)]
    pub cc: Vec<pii::Email>,
}
