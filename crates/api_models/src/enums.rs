use std::str::FromStr;

pub use common_enums::*;
pub use euclid::enums::RoutableConnectors;
use smithy::SmithyModel;
use utoipa::ToSchema;

pub use super::connector_enums::Connector;

#[derive(
    Clone,
    Copy,
    Debug,
    Eq,
    PartialEq,
    serde::Deserialize,
    serde::Serialize,
    strum::Display,
    strum::EnumString,
)]

/// The routing algorithm to be used to process the incoming request from merchant to outgoing payment processor or payment method. The default is 'Custom'
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum RoutingAlgorithm {
    RoundRobin,
    MaxConversion,
    MinCost,
    Custom,
}

#[cfg(feature = "payouts")]
#[derive(
    Clone,
    Copy,
    Debug,
    Eq,
    Hash,
    PartialEq,
    serde::Serialize,
    serde::Deserialize,
    strum::Display,
    strum::EnumString,
    ToSchema,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum PayoutConnectors {
    Adyen,
    Adyenplatform,
    Checkout,
    Cybersource,
    Deutschebank,
    Ebanx,
    Gigadat,
    GotymeSanlam,
    Loonio,
    Mifinity,
    Nomupay,
    Nuvei,
    Payone,
    Paypal,
    Paysafe,
    Stripe,
    Truelayer,
    Trustly,
    Wise,
    Worldpay,
    Worldpayxml,
    Envoy,
    Itaubank,
    Santander,
    Eron,
}

#[cfg(feature = "v2")]
/// Whether active attempt is to be set/unset/left alone
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, ToSchema)]
pub enum UpdateActiveAttempt {
    /// Request to set the active attempt id
    #[schema(value_type = Option<String>)]
    #[schema(title = "Set")]
    Set(common_utils::id_type::GlobalAttemptId),
    /// To unset the active attempt id
    #[schema(title = "Unset")]
    Unset,
    /// Leave the active attempt id as it is.
    #[schema(title = "No action")]
    NoAction,
}

/// Generic enum to handle updating or clearing a field
#[derive(Debug, ToSchema, Clone, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SetOrUnset<T> {
    /// Set the field to a specific value
    Set(T),
    /// Clear/unset the field
    Unset,
}

#[cfg(feature = "payouts")]
impl From<PayoutConnectors> for RoutableConnectors {
    fn from(value: PayoutConnectors) -> Self {
        match value {
            PayoutConnectors::Adyen => Self::Adyen,
            PayoutConnectors::Adyenplatform => Self::Adyenplatform,
            PayoutConnectors::Checkout => Self::Checkout,
            PayoutConnectors::Cybersource => Self::Cybersource,
            PayoutConnectors::Deutschebank => Self::Deutschebank,
            PayoutConnectors::Ebanx => Self::Ebanx,
            PayoutConnectors::Gigadat => Self::Gigadat,
            PayoutConnectors::GotymeSanlam => Self::GotymeSanlam,
            PayoutConnectors::Loonio => Self::Loonio,
            PayoutConnectors::Mifinity => Self::Mifinity,
            PayoutConnectors::Nomupay => Self::Nomupay,
            PayoutConnectors::Nuvei => Self::Nuvei,
            PayoutConnectors::Payone => Self::Payone,
            PayoutConnectors::Paypal => Self::Paypal,
            PayoutConnectors::Paysafe => Self::Paysafe,
            PayoutConnectors::Stripe => Self::Stripe,
            PayoutConnectors::Truelayer => Self::Truelayer,
            PayoutConnectors::Trustly => Self::Trustly,
            PayoutConnectors::Wise => Self::Wise,
            PayoutConnectors::Worldpay => Self::Worldpay,
            PayoutConnectors::Worldpayxml => Self::Worldpayxml,
            PayoutConnectors::Envoy => Self::Envoy,
            PayoutConnectors::Itaubank => Self::Itaubank,
            PayoutConnectors::Santander => Self::Santander,
            PayoutConnectors::Eron => Self::Eron,
        }
    }
}

