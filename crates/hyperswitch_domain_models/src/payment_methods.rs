use std::{collections::HashMap, future::Future, pin::Pin, sync::Arc};

#[cfg(feature = "v1")]
use api_models::payments;
use api_models::{customers, payment_methods};
// specific imports because of using the macro
use common_enums::enums::MerchantStorageScheme;
#[cfg(feature = "v1")]
use common_utils::errors::ValidationError;
#[cfg(feature = "v2")]
use common_utils::{crypto::Encryptable, encryption::Encryption, types::keymanager::ToEncryptable};
#[cfg(feature = "v1")]
use common_utils::{crypto::Encryptable, encryption::Encryption, types::keymanager::ToEncryptable};
use common_utils::{
    errors::{CustomResult, ParsingError},
    id_type, pii,
    types::CreatedBy,
};
pub use diesel_models::{
    enums as storage_enums, PaymentMethodUpdate as StoragePaymentMethodUpdate,
};
#[cfg(feature = "v1")]
use hyperswitch_masking::ExposeInterface;
use hyperswitch_masking::Secret;
#[cfg(feature = "v1")]
use router_env::logger;
#[cfg(feature = "v1")]
use rustc_hash::FxHashMap;
#[cfg(feature = "v2")]
use rustc_hash::FxHashMap;
use serde_json::Value;
use time::PrimitiveDateTime;

#[cfg(feature = "v1")]
use crate::transformers::ForeignTryFrom;
#[cfg(feature = "v2")]
use crate::{address::Address, platform::Initiator};
use crate::{
    mandates::{self, CommonMandateReference},
    merchant_key_store::MerchantKeyStore,
    payment_method_data as domain_payment_method_data,
};

#[derive(Debug, serde::Deserialize, serde::Serialize, Clone)]
pub struct VaultId(String);

impl VaultId {
    pub fn get_string_repr(&self) -> &String {
        &self.0
    }

    pub fn generate(id: String) -> Self {
        Self(id)
    }
}
#[cfg(feature = "v1")]
#[derive(Clone, Debug, router_derive::ToEncryption)]
pub struct PaymentMethod {
    /// Customer_id is made optional to support guest checkout flow when modular pm is enabled
    pub customer_id: Option<id_type::CustomerId>,
    pub merchant_id: id_type::MerchantId,
    pub payment_method_id: String,
    pub accepted_currency: Option<Vec<storage_enums::Currency>>,
    pub scheme: Option<String>,
    pub token: Option<String>,
    pub cardholder_name: Option<Secret<String>>,
    pub issuer_name: Option<String>,
    pub issuer_country: Option<String>,
    pub payer_country: Option<Vec<String>>,
    pub is_stored: Option<bool>,
    pub swift_code: Option<String>,
    pub direct_debit_token: Option<String>,
    pub created_at: PrimitiveDateTime,
    pub last_modified: PrimitiveDateTime,
    pub payment_method: Option<storage_enums::PaymentMethod>,
    pub payment_method_type: Option<storage_enums::PaymentMethodType>,
    pub payment_method_issuer: Option<String>,
    pub payment_method_issuer_code: Option<storage_enums::PaymentMethodIssuerCode>,
    pub metadata: Option<pii::SecretSerdeValue>,
    #[encrypt(ty = Value)]
    pub payment_method_data: Option<Encryptable<Secret<Value>>>,
    pub locker_id: Option<String>,
    pub last_used_at: PrimitiveDateTime,
    pub connector_mandate_details: Option<Value>,
    pub customer_acceptance: Option<pii::SecretSerdeValue>,
    pub status: storage_enums::PaymentMethodStatus,
    pub network_transaction_id: Option<String>,
    pub network_transaction_link_id: Option<String>,
    pub client_secret: Option<String>,
    #[encrypt(ty = Value)]
    pub payment_method_billing_address: Option<Encryptable<Secret<Value>>>,
    pub updated_by: Option<String>,
    pub version: common_enums::ApiVersion,
    pub network_token_requestor_reference_id: Option<String>,
    pub network_token_locker_id: Option<String>,
    #[encrypt(ty = Value)]
    pub network_token_payment_method_data: Option<Encryptable<Secret<Value>>>,
    pub vault_source_details: PaymentMethodVaultSourceDetails,
    pub created_by: Option<CreatedBy>,
    pub last_modified_by: Option<CreatedBy>,
    #[encrypt(ty = Value)]
    pub customer_details: Option<Encryptable<Secret<Value>>>,
    pub locker_fingerprint_id: Option<String>,
    #[encrypt(ty = Value)]
    pub network_tokenization_data: Option<Encryptable<Secret<Value>>>,
    pub storage_type: Option<common_enums::StorageType>,
    pub compatibility_updated_at: Option<PrimitiveDateTime>,
    pub connector_payment_method_details: Option<pii::SecretSerdeValue>,
}

#[cfg(feature = "v2")]
#[derive(Clone, Debug, router_derive::ToEncryption, serde::Serialize)]
pub struct PaymentMethod {
    /// The identifier for the payment method. Using this recurring payments can be made
    pub id: id_type::GlobalPaymentMethodId,

    /// The customer id against which the payment method is saved
    /// It is made optional to support guest checkout tokenization
    pub customer_id: Option<id_type::GlobalCustomerId>,

    /// The merchant id against which the payment method is saved
    pub merchant_id: id_type::MerchantId,
    /// The merchant connector account id of the external vault where the payment method is saved
    pub external_vault_source: Option<id_type::MerchantConnectorAccountId>,
    pub created_at: PrimitiveDateTime,
    pub last_modified: PrimitiveDateTime,
    pub payment_method_type: Option<storage_enums::PaymentMethod>,
    pub payment_method_subtype: Option<storage_enums::PaymentMethodType>,
    #[encrypt(ty = Value)]
    pub payment_method_data: Option<Encryptable<domain_payment_method_data::PaymentMethodsData>>,
    pub locker_id: Option<VaultId>,
    pub last_used_at: PrimitiveDateTime,
    pub connector_mandate_details: Option<CommonMandateReference>,
    pub customer_acceptance: Option<pii::SecretSerdeValue>,
    pub status: storage_enums::PaymentMethodStatus,
    pub network_transaction_id: Option<String>,
    pub network_transaction_link_id: Option<String>,
    pub client_secret: Option<String>,
    #[encrypt(ty = Value)]
    pub payment_method_billing_address: Option<Encryptable<Address>>,
    pub updated_by: Option<String>,
    pub locker_fingerprint_id: Option<String>,
    pub auxiliary_fingerprint_id: Option<String>,
    pub version: common_enums::ApiVersion,
    pub network_token_requestor_reference_id: Option<String>,
    pub network_token_locker_id: Option<String>,
    #[encrypt(ty = Value)]
    pub network_token_payment_method_data:
        Option<Encryptable<domain_payment_method_data::PaymentMethodsData>>,
    #[encrypt(ty = Value)]
    pub external_vault_token_data: Option<Encryptable<payment_methods::ExternalVaultTokenData>>,
    pub vault_type: Option<storage_enums::VaultType>,
    pub created_by: Option<CreatedBy>,
    pub last_modified_by: Option<CreatedBy>,
    #[encrypt(ty = Value)]
    pub customer_details: Option<Encryptable<customers::CustomerDocumentDetails>>,
    #[encrypt(ty = Value)]
    pub network_tokenization_data:
        Option<Encryptable<PaymentMethodNetworkTokenizationDataDomainType>>,
    pub compatibility_updated_at: Option<PrimitiveDateTime>,
    pub network_token_requestor: Option<storage_enums::NetworkTokenRequestor>,
}

