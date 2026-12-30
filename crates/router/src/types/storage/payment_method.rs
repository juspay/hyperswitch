use api_models::payment_methods;
use diesel_models::enums;
pub use diesel_models::payment_method::{
    PaymentMethod, PaymentMethodNew, PaymentMethodUpdate, PaymentMethodUpdateInternal,
    TokenizeCoreWorkflow,
};

use crate::types::{api, domain};

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaymentTokenKind {
    Temporary,
    Permanent,
}

#[cfg(feature = "v1")]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CardTokenData {
    pub payment_method_id: Option<String>,
    pub locker_id: Option<String>,
    pub token: String,
    pub network_token_locker_id: Option<String>,
    /// The payment for which the saved-card list offered processor-token checkout.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub processor_token_payment_id: Option<common_utils::id_type::PaymentId>,
}

#[cfg(feature = "v1")]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BankDebitTokenData {
    pub payment_method_id: String,
    pub locker_id: Option<String>,
}

#[cfg(feature = "v1")]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BankRedirectTokenData {
    pub payment_method_id: String,
    pub locker_id: Option<String>,
}

#[cfg(feature = "v2")]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BankDebitTokenData {
    pub payment_method_id: common_utils::id_type::GlobalPaymentMethodId,
    pub locker_id: Option<String>,
    pub storage_type: enums::StorageType,
}
#[cfg(feature = "v2")]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CardTokenData {
    pub payment_method_id: common_utils::id_type::GlobalPaymentMethodId,
    pub locker_id: Option<String>,
    pub token: String,
    pub storage_type: enums::StorageType,
}

#[derive(Debug, Clone, serde::Serialize, Default, serde::Deserialize)]
pub struct PaymentMethodDataWithId {
    pub payment_method: Option<enums::PaymentMethod>,
    pub payment_method_data: Option<domain::PaymentMethodData>,
    pub payment_method_id: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct GenericTokenData {
    pub token: String,
}

#[cfg(feature = "v1")]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct WalletTokenData {
    pub payment_method_id: String,
}

#[cfg(feature = "v2")]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct WalletTokenData {
    pub payment_method_id: common_utils::id_type::GlobalPaymentMethodId,
    pub storage_type: enums::StorageType,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[cfg(feature = "v1")]
pub enum PaymentTokenData {
    // The variants 'Temporary' and 'Permanent' are added for backwards compatibility
    // with any tokenized data present in Redis at the time of deployment of this change
    Temporary(GenericTokenData),
    TemporaryGeneric(GenericTokenData),
    Permanent(CardTokenData),
    PermanentCard(CardTokenData),
    AuthBankDebit(payment_methods::BankAccountTokenData),
    WalletToken(WalletTokenData),
    BankDebit(BankDebitTokenData),
    BankRedirect(BankRedirectTokenData),
}

#[cfg(feature = "v2")]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TemporaryCardTokenData {
    pub card_cvc: Option<hyperswitch_masking::Secret<String>>,
    pub card_holder_name: Option<hyperswitch_masking::Secret<String>>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[cfg(feature = "v2")]
pub enum PaymentTokenData {
    TemporaryGeneric(GenericTokenData),
    PermanentCard(CardTokenData),
    AuthBankDebit(payment_methods::BankAccountTokenData),
    BankDebit(BankDebitTokenData),
    WalletToken(WalletTokenData),
    /// Temporary token that carries only CVC + card holder name for the repeat CIT
    /// (session confirm) flow. The card number/expiry come from the internal PM service.
    TemporaryCardToken(TemporaryCardTokenData),
}

impl PaymentTokenData {
    #[cfg(feature = "v1")]
    pub fn permanent_card(
        payment_method_id: Option<String>,
        locker_id: Option<String>,
        token: String,
        network_token_locker_id: Option<String>,
    ) -> Self {
        Self::PermanentCard(CardTokenData {
            payment_method_id,
            locker_id,
            token,
            network_token_locker_id,
            processor_token_payment_id: None,
        })
    }

    #[cfg(feature = "v1")]
    pub fn with_processor_token_cit(
        mut self,
        payment_id: Option<&common_utils::id_type::PaymentId>,
    ) -> Self {
        if let Self::PermanentCard(card) = &mut self {
            card.processor_token_payment_id = payment_id.cloned();
        }
        self
    }

    #[cfg(feature = "v2")]
    pub fn permanent_card(
        payment_method_id: common_utils::id_type::GlobalPaymentMethodId,
        locker_id: Option<String>,
        token: String,
        storage_type: enums::StorageType,
    ) -> Self {
        Self::PermanentCard(CardTokenData {
            payment_method_id,
            locker_id,
            token,
            storage_type,
        })
    }

    pub fn temporary_generic(token: String) -> Self {
        Self::TemporaryGeneric(GenericTokenData { token })
    }

    #[cfg(feature = "v2")]
    pub fn temporary_card_token(
        card_cvc: Option<hyperswitch_masking::Secret<String>>,
        card_holder_name: Option<hyperswitch_masking::Secret<String>>,
    ) -> Self {
        Self::TemporaryCardToken(TemporaryCardTokenData {
            card_cvc,
            card_holder_name,
        })
    }

    #[cfg(feature = "v2")]
    pub fn bank_debit(
        payment_method_id: common_utils::id_type::GlobalPaymentMethodId,
        locker_id: Option<String>,
        storage_type: enums::StorageType,
    ) -> Self {
        Self::BankDebit(BankDebitTokenData {
            payment_method_id,
            locker_id,
            storage_type,
        })
    }