#[cfg(feature = "payouts")]
impl From<PayoutConnectors> for Connector {
    fn from(value: PayoutConnectors) -> Self {
        match value {
            PayoutConnectors::Adyen => Self::Adyen,
            PayoutConnectors::Adyenplatform => Self::Adyenplatform,
            PayoutConnectors::Checkout => Self::Checkout,
            PayoutConnectors::Cybersource => Self::Cybersource,
            PayoutConnectors::Deutschebank => Self::Deutschebank,
            PayoutConnectors::Ebanx => Self::Ebanx,
            PayoutConnectors::Gigadat => Self::Gigadat,
            PayoutConnectors::GotymeSanlam => Self::GotymeSanlam,
            PayoutConnectors::Loonio => Self::Loonio,
            PayoutConnectors::Mifinity => Self::Mifinity,
            PayoutConnectors::Nomupay => Self::Nomupay,
            PayoutConnectors::Nuvei => Self::Nuvei,
            PayoutConnectors::Payone => Self::Payone,
            PayoutConnectors::Paypal => Self::Paypal,
            PayoutConnectors::Paysafe => Self::Paysafe,
            PayoutConnectors::Stripe => Self::Stripe,
            PayoutConnectors::Truelayer => Self::Truelayer,
            PayoutConnectors::Trustly => Self::Trustly,
            PayoutConnectors::Wise => Self::Wise,
            PayoutConnectors::Worldpay => Self::Worldpay,
            PayoutConnectors::Worldpayxml => Self::Worldpayxml,
            PayoutConnectors::Envoy => Self::Envoy,
            PayoutConnectors::Itaubank => Self::Itaubank,
            PayoutConnectors::Santander => Self::Santander,
            PayoutConnectors::Eron => Self::Eron,
        }
    }
}

#[cfg(feature = "payouts")]
impl TryFrom<Connector> for PayoutConnectors {
    type Error = String;
    fn try_from(value: Connector) -> Result<Self, Self::Error> {
        match value {
            Connector::Adyen => Ok(Self::Adyen),
            Connector::Adyenplatform => Ok(Self::Adyenplatform),
            Connector::Checkout => Ok(Self::Checkout),
            Connector::Cybersource => Ok(Self::Cybersource),
            Connector::Deutschebank => Ok(Self::Deutschebank),
            Connector::Ebanx => Ok(Self::Ebanx),
            Connector::Gigadat => Ok(Self::Gigadat),
            Connector::GotymeSanlam => Ok(Self::GotymeSanlam),
            Connector::Loonio => Ok(Self::Loonio),
            Connector::Mifinity => Ok(Self::Mifinity),
            Connector::Nuvei => Ok(Self::Nuvei),
            Connector::Nomupay => Ok(Self::Nomupay),
            Connector::Payone => Ok(Self::Payone),
            Connector::Paypal => Ok(Self::Paypal),
            Connector::Paysafe => Ok(Self::Paysafe),
            Connector::Stripe => Ok(Self::Stripe),
            Connector::Truelayer => Ok(Self::Truelayer),
            Connector::Trustly => Ok(Self::Trustly),
            Connector::Wise => Ok(Self::Wise),
            Connector::Worldpay => Ok(Self::Worldpay),
            Connector::Worldpayxml => Ok(Self::Worldpayxml),
            Connector::Envoy => Ok(Self::Envoy),
            Connector::Itaubank => Ok(Self::Itaubank),
            Connector::Santander => Ok(Self::Santander),
            Connector::Eron => Ok(Self::Eron),
            _ => Err(format!("Invalid payout connector {value}")),
        }
    }
}

