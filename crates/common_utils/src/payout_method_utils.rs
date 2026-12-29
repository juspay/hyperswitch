//! This module has common utilities for payout method data in HyperSwitch

#[cfg(feature = "diesel")]
use diesel::{sql_types::Jsonb, AsExpression, FromSqlRow};
use hyperswitch_masking::Secret;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::new_type::{
    MaskedBankAccount, MaskedBic, MaskedEmail, MaskedIban, MaskedPhoneNumber, MaskedPspToken,
    MaskedRoutingNumber, MaskedSortCode, MaskedValue,
};

/// Masked payout method details for storing in db
#[derive(Eq, PartialEq, Clone, Debug, Deserialize, Serialize, ToSchema)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
pub enum AdditionalPayoutMethodData {
    /// Additional data for card payout method
    #[schema(title = "Card")]
    Card(Box<CardAdditionalData>),
    /// Additional data for bank payout method
    #[schema(title = "Bank")]
    Bank(Box<BankAdditionalData>),
    /// Additional data for wallet payout method
    #[schema(title = "Wallet")]
    Wallet(Box<WalletAdditionalData>),
    /// Additional data for Bank Redirect payout method
    #[schema(title = "Bank redirect")]
    BankRedirect(Box<BankRedirectAdditionalData>),
    /// Additional data for Passthrough payout method
    #[schema(title = "Passthrough")]
    Passthrough(Box<PassthroughAdditionalData>),
    /// Additional data for gift card payout method
    GiftCard(Box<GiftCardAdditionalData>),
}

#[cfg(feature = "diesel")]
crate::impl_to_sql_from_sql_json!(AdditionalPayoutMethodData);

/// Masked payout method details for card payout method
#[derive(Eq, PartialEq, Clone, Debug, Serialize, Deserialize, ToSchema)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
pub struct CardAdditionalData {
    /// Issuer of the card
    pub card_issuer: Option<String>,

    /// Card network of the card
    #[schema(value_type = Option<CardNetwork>)]
    pub card_network: Option<common_enums::CardNetwork>,

    /// Card type, can be either `credit` or `debit`
    pub card_type: Option<String>,

    /// Card issuing country
    pub card_issuing_country: Option<String>,

    /// Code for Card issuing bank
    pub bank_code: Option<String>,

    /// Last 4 digits of the card number
    pub last4: Option<String>,

    /// The ISIN of the card
    pub card_isin: Option<String>,

    /// Extended bin of card, contains the first 8 digits of card number
    pub card_extended_bin: Option<String>,

    /// Card expiry month
    #[schema(value_type = String, example = "01")]
    pub card_exp_month: Option<Secret<String>>,

    /// Card expiry year
    #[schema(value_type = String, example = "2030")]
    pub card_exp_year: Option<Secret<String>>,

    /// Card holder name
    #[schema(value_type = String, example = "John Doe")]
    pub card_holder_name: Option<Secret<String>>,
}

/// Masked payout method details for bank payout method
#[derive(Eq, PartialEq, Clone, Debug, Deserialize, Serialize, ToSchema)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[serde(untagged)]
pub enum BankAdditionalData {
    /// Additional data for ach bank transfer payout method
    Ach(Box<AchBankTransferAdditionalData>),
    /// Additional data for bacs bank transfer payout method
    Bacs(Box<BacsBankTransferAdditionalData>),
    /// Additional data for Trustly bank transfer payout method
    Trustly(Box<TrustlyBankTransferAdditionalData>),
    /// Additional data for sepa bank transfer payout method
    Sepa(Box<SepaBankTransferAdditionalData>),
    /// Additional data for PayShap bank transfer payout method
    Payshap(Box<PayshapBankTransferAdditionalData>),
    /// Additional data for PayShap proxy bank transfer payout method
    PayshapProxy(Box<PayshapProxyBankTransferAdditionalData>),
    /// Additional data for pix bank transfer payout method
    #[schema(value_type = PayoutPixBankTransferAdditionalData)]
    Pix(Box<PixBankTransferAdditionalData>),
    /// Additional data for open banking payout method
    OpenBanking(Box<OpenBankingAdditionalData>),
    /// Additional data for TED bank transfer payout method
    Ted(Box<TedBankTransferAdditionalData>),
    /// Additional data for Chile TES bank transfer.
    Tes(Box<TesBankTransferAdditionalData>),
}

#[cfg(feature = "diesel")]
crate::impl_to_sql_from_sql_json!(BankAdditionalData);