impl PaymentMethod {
    #[cfg(feature = "v1")]
    pub fn get_id(&self) -> &String {
        &self.payment_method_id
    }

    #[cfg(feature = "v1")]
    pub fn get_payment_methods_data(
        &self,
    ) -> Option<domain_payment_method_data::PaymentMethodsData> {
        self.payment_method_data
            .clone()
            .map(|value| value.into_inner().expose())
            .and_then(|value| {
                serde_json::from_value::<domain_payment_method_data::PaymentMethodsData>(value)
                    .map_err(|error| {
                        logger::warn!(
                            ?error,
                            "Failed to parse payment method data in payment method info"
                        );
                    })
                    .ok()
            })
    }

    #[cfg(feature = "v2")]
    pub fn get_id(&self) -> &id_type::GlobalPaymentMethodId {
        &self.id
    }

    #[cfg(feature = "v1")]
    pub fn get_payment_method_type(&self) -> Option<storage_enums::PaymentMethod> {
        self.payment_method
    }

    #[cfg(feature = "v1")]
    pub fn is_pm_volatile(&self) -> bool {
        matches!(self.storage_type, Some(common_enums::StorageType::Volatile))
    }

    /// Whether this is an Apple Pay or Google Pay wallet whose decrypted token (DPAN and expiry)
    /// was saved in the locker, so a merchant initiated payment can be sent with it and the network
    /// transaction id of the original payment. Such a wallet gets a `locker_id` only when its
    /// decrypted token was vaulted.
    #[cfg(feature = "v1")]
    pub fn has_saved_decrypted_wallet_token(&self) -> bool {
        self.get_payment_method_type() == Some(storage_enums::PaymentMethod::Wallet)
            && matches!(
                self.get_payment_method_subtype(),
                Some(storage_enums::PaymentMethodType::ApplePay)
                    | Some(storage_enums::PaymentMethodType::GooglePay)
            )
            && self.locker_id.is_some()
    }

    /// The card network saved with a wallet payment method, if it parses.
    #[cfg(feature = "v1")]
    pub fn get_wallet_card_network(&self) -> Option<common_enums::CardNetwork> {
        match self.get_payment_methods_data()? {
            domain_payment_method_data::PaymentMethodsData::WalletDetails(wallet_info) => {
                wallet_info.card_network.and_then(|card_network| {
                    card_network
                        .parse::<common_enums::CardNetwork>()
                        .inspect_err(|error| {
                            logger::warn!(?error, "Failed to parse saved wallet card network")
                        })
                        // The card network is optional for the MIT: connectors can derive it from
                        // the token's BIN (Worldpay Vantiv does), so an unrecognised value is
                        // logged and dropped instead of failing the payment.
                        .ok()
                })
            }
            _ => None,
        }
    }

    #[cfg(feature = "v2")]
    pub fn get_payment_method_type(&self) -> Option<storage_enums::PaymentMethod> {
        self.payment_method_type
    }

    #[cfg(feature = "v1")]
    pub fn get_payment_method_subtype(&self) -> Option<storage_enums::PaymentMethodType> {
        self.payment_method_type
    }

    #[cfg(feature = "v2")]
    pub fn get_payment_method_subtype(&self) -> Option<storage_enums::PaymentMethodType> {
        self.payment_method_subtype
    }

    #[cfg(feature = "v1")]
    pub fn get_common_mandate_reference(&self) -> Result<CommonMandateReference, ParsingError> {
        let payments_data = self
            .connector_mandate_details
            .clone()
            .map(|mut mandate_details| {
                mandate_details
                    .as_object_mut()
                    .map(|obj| obj.remove("payouts"));

                diesel_models::CommonMandateReference::parse_payments_reference_with_token_fallback(
                    mandate_details,
                )
                .map(mandates::PaymentsMandateReference::from)
            })
            .transpose()
            .map_err(|err| {
                router_env::logger::error!("Failed to parse payments data: {:?}", err);
                ParsingError::StructParseFailure("Failed to parse payments data")
            })?;

        let payouts_data = self
            .connector_mandate_details
            .clone()
            .map(|mandate_details| {
                serde_json::from_value::<Option<CommonMandateReference>>(mandate_details)
                    .inspect_err(|err| {
                        router_env::logger::error!("Failed to parse payouts data: {:?}", err);
                    })
                    .map(|optional_common_mandate_details| {
                        optional_common_mandate_details
                            .and_then(|common_mandate_details| common_mandate_details.payouts)
                    })
            })
            .transpose()
            .map_err(|err| {
                router_env::logger::error!("Failed to parse payouts data: {:?}", err);
                ParsingError::StructParseFailure("Failed to parse payouts data")
            })?
            .flatten();

        Ok(CommonMandateReference {
            payments: payments_data,
            payouts: payouts_data,
        })
    }

    #[cfg(feature = "v2")]
    pub fn get_common_mandate_reference(&self) -> Result<CommonMandateReference, ParsingError> {
        if let Some(value) = &self.connector_mandate_details {
            Ok(value.clone())
        } else {
            Ok(CommonMandateReference {
                payments: None,
                payouts: None,
            })
        }
    }

    #[cfg(feature = "v1")]
    pub fn get_payment_connector_customer_id(
        &self,
        merchant_connector_account_id: id_type::MerchantConnectorAccountId,
    ) -> Result<Option<String>, ParsingError> {
        let common_mandate_reference = self.get_common_mandate_reference()?;
        Ok(common_mandate_reference
            .payments
            .as_ref()
            .and_then(|payments| payments.get(&merchant_connector_account_id))
            .and_then(|record| record.connector_customer_id.clone()))
    }