#[cfg(feature = "frm")]
#[derive(
    Clone,
    Copy,
    Debug,
    Eq,
    Hash,
    PartialEq,
    serde::Serialize,
    serde::Deserialize,
    strum::Display,
    strum::EnumString,
    ToSchema,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum FrmConnectors {
    /// Signifyd Risk Manager. Official docs: https://docs.signifyd.com/
    Signifyd,
    Riskified,
    Cybersourcedecisionmanager,
    SanlamPayshield,
    /// nSure.ai. Executed via the Unified Connector Service, not in-process.
    /// Official docs: https://docs.nsure.ai/
    Nsure,
}

#[derive(
    Clone,
    Copy,
    Debug,
    Eq,
    Hash,
    PartialEq,
    serde::Serialize,
    serde::Deserialize,
    strum::Display,
    strum::EnumString,
    ToSchema,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum TaxConnectors {
    Taxjar,
}

#[derive(
    Clone,
    Copy,
    Debug,
    Eq,
    Hash,
    PartialEq,
    serde::Serialize,
    serde::Deserialize,
    strum::Display,
    strum::EnumString,
    ToSchema,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum SurchargeConnectors {
    Interpayments,
}

impl SurchargeConnectors {
    pub fn should_notify_connector(&self, primary_event: EventType) -> bool {
        match primary_event {
            EventType::PaymentSucceeded => {
                matches!(self, Self::Interpayments)
            }
            EventType::RefundSucceeded => {
                matches!(self, Self::Interpayments)
            }
            _ => false,
        }
    }
}

pub fn convert_surcharge_connector(connector_name: &str) -> Option<SurchargeConnectors> {
    SurchargeConnectors::from_str(connector_name).ok()
}

#[derive(Clone, Debug, serde::Serialize, strum::EnumString, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum BillingConnectors {
    Chargebee,
    Recurly,
    Stripebilling,
    Custombilling,
    #[cfg(feature = "dummy_connector")]
    DummyBillingConnector,
}

#[derive(
    Clone, Copy, Debug, serde::Serialize, serde::Deserialize, strum::EnumString, Eq, PartialEq,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum VaultConnectors {
    Vgs,
    HyperswitchVault,
    Tokenex,
}

impl From<VaultConnectors> for Connector {
    fn from(value: VaultConnectors) -> Self {
        match value {
            VaultConnectors::Vgs => Self::Vgs,
            VaultConnectors::HyperswitchVault => Self::HyperswitchVault,
            VaultConnectors::Tokenex => Self::Tokenex,
        }
    }
}

impl TryFrom<String> for VaultConnectors {
    type Error = String;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        use std::str::FromStr;
        Self::from_str(&value).map_err(|_| format!("'{value}' is not a valid vault connector name"))
    }
}

impl VaultConnectors {
    /// Parse a `VaultConnectors` from a connector name string, going through
    /// the `Connector` enum to validate it is a known connector first.
    pub fn from_connector_name(connector_name: &str) -> Result<Self, String> {
        use std::str::FromStr;
        let connector_enum = Connector::from_str(connector_name)
            .map_err(|_| format!("Failed to parse connector name to enum: {connector_name}"))?;
        Self::try_from(connector_enum)
    }
}

impl TryFrom<Connector> for VaultConnectors {
    type Error = String;
    fn try_from(value: Connector) -> Result<Self, Self::Error> {
        match value {
            Connector::Vgs => Ok(Self::Vgs),
            Connector::HyperswitchVault => Ok(Self::HyperswitchVault),
            Connector::Tokenex => Ok(Self::Tokenex),
            _ => Err(format!("Connector {value} is not a valid vault connector")),
        }
    }
}

#[derive(
    Clone, Debug, serde::Deserialize, serde::Serialize, strum::Display, strum::EnumString, ToSchema,
)]
#[strum(serialize_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum FrmAction {
    CancelTxn,
    AutoRefund,
    ManualReview,
}