/// Masked payout method details for ach bank transfer payout method
#[derive(Eq, PartialEq, Clone, Debug, Deserialize, Serialize, ToSchema)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[schema(title = "ACH")]
pub struct AchBankTransferAdditionalData {
    /// Partially masked account number for ach bank debit payment
    #[schema(value_type = String, example = "0001****3456")]
    pub bank_account_number: MaskedBankAccount,

    /// Partially masked routing number for ach bank debit payment
    #[schema(value_type = String, example = "110***000")]
    pub bank_routing_number: MaskedRoutingNumber,

    /// Name of the bank
    #[schema(value_type = Option<BankNames>, example = "Deutsche Bank")]
    pub bank_name: Option<String>,

    /// Bank country code
    #[schema(value_type = Option<CountryAlpha2>, example = "US")]
    pub bank_country_code: Option<common_enums::CountryAlpha2>,

    /// Bank city
    #[schema(value_type = Option<String>, example = "California")]
    pub bank_city: Option<String>,

    /// Account holder name
    #[schema(value_type = Option<String>, example = "John Doe")]
    pub account_holder_name: Option<Secret<String>>,
}

/// Masked payout method details for bacs bank transfer payout method
#[derive(Eq, PartialEq, Clone, Debug, Deserialize, Serialize, ToSchema)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[schema(title = "BACS")]
pub struct BacsBankTransferAdditionalData {
    /// Partially masked sort code for Bacs payment method
    #[schema(value_type = String, example = "108800")]
    pub bank_sort_code: MaskedSortCode,

    /// The bank account number, partly masked.
    #[schema(value_type = String, example = "0001****3456")]
    pub bank_account_number: MaskedBankAccount,

    /// Bank name
    #[schema(value_type = Option<String>, example = "Deutsche Bank")]
    pub bank_name: Option<String>,

    /// Bank country code
    #[schema(value_type = Option<CountryAlpha2>, example = "US")]
    pub bank_country_code: Option<common_enums::CountryAlpha2>,

    /// Bank city
    #[schema(value_type = Option<String>, example = "California")]
    pub bank_city: Option<String>,

    /// Account holder name
    #[schema(value_type = Option<String>, example = "John Doe")]
    pub account_holder_name: Option<Secret<String>>,
}

/// Masked payout method details for sepa bank transfer payout method
#[derive(Eq, PartialEq, Clone, Debug, Deserialize, Serialize, ToSchema)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[schema(title = "SEPA")]
pub struct SepaBankTransferAdditionalData {
    /// Partially masked international bank account number (iban) for SEPA
    #[schema(value_type = String, example = "DE8937******013000")]
    pub iban: MaskedIban,

    /// Bank name
    #[schema(value_type = Option<String>, example = "Deutsche Bank")]
    pub bank_name: Option<String>,

    /// Bank country code
    #[schema(value_type = Option<CountryAlpha2>, example = "US")]
    pub bank_country_code: Option<common_enums::CountryAlpha2>,

    /// Bank city
    #[schema(value_type = Option<String>, example = "California")]
    pub bank_city: Option<String>,

    /// [8 / 11 digits] Bank Identifier Code (bic) / Swift Code - used in many countries for identifying a bank and it's branches
    #[schema(value_type = Option<String>, example = "HSBCGB2LXXX")]
    pub bic: Option<MaskedBic>,

    /// Account holder name
    #[schema(value_type = Option<String>, example = "John Doe")]
    pub account_holder_name: Option<Secret<String>>,
}

/// Masked payout method details for pix bank transfer payout method
#[derive(Eq, PartialEq, Clone, Debug, Deserialize, Serialize, ToSchema)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[schema(as = PayoutPixBankTransferAdditionalData)]
pub struct PixBankTransferAdditionalData {
    /// Partially masked unique key for pix transfer
    #[schema(value_type = String, example = "a1f4102e ****** 6fa48899c1d1")]
    pub pix_key: Option<MaskedBankAccount>,

    /// Partially masked string formatted QR code for pix payout
    #[schema(value_type = String, example = "0002**************************************************I63041D3D")]
    pub emv: Option<MaskedBankAccount>,

    /// Partially masked CPF - CPF is a Brazilian tax identification number
    #[schema(value_type = Option<String>, example = "**** 124689")]
    pub tax_id: Option<MaskedBankAccount>,

    /// Bank account number is an unique identifier assigned by a bank to a customer.
    #[schema(value_type = String, example = "**** 23456")]
    pub bank_account_number: Option<MaskedBankAccount>,