    #[cfg(feature = "v2")]
    pub fn get_payment_connector_customer_id(
        &self,
        merchant_connector_account_id: id_type::MerchantConnectorAccountId,
    ) -> Result<Option<String>, ParsingError> {
        todo!()
    }

    #[cfg(feature = "v1")]
    pub fn get_payout_connector_customer_id(
        &self,
        merchant_connector_account_id: id_type::MerchantConnectorAccountId,
    ) -> Result<Option<String>, ParsingError> {
        let common_mandate_reference = self.get_common_mandate_reference()?;
        Ok(common_mandate_reference
            .payouts
            .as_ref()
            .and_then(|payouts| payouts.get(&merchant_connector_account_id))
            .and_then(|record| record.connector_customer_id.clone()))
    }

    #[cfg(feature = "v1")]
    pub fn get_payment_method_metadata(
        &self,
        optional_metadata: Option<pii::SecretSerdeValue>,
    ) -> Option<pii::SecretSerdeValue> {
        common_utils::merge_json_values(self.metadata.clone(), optional_metadata)
    }

    #[cfg(feature = "v2")]
    pub fn get_payout_connector_customer_id(
        &self,
        merchant_connector_account_id: id_type::MerchantConnectorAccountId,
    ) -> Result<Option<String>, ParsingError> {
        todo!()
    }

    #[cfg(feature = "v2")]
    pub fn set_payment_method_type(&mut self, payment_method_type: common_enums::PaymentMethod) {
        self.payment_method_type = Some(payment_method_type);
    }

    #[cfg(feature = "v2")]
    pub fn set_payment_method_subtype(
        &mut self,
        payment_method_subtype: common_enums::PaymentMethodType,
    ) {
        self.payment_method_subtype = Some(payment_method_subtype);
    }

    /// Filters customer payment methods to keep only the latest Apple Pay and Google Pay method
    /// when multiple DPANs exist. All other payment methods are returned unchanged.
    #[cfg(feature = "v1")]
    pub fn filter_latest_wallet_methods<T: Clone>(
        payment_methods: Vec<T>,
        wallet_details: impl Fn(
            &T,
        ) -> (
            common_enums::PaymentMethod,
            Option<common_enums::PaymentMethodType>,
            Option<PrimitiveDateTime>,
        ),
    ) -> Vec<T> {
        let (wallet_methods, other_methods): (Vec<_>, Vec<_>) =
            payment_methods.into_iter().partition(|pm| {
                let (payment_method, payment_method_type, _) = wallet_details(pm);
                payment_method == common_enums::PaymentMethod::Wallet
                    && (payment_method_type == Some(common_enums::PaymentMethodType::ApplePay)
                        || payment_method_type == Some(common_enums::PaymentMethodType::GooglePay))
            });

        let latest_wallet_methods = [
            common_enums::PaymentMethodType::ApplePay,
            common_enums::PaymentMethodType::GooglePay,
        ]
        .into_iter()
        .filter_map(|wallet_type| {
            wallet_methods
                .iter()
                .filter(|pm| wallet_details(pm).1 == Some(wallet_type))
                .min_by_key(|pm| std::cmp::Reverse(wallet_details(pm).2))
                .cloned()
        });

        other_methods
            .into_iter()
            .chain(latest_wallet_methods)
            .collect()
    }
}

#[cfg(feature = "v2")]
#[derive(Clone, Debug)]
pub struct PaymentMethodUpdate {
    pub update_last_used_at: Option<bool>,
    pub payment_method_data: Option<payment_methods::PaymentMethodUpdateData>,
    pub connector_token_details: Option<payment_methods::ConnectorTokenDetails>,
    pub network_transaction_id: Option<Secret<String>>,
    pub acknowledgement_status: Option<common_enums::AcknowledgementStatus>,
    pub customer_acceptance: Option<common_types::payments::CustomerAcceptance>,
    pub network_tokenization: Option<common_types::payment_methods::NetworkTokenization>,
    pub source_payment_method_data: Option<crate::vault::PaymentMethodVaultingData>,
    pub status: Option<common_enums::PaymentMethodStatus>,
    pub billing: Option<Address>,
}

#[cfg(feature = "v2")]
impl From<payment_methods::PaymentMethodUpdate> for PaymentMethodUpdate {
    fn from(value: payment_methods::PaymentMethodUpdate) -> Self {
        Self {
            update_last_used_at: value.update_last_used_at,
            payment_method_data: value.payment_method_data,
            connector_token_details: value.connector_token_details,
            network_transaction_id: value.network_transaction_id,
            acknowledgement_status: value.acknowledgement_status,
            customer_acceptance: value.customer_acceptance,
            network_tokenization: None,
            source_payment_method_data: None,
            status: value.acknowledgement_status.map(|ack| ack.into()),
            billing: value.billing.map(From::from),
        }
    }
}

#[cfg(feature = "v2")]
impl PaymentMethodUpdate {
    /// A payment acknowledgement can save a volatile card only with consent (sent with the
    /// payment, or kept on the volatile record from session confirm) and a customer.
    pub fn can_promote_volatile_payment_method(
        &self,
        customer_id: Option<&id_type::GlobalCustomerId>,
    ) -> bool {
        self.status == Some(common_enums::PaymentMethodStatus::Active)
            && self.customer_acceptance.is_some()
            && customer_id.is_some()
    }

    pub fn fetch_card_cvc_update(&self) -> Option<Secret<String>> {
        match &self.payment_method_data {
            Some(payment_methods::PaymentMethodUpdateData::Card(card_update)) => {
                card_update.card_cvc.clone()
            }
            _ => None,
        }
    }

    pub fn is_payment_method_metadata_update(&self) -> bool {
        match &self.payment_method_data {
            Some(payment_methods::PaymentMethodUpdateData::Card(card_update)) => {
                card_update.card_holder_name.is_some() || card_update.nick_name.is_some()
            }
            Some(payment_methods::PaymentMethodUpdateData::BankDebit(bank_debit_update)) => {
                match bank_debit_update {
                    payment_methods::BankDebitDetailUpdate::Ach {
                        bank_account_holder_name,
                    } => bank_account_holder_name.is_some(),
                }
            }
            Some(payment_methods::PaymentMethodUpdateData::Wallet(wallet_update)) => {
                wallet_update.is_metadata_update()
            }
            None => false,
        }
    }