#[derive(
    Clone, Debug, serde::Deserialize, serde::Serialize, strum::Display, strum::EnumString, ToSchema,
)]
#[strum(serialize_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum FrmPreferredFlowTypes {
    Pre,
    Post,
}
#[derive(Debug, Eq, PartialEq, Clone, serde::Serialize, serde::Deserialize)]
pub struct UnresolvedResponseReason {
    pub code: String,
    /// A message to merchant to give hint on next action he/she should do to resolve
    pub message: String,
}

/// Possible field type of required fields in payment_method_data
#[derive(
    Clone,
    Debug,
    Eq,
    serde::Deserialize,
    serde::Serialize,
    strum::Display,
    strum::EnumString,
    ToSchema,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum FieldType {
    #[schema(title = "User card number")]
    UserCardNumber,
    #[schema(title = "User gift card number")]
    UserGiftCardNumber,
    #[schema(title = "User card expiry month")]
    UserCardExpiryMonth,
    #[schema(title = "User card expiry year")]
    UserCardExpiryYear,
    #[schema(title = "User card CVC")]
    UserCardCvc,
    #[schema(title = "User gift card pin")]
    UserGiftCardPin,
    #[schema(title = "User card network")]
    UserCardNetwork,
    #[schema(title = "User full name")]
    UserFullName,
    #[schema(title = "User email address")]
    UserEmailAddress,
    #[schema(title = "User phone number")]
    UserPhoneNumber,
    #[schema(title = "User phone number country code")]
    UserPhoneNumberCountryCode, //phone number's country code
    #[schema(title = "User country")]
    UserCountry { options: Vec<String> }, //for country inside payment method data ex- bank redirect
    #[schema(title = "User currency")]
    UserCurrency { options: Vec<String> },
    #[schema(title = "User crypto currency network")]
    UserCryptoCurrencyNetwork, //for crypto network associated with the cryptopcurrency
    #[schema(title = "User billing name")]
    UserBillingName,
    #[schema(title = "User address line 1")]
    UserAddressLine1,
    #[schema(title = "User address line 2")]
    UserAddressLine2,
    #[schema(title = "User address city")]
    UserAddressCity,
    #[schema(title = "User address pincode")]
    UserAddressPincode,
    #[schema(title = "User address state")]
    UserAddressState,
    #[schema(title = "User address country")]
    UserAddressCountry { options: Vec<String> },
    #[schema(title = "User shipping name")]
    UserShippingName,
    #[schema(title = "User shipping address line 1")]
    UserShippingAddressLine1,
    #[schema(title = "User shipping address line 2")]
    UserShippingAddressLine2,
    #[schema(title = "User shipping address city")]
    UserShippingAddressCity,
    #[schema(title = "User shipping address pincode")]
    UserShippingAddressPincode,
    #[schema(title = "User shipping address state")]
    UserShippingAddressState,
    #[schema(title = "User shipping address country")]
    UserShippingAddressCountry { options: Vec<String> },
    #[schema(title = "User document type")]
    UserDocumentType { options: Vec<String> },
    #[schema(title = "User social security number")]
    UserSocialSecurityNumber,
    #[schema(title = "User BLIK code")]
    UserBlikCode,
    #[schema(title = "User bank")]
    UserBank,
    #[schema(title = "User bank options")]
    UserBankOptions { options: Vec<String> },
    #[schema(title = "User bank account number")]
    UserBankAccountNumber,
    #[schema(title = "User source bank account ID")]
    UserSourceBankAccountId,
    #[schema(title = "User destination bank account ID")]
    UserDestinationBankAccountId,
    #[schema(title = "Text")]
    Text,
    #[schema(title = "Drop down")]
    DropDown { options: Vec<String> },
    #[schema(title = "User date of birth")]
    UserDateOfBirth,
    #[schema(title = "User VPA ID")]
    UserVpaId,
    #[schema(title = "Language preference")]
    LanguagePreference { options: Vec<String> },
    #[schema(title = "User Pix key")]
    UserPixKey,
    #[schema(title = "User CPF")]
    UserCpf,
    #[schema(title = "User CNPJ")]
    UserCnpj,
    #[schema(title = "User IBAN")]
    UserIban,
    #[schema(title = "User BSB number")]
    UserBsbNumber,
    #[schema(title = "User bank sort code")]
    UserBankSortCode,
    #[schema(title = "User bank routing number")]
    UserBankRoutingNumber,
    #[schema(title = "User bank type")]
    UserBankType { options: Vec<String> },
    #[schema(title = "User bank account holder name")]
    UserBankAccountHolderName,
    #[schema(title = "User MSISDN")]
    UserMsisdn,
    #[schema(title = "User client identifier")]
    UserClientIdentifier,
    #[schema(title = "Order details product name")]
    OrderDetailsProductName,
    #[schema(title = "User branch code")]
    UserBranchCode,
    #[schema(title = "User bank identifier")]
    UserBankIdentifier,
    #[schema(title = "User Pix account number")]
    UserPixAccountNumber,
}