    /// Bank name
    #[schema(value_type = Option<String>, example = "Deutsche Bank")]
    pub bank_name: Option<String>,

    /// Bank branch
    #[schema(value_type = Option<String>, example = "3707")]
    pub bank_branch: Option<String>,

    /// ISPB code is a unique identifier assigned by Brazilian Central Bank to identify the financial institution of the recipient's bank account in Pix transactions.
    #[schema(value_type = Option<String>, example = "60701190")]
    pub ispb: Option<String>,

    /// Account holder name
    #[schema(value_type = Option<String>, example = "John Doe")]
    pub account_holder_name: Option<Secret<String>>,

    /// 3-digit COMPE/FEBRABAN bank code used to identify the financial institution for routing PIX payouts.
    #[schema(value_type = Option<String>, example = "033")]
    pub bank_code: Option<String>,

    /// Bank account type for PIX payouts
    #[schema(value_type = Option<BankType>)]
    pub bank_account_type: Option<common_enums::BankType>,
}

/// Masked payout method details for PayShap bank transfer payout method
#[derive(Eq, PartialEq, Clone, Debug, Deserialize, Serialize, ToSchema)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[serde(deny_unknown_fields)]
#[schema(title = "PayShap")]
pub struct PayshapBankTransferAdditionalData {
    /// Bank account number is a unique identifier assigned by a bank to a customer.
    #[schema(value_type = String, example = "**** 67890")]
    pub bank_account_number: MaskedBankAccount,

    /// Bank account holder name.
    #[schema(value_type = Option<String>, example = "John Doe")]
    pub account_holder_name: Option<Secret<String>>,

    /// Bank name.
    #[schema(value_type = Option<BankNames>, example = "absa")]
    pub bank_name: Option<common_enums::BankNames>,
}

/// Masked payout method details for PayShap proxy bank transfer payout method
#[derive(Eq, PartialEq, Clone, Debug, Deserialize, Serialize, ToSchema)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[serde(deny_unknown_fields)]
#[schema(title = "PayShap proxy")]
pub struct PayshapProxyBankTransferAdditionalData {
    /// Cellphone proxy.
    #[schema(value_type = Option<String>, example = "******* 4567")]
    pub cellphone: Option<MaskedPhoneNumber>,

    /// Shap ID proxy.
    #[schema(value_type = Option<String>, example = "**** 3123")]
    pub shap_id: Option<MaskedBankAccount>,
}

/// Masked payout method details for TED bank transfer payout method
#[derive(Eq, PartialEq, Clone, Debug, Deserialize, Serialize, ToSchema)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[schema(title = "TED")]
pub struct TedBankTransferAdditionalData {
    /// Partially masked bank account number
    #[schema(value_type = Option<String>, example = "0001****3456")]
    pub bank_account_number: MaskedBankAccount,

    /// Bank name
    #[schema(value_type = Option<BankNames>)]
    pub bank_name: Option<common_enums::BankNames>,

    /// The bank code (COMPE code)
    #[schema(value_type = Option<String>, example = "033")]
    pub bank_code: Option<String>,

    /// An 8-digit routing code that uniquely identifies the specific bank, fintech, or payment institution
    #[schema(value_type = Option<String>, example = "90400888")]
    pub ispb: Option<String>,

    /// The branch code
    #[schema(value_type = Option<String>, example = "0001")]
    pub bank_branch: Option<String>,

    /// The bank account type
    #[schema(value_type = Option<BankType>)]
    pub bank_account_type: Option<common_enums::BankType>,

    /// Name of the account holder
    #[schema(value_type = Option<String>, example = "João Silva")]
    pub account_holder_name: Option<Secret<String>>,
}

/// Masked payout method details for TES bank transfer payout method
#[derive(Eq, PartialEq, Clone, Debug, Deserialize, Serialize, ToSchema)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
pub struct TesBankTransferAdditionalData {
    /// Partially masked bank account number
    #[schema(value_type = Option<String>, example = "0001****3456")]
    pub bank_account_number: MaskedBankAccount,

    /// The Chilean bank code
    #[schema(value_type = Option<String>, example = "001")]
    pub bank_code: Option<String>,

    /// The bank account type
    #[schema(value_type = Option<BankType>)]
    pub bank_account_type: Option<common_enums::BankType>,

    /// Name of the account holder
    #[schema(value_type = Option<String>, example = "Maria Gonzalez")]
    pub account_holder_name: Option<Secret<String>>,
}

