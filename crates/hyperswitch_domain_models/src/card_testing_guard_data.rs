use api_models::admin::CardTestingGuardStatus;
use common_utils::consts::{
    DEFAULT_CARD_TESTING_GUARD_EXPIRY_IN_SECS, DEFAULT_CUSTOMER_ID_BLOCKING_THRESHOLD,
    DEFAULT_GUEST_USER_CARD_BLOCKING_THRESHOLD,
};
use serde::{self, Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct CardTestingGuardData {
    pub is_card_ip_blocking_enabled: bool,
    pub card_ip_blocking_cache_key: Option<String>,
    pub is_guest_user_card_blocking_enabled: bool,
    pub guest_user_card_blocking_cache_key: Option<String>,
    pub is_customer_id_blocking_enabled: bool,
    pub customer_id_blocking_cache_key: Option<String>,
    pub card_testing_guard_expiry: i32,
    pub is_guest_ip_blocking_enabled: bool,
    pub guest_ip_blocking_cache_key: Option<String>,
}

/// Payout card testing guard config, read from `payouts.card_testing_guard_config`
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct PayoutCardTestingGuardConfig {
    /// Count and block failures per card
    pub card_blocking_status: CardTestingGuardStatus,
    /// Failures per card before its payouts are blocked
    pub card_blocking_threshold: i32,
    /// Count and block failures per customer
    pub customer_id_blocking_status: CardTestingGuardStatus,
    /// Failures per customer before its payouts are blocked
    pub customer_id_blocking_threshold: i32,
    /// Seconds a counter lives after its last increment
    pub card_testing_guard_expiry: i32,
}

impl Default for PayoutCardTestingGuardConfig {
    fn default() -> Self {
        Self {
            card_blocking_status: CardTestingGuardStatus::Disabled,
            card_blocking_threshold: DEFAULT_GUEST_USER_CARD_BLOCKING_THRESHOLD,
            customer_id_blocking_status: CardTestingGuardStatus::Disabled,
            customer_id_blocking_threshold: DEFAULT_CUSTOMER_ID_BLOCKING_THRESHOLD,
            card_testing_guard_expiry: DEFAULT_CARD_TESTING_GUARD_EXPIRY_IN_SECS,
        }
    }
}

impl PayoutCardTestingGuardConfig {
    pub fn is_card_blocking_enabled(&self) -> bool {
        matches!(self.card_blocking_status, CardTestingGuardStatus::Enabled)
    }

    pub fn is_customer_id_blocking_enabled(&self) -> bool {
        matches!(
            self.customer_id_blocking_status,
            CardTestingGuardStatus::Enabled
        )
    }

    pub fn is_enabled(&self) -> bool {
        self.is_card_blocking_enabled() || self.is_customer_id_blocking_enabled()
    }

    /// Thresholds of enabled rules and the expiry must be positive
    pub fn is_valid(&self) -> bool {
        self.card_testing_guard_expiry >= 1
            && (!self.is_card_blocking_enabled() || self.card_blocking_threshold >= 1)
            && (!self.is_customer_id_blocking_enabled() || self.customer_id_blocking_threshold >= 1)
    }
}

/// Counter keys of a payout the card testing guard allowed
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PayoutCardTestingGuardData {
    pub card_blocking_cache_key: Option<String>,
    pub customer_id_blocking_cache_key: Option<String>,
    pub card_testing_guard_expiry: i32,
}