impl FieldType {
    pub fn get_billing_variants() -> Vec<Self> {
        vec![
            Self::UserBillingName,
            Self::UserAddressLine1,
            Self::UserAddressLine2,
            Self::UserAddressCity,
            Self::UserAddressPincode,
            Self::UserAddressState,
            Self::UserAddressCountry { options: vec![] },
        ]
    }

    pub fn get_shipping_variants() -> Vec<Self> {
        vec![
            Self::UserShippingName,
            Self::UserShippingAddressLine1,
            Self::UserShippingAddressLine2,
            Self::UserShippingAddressCity,
            Self::UserShippingAddressPincode,
            Self::UserShippingAddressState,
            Self::UserShippingAddressCountry { options: vec![] },
        ]
    }
}

/// This implementatiobn is to ignore the inner value of UserAddressCountry enum while comparing
impl PartialEq for FieldType {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::UserCardNumber, Self::UserCardNumber) => true,
            (Self::UserCardExpiryMonth, Self::UserCardExpiryMonth) => true,
            (Self::UserCardExpiryYear, Self::UserCardExpiryYear) => true,
            (Self::UserCardCvc, Self::UserCardCvc) => true,
            (Self::UserFullName, Self::UserFullName) => true,
            (Self::UserEmailAddress, Self::UserEmailAddress) => true,
            (Self::UserPhoneNumber, Self::UserPhoneNumber) => true,
            (Self::UserPhoneNumberCountryCode, Self::UserPhoneNumberCountryCode) => true,
            (
                Self::UserCountry {
                    options: options_self,
                },
                Self::UserCountry {
                    options: options_other,
                },
            ) => options_self.eq(options_other),
            (
                Self::UserCurrency {
                    options: options_self,
                },
                Self::UserCurrency {
                    options: options_other,
                },
            ) => options_self.eq(options_other),
            (Self::UserCryptoCurrencyNetwork, Self::UserCryptoCurrencyNetwork) => true,
            (Self::UserBillingName, Self::UserBillingName) => true,
            (Self::UserAddressLine1, Self::UserAddressLine1) => true,
            (Self::UserAddressLine2, Self::UserAddressLine2) => true,
            (Self::UserAddressCity, Self::UserAddressCity) => true,
            (Self::UserAddressPincode, Self::UserAddressPincode) => true,
            (Self::UserAddressState, Self::UserAddressState) => true,
            (Self::UserAddressCountry { .. }, Self::UserAddressCountry { .. }) => true,
            (Self::UserShippingName, Self::UserShippingName) => true,
            (Self::UserShippingAddressLine1, Self::UserShippingAddressLine1) => true,
            (Self::UserShippingAddressLine2, Self::UserShippingAddressLine2) => true,
            (Self::UserShippingAddressCity, Self::UserShippingAddressCity) => true,
            (Self::UserShippingAddressPincode, Self::UserShippingAddressPincode) => true,
            (Self::UserShippingAddressState, Self::UserShippingAddressState) => true,
            (Self::UserShippingAddressCountry { .. }, Self::UserShippingAddressCountry { .. }) => {
                true
            }
            (Self::UserBlikCode, Self::UserBlikCode) => true,
            (Self::UserBank, Self::UserBank) => true,
            (Self::Text, Self::Text) => true,
            (
                Self::DropDown {
                    options: options_self,
                },
                Self::DropDown {
                    options: options_other,
                },
            ) => options_self.eq(options_other),
            (Self::UserDateOfBirth, Self::UserDateOfBirth) => true,
            (Self::UserVpaId, Self::UserVpaId) => true,
            (Self::UserPixKey, Self::UserPixKey) => true,
            (Self::UserCpf, Self::UserCpf) => true,
            (Self::UserCnpj, Self::UserCnpj) => true,
            (Self::LanguagePreference { .. }, Self::LanguagePreference { .. }) => true,
            (Self::UserMsisdn, Self::UserMsisdn) => true,
            (Self::UserClientIdentifier, Self::UserClientIdentifier) => true,
            (Self::OrderDetailsProductName, Self::OrderDetailsProductName) => true,
            _unused => false,
        }
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_partialeq_for_field_type() {
        let user_address_country_is_us = FieldType::UserAddressCountry {
            options: vec!["US".to_string()],
        };

        let user_address_country_is_all = FieldType::UserAddressCountry {
            options: vec!["ALL".to_string()],
        };

        assert!(user_address_country_is_us.eq(&user_address_country_is_all))
    }
}

