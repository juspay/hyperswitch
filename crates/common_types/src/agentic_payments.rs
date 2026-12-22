//! Agentic payments related types

use common_enums::enums;
use serde::{Deserialize, Serialize};
use time::PrimitiveDateTime;

/// A card enrollment for agentic payments, kept with the payment method session
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct AgenticEnrollmentSession {
    /// The agentic tokenization enrollment session id
    pub session_id: String,
    /// The page where the customer adds the card
    pub auth_url: common_utils::types::Url,
    /// When the page stops working
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub expires_at: PrimitiveDateTime,
    /// The enrollment's status
    pub status: enums::AgenticEnrollmentStatus,
    /// The saved card
    pub payment_method_id: Option<common_utils::id_type::GlobalPaymentMethodId>,
}