    pub fn is_payment_method_update_required(&self) -> bool {
        self.update_last_used_at == Some(true)
            || self.is_payment_method_metadata_update()
            || self.connector_token_details.is_some()
            || self.network_transaction_id.is_some()
            || self.acknowledgement_status.is_some()
            || self.status.is_some()
            || self.billing.is_some()
    }
}

#[cfg(feature = "v2")]
impl
    From<(
        &payment_methods::PaymentMethodCreate,
        crate::vault::PaymentMethodVaultingData,
    )> for PaymentMethodUpdate
{
    fn from(
        value: (
            &payment_methods::PaymentMethodCreate,
            crate::vault::PaymentMethodVaultingData,
        ),
    ) -> Self {
        let (req, source_payment_method_data) = value;
        let payment_method_data = match &req.payment_method_data {
            payment_methods::PaymentMethodCreateData::Card(card_data) => Some(
                payment_methods::PaymentMethodUpdateData::Card(payment_methods::CardDetailUpdate {
                    card_holder_name: card_data.card_holder_name.clone(),
                    nick_name: card_data.nick_name.clone(),
                    card_cvc: card_data.card_cvc.clone(),
                }),
            ),
            payment_methods::PaymentMethodCreateData::BankDebit(
                payment_methods::BankDebitDetail::Ach {
                    bank_account_holder_name,
                    bank_type,
                    bank_holder_type,
                    ..
                },
            ) => Some(payment_methods::PaymentMethodUpdateData::BankDebit(
                payment_methods::BankDebitDetailUpdate::Ach {
                    bank_account_holder_name: bank_account_holder_name.clone(),
                },
            )),
            payment_methods::PaymentMethodCreateData::ProxyCard(_)
            | payment_methods::PaymentMethodCreateData::Wallet(_)
            | payment_methods::PaymentMethodCreateData::BankRedirect(_) => None,
        };

        Self {
            payment_method_data,
            update_last_used_at: None,
            connector_token_details: None,
            network_transaction_id: None,
            acknowledgement_status: None,
            customer_acceptance: None,
            network_tokenization: req.network_tokenization.clone(),
            source_payment_method_data: Some(source_payment_method_data),
            status: None,
            billing: None,
        }
    }
}

#[cfg(feature = "v2")]
#[derive(Clone, Debug, router_derive::ToEncryption)]
pub struct PaymentMethodSession {
    pub id: id_type::GlobalPaymentMethodSessionId,
    pub customer_id: Option<id_type::GlobalCustomerId>,
    #[encrypt(ty = Value)]
    pub billing: Option<Encryptable<Address>>,
    pub return_url: Option<common_utils::types::Url>,
    pub psp_tokenization: Option<common_types::payment_methods::PspTokenization>,
    pub network_tokenization: Option<common_types::payment_methods::NetworkTokenization>,
    pub tokenization_data: Option<pii::SecretSerdeValue>,
    pub expires_at: PrimitiveDateTime,
    pub associated_payment_methods:
        Option<Vec<common_types::payment_methods::AssociatedPaymentMethods>>,
    pub associated_payment: Option<id_type::GlobalPaymentId>,
    pub associated_token_id: Option<id_type::GlobalTokenId>,
    pub storage_type: common_enums::StorageType,
    pub keep_alive: bool,
    pub agentic_enrollment: Option<common_types::agentic_payments::AgenticEnrollmentSession>,
}

#[cfg(feature = "v1")]
#[derive(Clone, Debug)]
pub struct VaultCardData {
    pub card_number: Secret<String>,
    pub card_exp_year: Option<Secret<String>>,
    pub card_exp_month: Option<Secret<String>>,
}

/// Domain-level vault payment method token data (populated only for the repeat CIT / proxy-card
/// path where the PM service returns vault token references instead of real card data).
#[cfg(feature = "v1")]
#[derive(Clone, Debug)]
pub enum VaultPaymentMethodData {
    VaultCardData(VaultCardData),
}

#[cfg(feature = "v1")]
#[derive(Clone, Debug)]
pub struct PaymentMethodWithRawData {
    pub payment_method: PaymentMethod,
    pub raw_payment_method_data: Option<domain_payment_method_data::PaymentMethodData>,
    pub vault_payment_method_token_data: Option<VaultPaymentMethodData>,
}

#[router_derive::track_async_interface]
#[async_trait::async_trait]
pub trait PaymentMethodInterface {
    type Error;
    #[cfg(feature = "v1")]
    async fn find_payment_method(
        &self,
        key_store: &MerchantKeyStore,
        payment_method_id: &str,
        storage_scheme: MerchantStorageScheme,
    ) -> CustomResult<PaymentMethod, Self::Error>;

    #[cfg(feature = "v2")]
    async fn find_payment_method(
        &self,
        key_store: &MerchantKeyStore,
        payment_method_id: &id_type::GlobalPaymentMethodId,
        storage_scheme: MerchantStorageScheme,
    ) -> CustomResult<PaymentMethod, Self::Error>;

    async fn find_payment_method_by_locker_id(
        &self,
        key_store: &MerchantKeyStore,
        locker_id: &str,
        storage_scheme: MerchantStorageScheme,
    ) -> CustomResult<PaymentMethod, Self::Error>;

    #[cfg(feature = "v1")]
    async fn find_payment_methods_by_merchant_id_payment_method_ids(
        &self,
        key_store: &MerchantKeyStore,
        merchant_id: &id_type::MerchantId,
        payment_method_ids: &[String],
        storage_scheme: MerchantStorageScheme,
    ) -> CustomResult<Vec<PaymentMethod>, Self::Error>;

    #[cfg(feature = "v1")]
    async fn find_payment_method_by_customer_id_merchant_id_list(
        &self,
        key_store: &MerchantKeyStore,
        customer_id: &id_type::CustomerId,
        merchant_id: &id_type::MerchantId,
        limit: Option<i64>,
    ) -> CustomResult<Vec<PaymentMethod>, Self::Error>;

    // Need to fix this once we start moving to v2 for payment method
    #[cfg(feature = "v2")]
    async fn find_payment_method_list_by_global_customer_id(
        &self,
        key_store: &MerchantKeyStore,
        id: &id_type::GlobalCustomerId,
        limit: Option<i64>,
    ) -> CustomResult<Vec<PaymentMethod>, Self::Error>;