/// How to retry the payment: `requeue`, or `manual_retry`. For `manual_retry`, configure retries on the profile instead.
#[derive(
    Debug,
    serde::Deserialize,
    serde::Serialize,
    strum::Display,
    strum::EnumString,
    Clone,
    PartialEq,
    Eq,
    ToSchema,
    SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum RetryAction {
    /// Manual retry through the request. This is being deprecated: configure retries on the profile instead.
    ManualRetry,
    /// Denotes that the payment is requeued
    Requeue,
}

#[derive(
    Clone,
    Copy,
    Debug,
    Eq,
    PartialEq,
    serde::Serialize,
    serde::Deserialize,
    strum::Display,
    strum::EnumString,
    ToSchema,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum PmAuthConnectors {
    Plaid,
}

pub fn convert_pm_auth_connector(connector_name: &str) -> Option<PmAuthConnectors> {
    PmAuthConnectors::from_str(connector_name).ok()
}

pub fn convert_authentication_connector(connector_name: &str) -> Option<AuthenticationConnectors> {
    AuthenticationConnectors::from_str(connector_name).ok()
}

pub fn convert_tax_connector(connector_name: &str) -> Option<TaxConnectors> {
    TaxConnectors::from_str(connector_name).ok()
}

pub fn convert_billing_connector(connector_name: &str) -> Option<BillingConnectors> {
    BillingConnectors::from_str(connector_name).ok()
}
#[cfg(feature = "frm")]
pub fn convert_frm_connector(connector_name: &str) -> Option<FrmConnectors> {
    FrmConnectors::from_str(connector_name).ok()
}

pub fn convert_vault_connector(connector_name: &str) -> Option<VaultConnectors> {
    VaultConnectors::from_str(connector_name).ok()
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Ord, PartialOrd, serde::Serialize, Hash)]
pub enum ReconPermissionScope {
    #[serde(rename = "R")]
    Read = 0,
    #[serde(rename = "RW")]
    Write = 1,
}

impl From<PermissionScope> for ReconPermissionScope {
    fn from(scope: PermissionScope) -> Self {
        match scope {
            PermissionScope::Read => Self::Read,
            PermissionScope::Write => Self::Write,
        }
    }
}