/// Masked payout method details for Trustly bank transfer payout method
#[derive(Default, Eq, PartialEq, Clone, Debug, Deserialize, Serialize, ToSchema)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[schema(title = "Trustly")]
pub struct TrustlyBankTransferAdditionalData {
    /// International Bank Account Number (iban) - used in many countries for identifying a bank along with it's customer.
    #[schema(value_type = String, example = "token_12345")]
    pub iban: Option<Secret<String>>,
    /// country code of the customer's bank account.
    #[schema(value_type = CountryAlpha2, example = "US")]
    pub country_code: common_enums::CountryAlpha2,
    /// The account number, identifying the end-user's account in the bank.
    #[schema(value_type = String, example = "69706212")]
    pub account_number: Option<Secret<String>>,
    /// The bank number identifying the end-user's bank in the given clearing house.
    #[schema(value_type = String, example = "6112")]
    pub bank_number: Option<Secret<String>>,
}

/// Masked payout method details for wallet payout method
#[derive(Eq, PartialEq, Clone, Debug, Deserialize, Serialize, ToSchema)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[serde(untagged)]
pub enum WalletAdditionalData {
    /// Additional data for Apple pay decrypt wallet payout method
    ApplePayDecrypt(Box<ApplePayDecryptAdditionalData>),
    /// Additional data for Google pay decrypt wallet payout method
    GooglePayDecrypt(Box<GooglePayDecryptAdditionalData>),
    /// Additional data for MiFinity wallet payout method
    Mifinity(Box<MifinityAdditionalData>),
    /// Additional data for Skrill wallet payouts.
    Skrill(Box<SkrillAdditionalData>),
    /// Additional data for existing Skrill 1-Tap subscriptions.
    SkrillOneTap(Box<SkrillOneTapAdditionalData>),
    /// Additional data for Neteller wallet payouts.
    Neteller(Box<NetellerAdditionalData>),
    /// Additional data for paypal wallet payout method
    Paypal(Box<PaypalAdditionalData>),
    /// Additional data for venmo wallet payout method
    Venmo(Box<VenmoAdditionalData>),
}

/// Masked recipient identifier for Skrill payouts.
#[derive(Eq, PartialEq, Clone, Debug, Deserialize, Serialize, ToSchema)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
pub struct SkrillAdditionalData {
    /// Masked recipient identifier.
    #[schema(value_type = String)]
    pub skrill_email: MaskedEmail,
}

/// Masked recipient identifier for Neteller payouts.
#[derive(Eq, PartialEq, Clone, Debug, Deserialize, Serialize, ToSchema)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
pub struct NetellerAdditionalData {
    /// Masked recipient identifier.
    #[schema(value_type = String)]
    pub neteller_email: MaskedEmail,
}

/// Masked recipient identifier for SkrillOneTap payouts.
#[derive(Eq, PartialEq, Clone, Debug, Deserialize, Serialize, ToSchema)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
pub struct SkrillOneTapAdditionalData {
    /// Masked recipient identifier.
    #[schema(value_type = String)]
    pub consumer_id: MaskedValue,
}

/// Masked payout method details for a MiFinity wallet payout.
#[derive(Eq, PartialEq, Clone, Debug, Deserialize, Serialize, ToSchema)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[schema(title = "MiFinity")]
pub struct MifinityAdditionalData {
    /// Recipient email address or MiFinity account number.
    #[schema(value_type = String, example = "john.doe@example.com")]
    pub destination_account: MaskedValue,
}

/// Masked payout method details for paypal wallet payout method
#[derive(Eq, PartialEq, Clone, Debug, Deserialize, Serialize, ToSchema)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[serde(tag = "field_type", rename_all = "snake_case")]
pub enum PaypalAdditionalData {
    // Exactly one of the three identifiers will always be present
    /// Email linked with paypal account
    #[schema(title = "Email")]
    Email {
        /// Email linked with paypal account
        #[schema(value_type = String, example = "john.doe@example.com")]
        email: MaskedEmail,
    },
    /// id of the paypal account
    #[schema(title = "PayPal ID")]
    PaypalId {
        /// id of the paypal account
        #[schema(value_type = String, example = "G83K*****HCQ2")]
        paypal_id: MaskedBankAccount,
    },
    /// mobile number linked to paypal account
    #[schema(title = "Telephone number")]
    TelephoneNumber {
        /// mobile number linked to paypal account
        #[schema(value_type = Option<String>, example = "G83K ***** HCQ2")]
        telephone_number: Option<MaskedPhoneNumber>, // Keeping this optional does not affect serialization because the enum is tagged with `field_type`, so the correct variant is chosen explicitly
    },
}