    #[cfg(feature = "v1")]
    #[allow(clippy::too_many_arguments)]
    async fn find_payment_method_by_customer_id_merchant_id_status(
        &self,
        key_store: &MerchantKeyStore,
        customer_id: &id_type::CustomerId,
        merchant_id: &id_type::MerchantId,
        status: common_enums::PaymentMethodStatus,
        limit: Option<i64>,
        storage_scheme: MerchantStorageScheme,
    ) -> CustomResult<Vec<PaymentMethod>, Self::Error>;

    #[cfg(feature = "v1")]
    #[allow(clippy::too_many_arguments)]
    async fn find_payment_method_by_customer_id_merchant_id_status_pm_type(
        &self,
        key_store: &MerchantKeyStore,
        customer_id: &id_type::CustomerId,
        merchant_id: &id_type::MerchantId,
        status: common_enums::PaymentMethodStatus,
        payment_method_type: common_enums::PaymentMethodType,
        limit: Option<i64>,
        storage_scheme: MerchantStorageScheme,
    ) -> CustomResult<Vec<PaymentMethod>, Self::Error>;

    #[cfg(feature = "v2")]
    #[allow(clippy::too_many_arguments)]
    async fn find_payment_method_by_global_customer_id_merchant_id_status(
        &self,
        key_store: &MerchantKeyStore,
        customer_id: &id_type::GlobalCustomerId,
        merchant_id: &id_type::MerchantId,
        status: common_enums::PaymentMethodStatus,
        limit: Option<i64>,
        storage_scheme: MerchantStorageScheme,
    ) -> CustomResult<Vec<PaymentMethod>, Self::Error>;

    #[cfg(feature = "v2")]
    #[allow(clippy::too_many_arguments)]
    async fn find_payment_method_by_global_customer_id_merchant_id_statuses(
        &self,
        key_store: &MerchantKeyStore,
        customer_id: &id_type::GlobalCustomerId,
        merchant_id: &id_type::MerchantId,
        statuses: Vec<common_enums::PaymentMethodStatus>,
        limit: Option<i64>,
        storage_scheme: MerchantStorageScheme,
    ) -> CustomResult<Vec<PaymentMethod>, Self::Error>;

    #[cfg(feature = "v1")]
    async fn get_payment_method_count_by_customer_id_merchant_id_status(
        &self,
        customer_id: &id_type::CustomerId,
        merchant_id: &id_type::MerchantId,
        status: common_enums::PaymentMethodStatus,
    ) -> CustomResult<i64, Self::Error>;

    async fn get_payment_method_count_by_merchant_id_status(
        &self,
        merchant_id: &id_type::MerchantId,
        status: common_enums::PaymentMethodStatus,
    ) -> CustomResult<i64, Self::Error>;

    async fn insert_payment_method(
        &self,
        key_store: &MerchantKeyStore,
        payment_method: PaymentMethod,
        storage_scheme: MerchantStorageScheme,
        compat_action: Option<PaymentMethodCompatAction>,
    ) -> CustomResult<PaymentMethod, Self::Error>;

    async fn update_payment_method(
        &self,
        key_store: &MerchantKeyStore,
        payment_method: PaymentMethod,
        payment_method_update: StoragePaymentMethodUpdate,
        storage_scheme: MerchantStorageScheme,
        compat_action: Option<PaymentMethodCompatAction>,
    ) -> CustomResult<PaymentMethod, Self::Error>;

    #[cfg(feature = "v2")]
    async fn delete_payment_method(
        &self,
        key_store: &MerchantKeyStore,
        payment_method: PaymentMethod,
        initiator: Option<&Initiator>,
    ) -> CustomResult<PaymentMethod, Self::Error>;

    async fn find_payment_method_by_fingerprint_id(
        &self,
        key_store: &MerchantKeyStore,
        fingerprint_id: &str,
    ) -> CustomResult<PaymentMethod, Self::Error>;

    #[cfg(feature = "v2")]
    async fn find_payment_methods_by_auxiliary_fingerprint_id_and_status(
        &self,
        key_store: &MerchantKeyStore,
        customer_id: &id_type::GlobalCustomerId,
        merchant_id: &id_type::MerchantId,
        auxiliary_fingerprint_id: &str,
        status: common_enums::PaymentMethodStatus,
    ) -> CustomResult<Vec<PaymentMethod>, Self::Error>;

    #[cfg(feature = "v1")]
    async fn delete_payment_method_by_merchant_id_payment_method_id(
        &self,
        key_store: &MerchantKeyStore,
        merchant_id: &id_type::MerchantId,
        payment_method_id: &str,
    ) -> CustomResult<PaymentMethod, Self::Error>;
}

type PaymentMethodCompatFuture<'a> = Pin<Box<dyn Future<Output = ()> + Send + 'a>>;
type PaymentMethodCompatFn =
    dyn for<'a> Fn(&'a PaymentMethod) -> PaymentMethodCompatFuture<'a> + Send + Sync;

pub struct PaymentMethodCompatAction(Arc<PaymentMethodCompatFn>);

impl PaymentMethodCompatAction {
    pub fn new<F>(action: F) -> Self
    where
        F: for<'a> Fn(&'a PaymentMethod) -> PaymentMethodCompatFuture<'a> + Send + Sync + 'static,
    {
        Self(Arc::new(action))
    }

    pub async fn execute(&self, payment_method: &PaymentMethod) {
        self.0(payment_method).await;
    }
}

#[cfg(feature = "v2")]
pub enum PaymentMethodsSessionUpdateEnum {
    GeneralUpdate {
        billing: Box<Option<Encryptable<Address>>>,
        psp_tokenization: Option<common_types::payment_methods::PspTokenization>,
        network_tokenization: Option<common_types::payment_methods::NetworkTokenization>,
        tokenization_data: Option<pii::SecretSerdeValue>,
    },
    UpdateAssociatedPaymentMethods {
        associated_payment_methods:
            Option<Vec<common_types::payment_methods::AssociatedPaymentMethods>>,
    },
    UpdateAgenticEnrollment {
        agentic_enrollment: Box<common_types::agentic_payments::AgenticEnrollmentSession>,
    },
}