    #[cfg(feature = "v1")]
    pub fn wallet_token(payment_method_id: String) -> Self {
        Self::WalletToken(WalletTokenData { payment_method_id })
    }

    #[cfg(feature = "v2")]
    pub fn wallet_token(
        payment_method_id: common_utils::id_type::GlobalPaymentMethodId,
        storage_type: enums::StorageType,
    ) -> Self {
        Self::WalletToken(WalletTokenData {
            payment_method_id,
            storage_type,
        })
    }

    #[cfg(feature = "v1")]
    pub fn is_permanent_card(&self) -> bool {
        matches!(self, Self::PermanentCard(_) | Self::Permanent(_))
    }

    #[cfg(feature = "v2")]
    pub fn is_permanent_card(&self) -> bool {
        matches!(self, Self::PermanentCard(_))
    }
}

#[cfg(feature = "v1")]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PaymentMethodListContext {
    pub card_details: Option<api::CardDetailFromLocker>,
    pub hyperswitch_token_data: Option<PaymentTokenData>,
    #[cfg(feature = "payouts")]
    pub bank_transfer_details: Option<api::BankTransferPayout>,
    #[cfg(feature = "payouts")]
    pub wallet_details: Option<hyperswitch_domain_models::payment_method_data::WalletDetail>,
}

#[cfg(feature = "v2")]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum PaymentMethodListContext {
    Card {
        card_details: api::CardDetailFromLocker,
        // TODO: Why can't these fields be mandatory?
        token_data: Option<PaymentTokenData>,
    },
    Bank {
        token_data: Option<PaymentTokenData>,
    },
    #[cfg(feature = "payouts")]
    BankTransfer {
        bank_transfer_details: api::BankPayout,
        token_data: Option<PaymentTokenData>,
    },
    TemporaryToken {
        token_data: Option<PaymentTokenData>,
    },
    BankDebit {
        bank_debit_details: payment_methods::BankDebitDetailsPaymentMethod,
        token_data: Option<PaymentTokenData>,
    },
}

#[cfg(feature = "v2")]
impl PaymentMethodListContext {
    pub(crate) fn get_token_data(&self) -> Option<PaymentTokenData> {
        match self {
            Self::Card { token_data, .. }
            | Self::Bank { token_data }
            | Self::BankTransfer { token_data, .. }
            | Self::TemporaryToken { token_data }
            | Self::BankDebit { token_data, .. } => token_data.clone(),
        }
    }
}

#[derive(Debug, serde::Deserialize, serde::Serialize, Clone)]
pub struct PaymentMethodStatusTrackingData {
    pub payment_method_id: String,
    pub prev_status: enums::PaymentMethodStatus,
    pub curr_status: enums::PaymentMethodStatus,
    pub merchant_id: common_utils::id_type::MerchantId,
    pub last_modified_by: Option<String>,
}

#[derive(Debug, serde::Deserialize, serde::Serialize, Clone)]
pub struct PaymentMethodModularCompatTrackingData {
    pub payment_method_id: String,
    pub merchant_id: common_utils::id_type::MerchantId,
    pub organization_id: common_utils::id_type::OrganizationId,
    pub last_modified_by: Option<String>,
}

#[cfg(feature = "v1")]
#[derive(Debug, serde::Deserialize, serde::Serialize, Clone)]
pub struct NetworkTokenizationTrackingData {
    pub payment_method_id: String,
    pub merchant_id: common_utils::id_type::MerchantId,
    /// Profile the payment was made against. Network tokenization is configured per profile,
    /// so this must come from the payment rather than the merchant's default profile.
    pub profile_id: common_utils::id_type::ProfileId,
    pub customer_id: common_utils::id_type::CustomerId,
    pub payment_method: common_enums::PaymentMethod,
    pub payment_method_type: Option<common_enums::PaymentMethodType>,
    pub billing_name: Option<hyperswitch_masking::Secret<String>>,
    /// Card network captured at payment time, used as a fallback when the card fetched from
    /// the locker does not carry the brand (see `mk_get_card_response`).
    ///
    /// Only non-sensitive card metadata may be stored here: `tracking_data` is persisted
    /// unencrypted and is included in process tracker log spans, so card number and CVC must
    /// always be fetched from the locker instead.
    pub card_network: Option<common_enums::CardNetwork>,
    /// Whether to skip the card account updater (CAU) call when generating the network token.
    /// Resolved at payment time: the per-request override takes precedence over the organization-level configuration, which defaults to `false`.
    /// `None` for tasks scheduled before this field existed, and treated as "do not skip".
    #[serde(default)]
    pub skip_call_to_cau: Option<bool>,
}

#[cfg(feature = "v2")]
#[derive(Debug, serde::Deserialize, serde::Serialize, Clone)]
pub struct NetworkTokenizationTrackingData {
    pub payment_method_id: common_utils::id_type::GlobalPaymentMethodId,
    pub merchant_id: common_utils::id_type::MerchantId,
    /// Profile the payment method was created against. Network tokenization is configured per
    /// profile, so this is used to look up the profile in the async workflow.
    pub profile_id: common_utils::id_type::ProfileId,
    pub customer_id: common_utils::id_type::GlobalCustomerId,
    /// Whether to skip the card account updater (CAU) call when generating the network token.
    /// Resolved at payment time: the per-request override takes precedence over the organization-level configuration, which defaults to `false`.
    /// `None` for tasks scheduled before this field existed, and treated as "do not skip".
    #[serde(default)]
    pub skip_call_to_cau: Option<bool>,
}