/// Masked payout method details for venmo wallet payout method
#[derive(Default, Eq, PartialEq, Clone, Debug, Deserialize, Serialize, ToSchema)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[schema(title = "Venmo")]
pub struct VenmoAdditionalData {
    /// mobile number linked to venmo account
    #[schema(value_type = Option<String>, example = "******* 3349")]
    pub telephone_number: Option<MaskedPhoneNumber>,
}

/// Masked payout method details for Apple pay decrypt wallet payout method
#[derive(Default, Eq, PartialEq, Clone, Debug, Deserialize, Serialize, ToSchema)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[schema(title = "Apple Pay (decrypted)")]
pub struct ApplePayDecryptAdditionalData {
    /// Card expiry month
    #[schema(value_type = String, example = "01")]
    pub card_exp_month: Secret<String>,

    /// Card expiry year
    #[schema(value_type = String, example = "2030")]
    pub card_exp_year: Secret<String>,

    /// Card holder name
    #[schema(value_type = String, example = "John Doe")]
    pub card_holder_name: Option<Secret<String>>,
}

/// Masked payout method details for Google pay decrypt wallet payout method
#[derive(Default, Eq, PartialEq, Clone, Debug, Deserialize, Serialize, ToSchema)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[schema(title = "Google Pay (decrypted)")]
pub struct GooglePayDecryptAdditionalData {
    /// Card expiry month
    #[schema(value_type = String, example = "01")]
    pub card_exp_month: Secret<String>,

    /// Card expiry year
    #[schema(value_type = String, example = "2030")]
    pub card_exp_year: Secret<String>,

    /// Card holder name
    #[schema(value_type = String, example = "John Doe")]
    pub card_holder_name: Option<Secret<String>>,
}

/// Masked payout method details for wallet payout method
#[derive(Eq, PartialEq, Clone, Debug, Deserialize, Serialize, ToSchema)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[serde(untagged)]
pub enum BankRedirectAdditionalData {
    /// Additional data for OpenBankingUK bank redirect payout method
    OpenBankingUk(Box<OpenBankingUkAdditionalData>),
    /// Additional data for interac bank redirect payout method
    Interac(Box<InteracAdditionalData>),
}

/// Masked payout method details for interac bank redirect payout method
#[derive(Default, Eq, PartialEq, Clone, Debug, Deserialize, Serialize, ToSchema)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[schema(title = "Interac")]
pub struct InteracAdditionalData {
    /// Email linked with interac account
    #[schema(value_type = Option<String>, example = "john.doe@example.com")]
    pub email: Option<MaskedEmail>,
}

/// Masked payout method details for OpenBankingUK bank redirect payout method
#[derive(Default, Eq, PartialEq, Clone, Debug, Deserialize, Serialize, ToSchema)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[schema(title = "Open banking UK")]
pub struct OpenBankingUkAdditionalData {
    /// Account holder name
    #[schema(value_type = String, example = "John Doe")]
    pub account_holder_name: Secret<String>,
    /// International Bank Account Number (iban) - used in many countries for identifying a bank along with it's customer.
    #[schema(value_type = String, example = "DE89370400440532013000")]
    pub iban: Secret<String>,
}

/// Masked payout method details for OpenBanking bank transfer payout method
#[derive(Default, Eq, PartialEq, Clone, Debug, Deserialize, Serialize, ToSchema)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[schema(title = "Open banking")]
pub struct OpenBankingAdditionalData {
    /// Account holder name
    #[schema(value_type = String, example = "John Doe")]
    pub account_holder_name: Secret<String>,
    /// International Bank Account Number (iban) - used in many countries for identifying a bank along with it's customer.
    #[schema(value_type = String, example = "DE89370400440532013000")]
    pub iban: Secret<String>,
}

/// additional payout method details for passthrough payout method
#[derive(Eq, PartialEq, Clone, Debug, Deserialize, Serialize, ToSchema)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
pub struct PassthroughAdditionalData {
    /// Psp_token of the passthrough flow
    #[schema(value_type = String, example = "token_12345")]
    pub psp_token: MaskedPspToken,
    /// token_type of the passthrough flow
    #[schema(value_type = PaymentMethodType, example = "paypal")]
    pub token_type: common_enums::PaymentMethodType,
}