#[cfg(feature = "v2")]
impl From<PaymentMethodsSessionUpdateEnum> for PaymentMethodsSessionUpdateInternal {
    fn from(update: PaymentMethodsSessionUpdateEnum) -> Self {
        match update {
            PaymentMethodsSessionUpdateEnum::GeneralUpdate {
                billing,
                psp_tokenization,
                network_tokenization,
                tokenization_data,
            } => Self {
                billing: *billing,
                psp_tokenization,
                network_tokenization,
                tokenization_data,
                associated_payment_methods: None,
                agentic_enrollment: None,
            },
            PaymentMethodsSessionUpdateEnum::UpdateAssociatedPaymentMethods {
                associated_payment_methods,
            } => Self {
                billing: None,
                psp_tokenization: None,
                network_tokenization: None,
                tokenization_data: None,
                associated_payment_methods,
                agentic_enrollment: None,
            },
            PaymentMethodsSessionUpdateEnum::UpdateAgenticEnrollment { agentic_enrollment } => {
                Self {
                    billing: None,
                    psp_tokenization: None,
                    network_tokenization: None,
                    tokenization_data: None,
                    associated_payment_methods: None,
                    agentic_enrollment: Some(*agentic_enrollment),
                }
            }
        }
    }
}

#[cfg(feature = "v2")]
#[router_derive::apply_changeset(target = PaymentMethodSession)]
pub struct PaymentMethodsSessionUpdateInternal {
    pub billing: Option<Encryptable<Address>>,
    pub psp_tokenization: Option<common_types::payment_methods::PspTokenization>,
    pub network_tokenization: Option<common_types::payment_methods::NetworkTokenization>,
    pub tokenization_data: Option<pii::SecretSerdeValue>,
    pub associated_payment_methods:
        Option<Vec<common_types::payment_methods::AssociatedPaymentMethods>>,
    pub agentic_enrollment: Option<common_types::agentic_payments::AgenticEnrollmentSession>,
}

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
pub struct ConnectorCustomerDetails {
    pub connector_customer_id: String,
    pub merchant_connector_id: id_type::MerchantConnectorAccountId,
}

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
pub struct PaymentMethodCustomerMigrate {
    pub customer: customers::CustomerRequest,
    pub connector_customer_details: Option<Vec<ConnectorCustomerDetails>>,
}

#[cfg(feature = "v1")]
impl
    TryFrom<(
        payment_methods::PaymentMethodRecord,
        id_type::MerchantId,
        Option<&Vec<id_type::MerchantConnectorAccountId>>,
    )> for PaymentMethodCustomerMigrate
{
    type Error = error_stack::Report<ValidationError>;
    fn try_from(
        value: (
            payment_methods::PaymentMethodRecord,
            id_type::MerchantId,
            // merchant_connector_id(s) supplied at the form level (not as CSV columns)
            Option<&Vec<id_type::MerchantConnectorAccountId>>,
        ),
    ) -> Result<Self, Self::Error> {
        let (record, merchant_id, fallback_merchant_connector_ids) = value;
        let connector_customer_details = record
            .connector_customer_id
            .as_ref()
            .and_then(|connector_customer_id| {
                // Handle single merchant_connector_id
                record
                    .merchant_connector_id
                    .as_ref()
                    .map(|merchant_connector_id| {
                        Ok(vec![ConnectorCustomerDetails {
                            connector_customer_id: connector_customer_id.clone(),
                            merchant_connector_id: merchant_connector_id.clone(),
                        }])
                    })
                    // Handle comma-separated merchant_connector_ids
                    .or_else(|| {
                        record
                            .merchant_connector_ids
                            .as_ref()
                            .map(|merchant_connector_ids_str| {
                                merchant_connector_ids_str
                                    .split(',')
                                    .map(|id| id.trim())
                                    .filter(|id| !id.is_empty())
                                    .map(|merchant_connector_id| {
                                        id_type::MerchantConnectorAccountId::wrap(
                                            merchant_connector_id.to_string(),
                                        )
                                        .map_err(|_| {
                                            error_stack::report!(ValidationError::InvalidValue {
                                                message: format!(
                                                    "Invalid merchant_connector_account_id: {merchant_connector_id}"
                                                ),
                                            })
                                        })
                                        .map(
                                            |merchant_connector_id| ConnectorCustomerDetails {
                                                connector_customer_id: connector_customer_id
                                                    .clone(),
                                                merchant_connector_id,
                                            },
                                        )
                                    })
                                    .collect::<Result<Vec<_>, _>>()
                            })
                    })
                    // Fall back to the form-level merchant_connector_id(s) when the CSV row
                    // has no merchant_connector_id(s) column
                    .or_else(|| {
                        fallback_merchant_connector_ids.map(|merchant_connector_ids| {
                            Ok(merchant_connector_ids
                                .iter()
                                .map(|merchant_connector_id| ConnectorCustomerDetails {
                                    connector_customer_id: connector_customer_id.clone(),
                                    merchant_connector_id: merchant_connector_id.clone(),
                                })
                                .collect::<Vec<_>>())
                        })
                    })
            })
            .transpose()?;

        Ok(Self {
            customer: customers::CustomerRequest {
                customer_id: Some(record.customer_id),
                merchant_id,
                name: record.name,
                email: record.email,
                phone: record.phone,
                description: None,
                phone_country_code: record.phone_country_code,
                address: Some(payments::AddressDetails {
                    city: record.billing_address_city,
                    country: record.billing_address_country,
                    line1: record.billing_address_line1,
                    line2: record.billing_address_line2,
                    state: record.billing_address_state,
                    line3: record.billing_address_line3,
                    zip: record.billing_address_zip,
                    first_name: record.billing_address_first_name,
                    last_name: record.billing_address_last_name,
                    origin_zip: None,
                }),
                metadata: None,
                tax_registration_id: None,
                document_details: None,
            },
            connector_customer_details,
        })
    }
}

#[cfg(feature = "v1")]
impl
    ForeignTryFrom<(
        &[payment_methods::PaymentMethodRecord],
        id_type::MerchantId,
        Option<&Vec<id_type::MerchantConnectorAccountId>>,
    )> for Vec<PaymentMethodCustomerMigrate>
{
    type Error = error_stack::Report<ValidationError>;

    fn foreign_try_from(
        // merchant_connector_ids: form-level connector account id(s), forwarded to each row
        (records, merchant_id, merchant_connector_ids): (
            &[payment_methods::PaymentMethodRecord],
            id_type::MerchantId,
            Option<&Vec<id_type::MerchantConnectorAccountId>>,
        ),
    ) -> Result<Self, Self::Error> {
        let (customers_migration, migration_errors): (Self, Vec<_>) = records
            .iter()
            .map(|record| {
                PaymentMethodCustomerMigrate::try_from((
                    record.clone(),
                    merchant_id.clone(),
                    merchant_connector_ids,
                ))
            })
            .fold((Self::new(), Vec::new()), |mut acc, result| {
                match result {
                    Ok(customer) => acc.0.push(customer),
                    Err(e) => acc.1.push(e.to_string()),
                }
                acc
            });

        migration_errors
            .is_empty()
            .then_some(customers_migration)
            .ok_or_else(|| {
                error_stack::report!(ValidationError::InvalidValue {
                    message: migration_errors.join(", "),
                })
            })
    }
}

