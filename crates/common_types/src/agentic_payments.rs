//! Agentic payments related types

#[cfg(feature = "v2")]
use common_enums::enums;
use serde::{Deserialize, Serialize};
#[cfg(feature = "v2")]
use time::PrimitiveDateTime;

/// A card enrollment for agentic payments, kept with the payment method session
#[cfg(feature = "v2")]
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
    /// The provider merchant, which owns the customer and the card
    pub merchant_id: common_utils::id_type::MerchantId,
    /// The processor merchant, which enrolled the card
    pub processor_merchant_id: common_utils::id_type::MerchantId,
}

/// An agentic instruction's approval session, kept in Redis while it can be read
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct AgenticInstructionSession {
    /// The provider merchant, which owns the customer and the card
    pub merchant_id: common_utils::id_type::MerchantId,
    /// The processor merchant, which set up the instruction
    pub processor_merchant_id: common_utils::id_type::MerchantId,
    /// The profile whose key signs the redirect to the merchant
    pub profile_id: common_utils::id_type::ProfileId,
    /// The customer's global id
    pub customer_id: common_utils::id_type::GlobalCustomerId,
    /// The agentic tokenization session id
    pub tokenization_session_id: String,
    /// The instruction the session approves
    pub instruction_id: String,
    /// Where the customer is sent after the approval page
    pub return_url: common_utils::types::Url,
}