/// Additional payout method details for gift card payout method
#[derive(Eq, PartialEq, Clone, Debug, Deserialize, Serialize, ToSchema)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[serde(untagged)]
pub enum GiftCardAdditionalData {
    /// Additional data for PaySafeCard gift card payout method
    PaySafeCard(Box<PaySafeCardAdditionalData>),
}

/// Additional payout method details for PaySafeCard gift card payout method
#[derive(Eq, PartialEq, Clone, Debug, Deserialize, Serialize, ToSchema)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
pub struct PaySafeCardAdditionalData {
    /// Partially masked paysafecard account ID, used to identify the consumer's account for payout.
    #[schema(value_type = Option<String>, example = "1234****7890")]
    pub paysafecard_id: Option<MaskedValue>,
}

impl From<&AdditionalPayoutMethodData> for common_enums::PaymentMethodType {
    fn from(data: &AdditionalPayoutMethodData) -> Self {
        match data {
            // debit represent card payout methods, todo: consider renaming it to card in future
            AdditionalPayoutMethodData::Card(_) => Self::Debit,
            AdditionalPayoutMethodData::Bank(bank) => match **bank {
                BankAdditionalData::Ach(_) => Self::Ach,
                BankAdditionalData::Bacs(_) => Self::Bacs,
                BankAdditionalData::Sepa(_) => Self::SepaBankTransfer,
                BankAdditionalData::Pix(_) => Self::Pix,
                BankAdditionalData::Trustly(_) => Self::Trustly,
                BankAdditionalData::OpenBanking(_) => Self::OpenBanking,
                BankAdditionalData::Payshap(_) => Self::Payshap,
                BankAdditionalData::PayshapProxy(_) => Self::PayshapProxy,
                BankAdditionalData::Ted(_) => Self::Ted,
                BankAdditionalData::Tes(_) => Self::Tes,
            },
            AdditionalPayoutMethodData::Wallet(wallet) => match **wallet {
                WalletAdditionalData::ApplePayDecrypt(_) => Self::ApplePay,
                WalletAdditionalData::Paypal(_) => Self::Paypal,
                WalletAdditionalData::Venmo(_) => Self::Venmo,
                WalletAdditionalData::GooglePayDecrypt(_) => Self::GooglePay,
                WalletAdditionalData::Mifinity(_) => Self::Mifinity,
                WalletAdditionalData::Skrill(_) | WalletAdditionalData::SkrillOneTap(_) => {
                    Self::Skrill
                }
                WalletAdditionalData::Neteller(_) => Self::Neteller,
            },
            AdditionalPayoutMethodData::BankRedirect(bank_redirect) => match **bank_redirect {
                BankRedirectAdditionalData::Interac(_) => Self::Interac,
                BankRedirectAdditionalData::OpenBankingUk(_) => Self::OpenBankingUk,
            },
            AdditionalPayoutMethodData::Passthrough(passthrough) => passthrough.token_type,
            AdditionalPayoutMethodData::GiftCard(gift_card) => match **gift_card {
                GiftCardAdditionalData::PaySafeCard(_) => Self::PaySafeCard,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{AdditionalPayoutMethodData, BankAdditionalData};

    #[test]
    fn stored_payshap_data_deserialize_as_payshap() {
        let payshap = serde_json::from_value::<AdditionalPayoutMethodData>(json!({
            "Bank": {"bank_account_number": "****67890"}
        }));
        assert!(matches!(
            payshap,
            Ok(AdditionalPayoutMethodData::Bank(bank)) if matches!(*bank, BankAdditionalData::Payshap(_))
        ));
    }

    #[test]
    fn stored_payshap_with_all_fields_deserializes_as_payshap() {
        let payshap = serde_json::from_value::<AdditionalPayoutMethodData>(json!({
            "Bank": {
                "bank_account_number": "****67890",
                "account_holder_name": "Test Holder",
                "bank_name": "nedbank"
            }
        }));
        assert!(matches!(
            payshap,
            Ok(AdditionalPayoutMethodData::Bank(bank)) if matches!(*bank, BankAdditionalData::Payshap(_))
        ));
    }

    #[test]
    fn stored_payshap_proxy_with_shap_id_deserializes_as_payshap_proxy() {
        let payshap_proxy = serde_json::from_value::<AdditionalPayoutMethodData>(json!({
            "Bank": {"shap_id": "****3123"}
        }));
        assert!(matches!(
            payshap_proxy,
            Ok(AdditionalPayoutMethodData::Bank(bank)) if matches!(*bank, BankAdditionalData::PayshapProxy(_))
        ));
    }
}