#[cfg(feature = "v2")]
#[derive(
    Clone,
    Copy,
    Debug,
    Eq,
    Hash,
    PartialEq,
    ToSchema,
    serde::Deserialize,
    serde::Serialize,
    strum::Display,
    strum::EnumIter,
    strum::EnumString,
)]
#[serde(rename_all = "UPPERCASE")]
#[strum(serialize_all = "UPPERCASE")]
pub enum TokenStatus {
    /// Indicates that the token is active and can be used for payments
    Active,
    /// Indicates that the token is inactive and can't be used for payments
    Inactive,
    /// Indicates that the token is suspended from network's end for some reason and can't be used for payments until it is re-activated
    Suspended,
    /// Indicates that the token is expired and can't be used for payments
    Expired,
    /// Indicates that the token is deleted and further can't be used for payments
    Deleted,
}

/// Enum representing the allowed intent statuses for manual status update
/// Only Succeeded and Failed are valid transitions from Review state
#[derive(
    Debug, serde::Serialize, serde::Deserialize, Clone, Copy, PartialEq, Eq, Hash, ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ManualUpdateIntentStatus {
    /// Transition the payment to succeeded state
    Succeeded,
    /// Transition the payment to failed state
    Failed,
    /// Transition the payment to partially captured state
    PartiallyCaptured,
    /// Transition the payment to requires capture state
    RequiresCapture,
    /// Transition the payment to partially authorized, requires capture state
    PartiallyAuthorizedAndRequiresCapture,
    /// Transition the payment to partially captured and still capturable state
    PartiallyCapturedAndCapturable,
}

impl ManualUpdateIntentStatus {
    /// Convert ManualUpdateIntentStatus to the corresponding IntentStatus.
    /// Goes via `to_attempt_status()` and the existing `AttemptStatus -> IntentStatus`
    /// conversion, rather than hand-maintaining a second, independent mapping that could
    /// drift out of sync with it.
    pub fn to_intent_status(self) -> IntentStatus {
        self.to_attempt_status().into()
    }

    /// Convert ManualUpdateIntentStatus to the corresponding AttemptStatus
    pub fn to_attempt_status(self) -> AttemptStatus {
        match self {
            Self::Succeeded => AttemptStatus::Charged,
            Self::Failed => AttemptStatus::Failure,
            Self::PartiallyCaptured => AttemptStatus::PartialCharged,
            Self::RequiresCapture => AttemptStatus::Authorized,
            Self::PartiallyAuthorizedAndRequiresCapture => AttemptStatus::PartiallyAuthorized,
            Self::PartiallyCapturedAndCapturable => AttemptStatus::PartialChargedAndChargeable,
        }
    }
}

/// How an agentic instruction lets the agent pay. It applies to every agentic mandate of the instruction
#[derive(
    Clone,
    Copy,
    Debug,
    Eq,
    Hash,
    PartialEq,
    serde::Deserialize,
    serde::Serialize,
    strum::Display,
    strum::EnumString,
    ToSchema,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum AgenticPurchaseType {
    /// The customer approves each purchase, its amount and store, up front
    Hitl,
}

/// Where an agentic instruction stands in the session the customer approves it in
#[derive(
    Clone,
    Copy,
    Debug,
    Eq,
    Hash,
    PartialEq,
    serde::Deserialize,
    serde::Serialize,
    strum::Display,
    strum::EnumString,
    ToSchema,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum AgenticInstructionSessionStatus {
    /// The customer approved the instruction, so its agentic mandates can be paid
    Approved,
    /// The instruction was cancelled, so none of its agentic mandates can be paid
    Revoked,
    /// The customer hasn't finished on the approval page yet
    RequiresCustomerAction,
    /// The customer closed the approval page without approving
    Closed,
    /// The approval page ended before the customer approved
    Expired,
    /// The approval didn't go through; `error_message` says why
    Failed,
}