#[cfg(feature = "v1")]
#[derive(Clone, Debug, Default)]
pub enum PaymentMethodVaultSourceDetails {
    ExternalVault {
        external_vault_source: id_type::MerchantConnectorAccountId,
    },
    #[default]
    InternalVault,
}

#[cfg(feature = "v1")]
impl
    TryFrom<(
        Option<storage_enums::VaultType>,
        Option<id_type::MerchantConnectorAccountId>,
    )> for PaymentMethodVaultSourceDetails
{
    type Error = error_stack::Report<ValidationError>;
    fn try_from(
        value: (
            Option<storage_enums::VaultType>,
            Option<id_type::MerchantConnectorAccountId>,
        ),
    ) -> Result<Self, Self::Error> {
        match value {
            (Some(storage_enums::VaultType::External), Some(external_vault_source)) => {
                Ok(Self::ExternalVault {
                    external_vault_source,
                })
            }
            (Some(storage_enums::VaultType::External), None) => {
                Err(ValidationError::MissingRequiredField {
                    field_name: "external vault mca id".into(),
                }
                .into())
            }
            (Some(storage_enums::VaultType::Internal), _) | (None, _) => Ok(Self::InternalVault), // defaulting to internal vault if vault type is none
        }
    }
}
#[cfg(feature = "v1")]
impl From<PaymentMethodVaultSourceDetails>
    for (
        Option<storage_enums::VaultType>,
        Option<id_type::MerchantConnectorAccountId>,
    )
{
    fn from(value: PaymentMethodVaultSourceDetails) -> Self {
        match value {
            PaymentMethodVaultSourceDetails::ExternalVault {
                external_vault_source,
            } => (
                Some(storage_enums::VaultType::External),
                Some(external_vault_source),
            ),
            PaymentMethodVaultSourceDetails::InternalVault => {
                (Some(storage_enums::VaultType::Internal), None)
            }
        }
    }
}

/// This struct stores information to generate the key to identify
/// a unique payment method balance entry in the HashMap stored in Redis
#[cfg(feature = "v2")]
#[derive(Eq, Hash, PartialEq, Clone, Debug)]
pub struct PaymentMethodBalanceKey {
    pub payment_method_type: common_enums::PaymentMethod,
    pub payment_method_subtype: common_enums::PaymentMethodType,
    pub payment_method_key: String,
}

#[cfg(feature = "v2")]
impl PaymentMethodBalanceKey {
    pub fn get_redis_key(&self) -> String {
        format!(
            "{}_{}_{}",
            self.payment_method_type, self.payment_method_subtype, self.payment_method_key
        )
    }
}

/// This struct stores the balance and currency information for a specific
/// payment method to be stored in the HashMap in Redis
#[cfg(feature = "v2")]
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct PaymentMethodBalance {
    pub balance: common_utils::types::MinorUnit,
    pub currency: common_enums::Currency,
}

#[cfg(feature = "v2")]
pub struct PaymentMethodBalanceData<'a> {
    pub pm_balance_data: HashMap<PaymentMethodBalanceKey, PaymentMethodBalance>,
    pub payment_intent_id: &'a id_type::GlobalPaymentId,
}

#[cfg(feature = "v2")]
impl<'a> PaymentMethodBalanceData<'a> {
    pub fn new(payment_intent_id: &'a id_type::GlobalPaymentId) -> Self {
        Self {
            pm_balance_data: HashMap::new(),
            payment_intent_id,
        }
    }

    pub fn get_pm_balance_redis_key(&self) -> String {
        format!("pm_balance_{}", self.payment_intent_id.get_string_repr())
    }

    pub fn is_empty(&self) -> bool {
        self.pm_balance_data.is_empty()
    }

    pub fn get_individual_pm_balance_key_value_pairs(&self) -> Vec<(String, PaymentMethodBalance)> {
        self.pm_balance_data
            .iter()
            .map(|(pm_balance_key, pm_balance_value)| {
                let key = pm_balance_key.get_redis_key();
                (key, pm_balance_value.to_owned())
            })
            .collect()
    }
}

#[cfg(feature = "v1")]
#[derive(Debug)]
pub struct PaymentMethodResponse {
    /// Unique identifier for a merchant
    pub merchant_id: id_type::MerchantId,

    /// The unique identifier of the customer.
    pub customer_id: Option<id_type::CustomerId>,

    /// The unique identifier of the Payment method
    pub payment_method_id: String,

    /// The type of payment method use for the payment.
    pub payment_method: Option<common_enums::PaymentMethod>,

    /// This is a sub-category of payment method.
    pub payment_method_type: Option<common_enums::PaymentMethodType>,

    /// Card details from card locker
    pub card: Option<payment_methods::CardDetailFromLocker>,

    /// Indicates whether the payment method supports recurring payments. Optional.
    pub recurring_enabled: Option<bool>,

    /// Indicates whether the payment method is eligible for installment payments (e.g., EMI, BNPL). Optional.
    pub installment_payment_enabled: Option<bool>,

    /// Type of payment experience enabled with the connector
    pub payment_experience: Option<Vec<common_enums::PaymentExperience>>,

    /// Metadata is useful for storing additional, structured information on an object.
    pub metadata: Option<pii::SecretSerdeValue>,

    /// A timestamp (ISO 8601 code) that determines when the payment method was created
    pub created: Option<PrimitiveDateTime>,

    /// Payment method details from locker
    #[cfg(feature = "payouts")]
    pub bank_transfer: Option<api_models::payouts::Bank>,

    pub last_used_at: Option<PrimitiveDateTime>,

    /// For Client based calls
    pub client_secret: Option<String>,

    pub locker_fingerprint_id: Option<String>,
}

/// Struct to hold Network Tokenization Data for a payment method. This struct contains optional fields for network token requestor reference ID, network token locker ID, and network token payment method data.
/// This struct is used to store the network tokenization data associated with a payment method in the database.
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
pub struct PaymentMethodNetworkTokenData {
    network_token_requestor_reference_id: Secret<String>,
    network_token_locker_id: Secret<String>,
    network_token_payment_method_data: crate::payment_method_data::PaymentMethodsData,
}

/// The domain type for Network Tokenization Data stored in payment methods table.
/// This structure allows for efficient retrieval of network tokenization data based on either merchant or profile context.
/// This struct contains two maps:
/// 1. `merchant_map`: A map where the key is the MerchantId and the value is the Network Tokenization Data specific to that merchant.
/// 2. `profile_map`: A map where the key is the ProfileId and the value is the Network Tokenization Data specific to that profile.
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
pub struct PaymentMethodNetworkTokenizationDataDomainType {
    pub merchant_map: Option<HashMap<id_type::MerchantId, PaymentMethodNetworkTokenData>>,
    pub profile_map: Option<HashMap<id_type::ProfileId, PaymentMethodNetworkTokenData>>,
}

#[cfg(feature = "v1")]
#[cfg(test)]
mod tests {
    use id_type::MerchantConnectorAccountId;

    use super::*;

    fn get_payment_method_with_mandate_data(mandate_data: Option<Value>) -> PaymentMethod {
        let payment_method = PaymentMethod {
            customer_id: Some(id_type::CustomerId::default()),
            merchant_id: id_type::MerchantId::default(),
            payment_method_id: String::from("abc"),
            accepted_currency: None,
            scheme: None,
            token: None,
            cardholder_name: None,
            issuer_name: None,
            issuer_country: None,
            payer_country: None,
            is_stored: None,
            swift_code: None,
            direct_debit_token: None,
            created_at: common_utils::date_time::now(),
            last_modified: common_utils::date_time::now(),
            payment_method: None,
            payment_method_type: None,
            payment_method_issuer: None,
            payment_method_issuer_code: None,
            metadata: None,
            payment_method_data: None,
            locker_id: None,
            last_used_at: common_utils::date_time::now(),
            connector_mandate_details: mandate_data,
            customer_acceptance: None,
            status: storage_enums::PaymentMethodStatus::Active,
            network_transaction_id: None,
            network_transaction_link_id: None,
            client_secret: None,
            payment_method_billing_address: None,
            updated_by: None,
            version: common_enums::ApiVersion::V1,
            network_token_requestor_reference_id: None,
            network_token_locker_id: None,
            network_token_payment_method_data: None,
            vault_source_details: Default::default(),
            created_by: None,
            last_modified_by: None,
            customer_details: None,
            locker_fingerprint_id: None,
            network_tokenization_data: None,
            storage_type: None,
            compatibility_updated_at: Some(common_utils::date_time::now()),
            connector_payment_method_details: None,
        };
        payment_method.clone()
    }

    #[test]
    fn test_get_common_mandate_reference_payments_only() {
        let connector_mandate_details = serde_json::json!({
            "mca_kGz30G8B95MxRwmeQqy6": {
                "mandate_metadata": null,
                "payment_method_type": null,
                "connector_mandate_id": "RcBww0a02c-R22w22w22wNJV-V14o20u24y18sTB18sB24y06g04eVZ04e20u14o",
                "connector_mandate_status": "active",
                "original_payment_authorized_amount": 51,
                "original_payment_authorized_currency": "USD",
                "connector_mandate_request_reference_id": "RowbU9ULN9H59bMhWk"
            }
        });

        let payment_method = get_payment_method_with_mandate_data(Some(connector_mandate_details));

        let result = payment_method.get_common_mandate_reference();

        assert!(result.is_ok());
        let common_mandate = result.unwrap();

        assert!(common_mandate.payments.is_some());
        assert!(common_mandate.payouts.is_none());

        let payments = common_mandate.payments.unwrap();
        let result_mca = MerchantConnectorAccountId::wrap("mca_kGz30G8B95MxRwmeQqy6".to_string());
        assert!(
            result_mca.is_ok(),
            "Expected Ok, but got Err: {result_mca:?}",
        );
        let mca = result_mca.unwrap();
        assert!(payments.0.contains_key(&mca));
    }

    #[test]
    fn test_get_common_mandate_reference_empty_details() {
        let payment_method = get_payment_method_with_mandate_data(None);
        let result = payment_method.get_common_mandate_reference();

        assert!(result.is_ok());
        let common_mandate = result.unwrap();

        assert!(common_mandate.payments.is_none());
        assert!(common_mandate.payouts.is_none());
    }

    #[test]
    fn test_get_common_mandate_reference_payouts_only() {
        let connector_mandate_details = serde_json::json!({
            "payouts": {
                "mca_DAHVXbXpbYSjnL7fQWEs": {
                    "transfer_method_id": "TRM-678ab3997b16cb7cd"
                }
            }
        });

        let payment_method = get_payment_method_with_mandate_data(Some(connector_mandate_details));

        let result = payment_method.get_common_mandate_reference();

        assert!(result.is_ok());
        let common_mandate = result.unwrap();

        assert!(common_mandate.payments.is_some());
        assert!(common_mandate.payouts.is_some());

        let payouts = common_mandate.payouts.unwrap();
        let result_mca = MerchantConnectorAccountId::wrap("mca_DAHVXbXpbYSjnL7fQWEs".to_string());
        assert!(
            result_mca.is_ok(),
            "Expected Ok, but got Err: {result_mca:?}",
        );
        let mca = result_mca.unwrap();
        assert!(payouts.0.contains_key(&mca));
    }

    #[test]
    fn test_get_common_mandate_reference_invalid_data() {
        let connector_mandate_details = serde_json::json!("invalid");
        let payment_method = get_payment_method_with_mandate_data(Some(connector_mandate_details));
        let result = payment_method.get_common_mandate_reference();
        assert!(result.is_err());
    }

    #[test]
    fn test_get_common_mandate_reference_with_payments_and_payouts_details() {
        let connector_mandate_details = serde_json::json!({
            "mca_kGz30G8B95MxRwmeQqy6": {
                "mandate_metadata": null,
                "payment_method_type": null,
                "connector_mandate_id": "RcBww0a02c-R22w22w22wNJV-V14o20u24y18sTB18sB24y06g04eVZ04e20u14o",
                "connector_mandate_status": "active",
                "original_payment_authorized_amount": 51,
                "original_payment_authorized_currency": "USD",
                "connector_mandate_request_reference_id": "RowbU9ULN9H59bMhWk"
            },
            "payouts": {
                "mca_DAHVXbXpbYSjnL7fQWEs": {
                    "transfer_method_id": "TRM-678ab3997b16cb7cd"
                }
            }
        });

        let payment_method = get_payment_method_with_mandate_data(Some(connector_mandate_details));

        let result = payment_method.get_common_mandate_reference();

        assert!(result.is_ok());
        let common_mandate = result.unwrap();

        assert!(common_mandate.payments.is_some());
        assert!(common_mandate.payouts.is_some());
    }
}
