use common_utils::new_type::{
    MaskedBankAccount, MaskedBranchCode, MaskedIban, MaskedRoutingNumber, MaskedSortCode,
    MaskedUpiVpaId,
};
use hyperswitch_masking::Secret;
use smithy::SmithyModel;
use utoipa::ToSchema;

use crate::{enums as api_enums, payments};

#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum BankDebitAdditionalData {
    #[smithy(value_type = "AchBankDebitAdditionalData")]
    #[schema(title = "ACH")]
    Ach(Box<AchBankDebitAdditionalData>),
    #[smithy(value_type = "BacsBankDebitAdditionalData")]
    #[schema(title = "BACS")]
    Bacs(Box<BacsBankDebitAdditionalData>),
    #[smithy(value_type = "BecsBankDebitAdditionalData")]
    #[schema(title = "BECS")]
    Becs(Box<BecsBankDebitAdditionalData>),
    #[smithy(value_type = "SepaBankDebitAdditionalData")]
    #[schema(title = "SEPA")]
    Sepa(Box<SepaBankDebitAdditionalData>),
    #[schema(title = "SEPA guaranteed debit")]
    SepaGuarenteedDebit(Box<SepaBankDebitAdditionalData>),
    #[smithy(value_type = "EftDebitOrderAdditionalData")]
    #[schema(title = "EFT debit order")]
    EftDebitOrder(Box<EftDebitOrderAdditionalData>),
}

#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct AchBankDebitAdditionalData {
    /// Partially masked account number for ach bank debit payment
    #[schema(value_type = String, example = "0001****3456")]
    #[smithy(value_type = "String")]
    pub account_number: MaskedBankAccount,

    /// Partially masked routing number for ach bank debit payment
    #[schema(value_type = String, example = "110***000")]
    #[smithy(value_type = "String")]
    pub routing_number: MaskedRoutingNumber,

    /// Bank account's owner name
    #[schema(value_type = Option<String>, example = "John Doe")]
    #[smithy(value_type = "Option<String>")]
    pub bank_account_holder_name: Option<Secret<String>>,

    /// Name of the bank
    #[schema(value_type = Option<BankNames>, example = "ach")]
    #[smithy(value_type = "Option<BankNames>")]
    pub bank_name: Option<common_enums::BankNames>,

    /// Bank account type
    #[schema(value_type = Option<BankType>, example = "checking")]
    #[smithy(value_type = "Option<BankType>")]
    pub bank_type: Option<common_enums::BankType>,

    /// Bank holder entity type
    #[schema(value_type = Option<BankHolderType>, example = "personal")]
    #[smithy(value_type = "Option<BankHolderType>")]
    pub bank_holder_type: Option<common_enums::BankHolderType>,
}

#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct BacsBankDebitAdditionalData {
    /// Partially masked account number for Bacs payment method
    #[schema(value_type = String, example = "0001****3456")]
    #[smithy(value_type = "String")]
    pub account_number: MaskedBankAccount,

    /// Partially masked sort code for Bacs payment method
    #[schema(value_type = String, example = "108800")]
    #[smithy(value_type = "String")]
    pub sort_code: MaskedSortCode,

    /// Bank account's owner name
    #[schema(value_type = Option<String>, example = "John Doe")]
    #[smithy(value_type = "Option<String>")]
    pub bank_account_holder_name: Option<Secret<String>>,
}

#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct BecsBankDebitAdditionalData {
    /// Partially masked account number for Becs payment method
    #[schema(value_type = String, example = "0001****3456")]
    #[smithy(value_type = "String")]
    pub account_number: MaskedBankAccount,

    /// Bank-State-Branch (bsb) number
    #[schema(value_type = String, example = "000000")]
    #[smithy(value_type = "String")]
    pub bsb_number: Secret<String>,

    /// Bank account's owner name
    #[schema(value_type = Option<String>, example = "John Doe")]
    #[smithy(value_type = "Option<String>")]
    pub bank_account_holder_name: Option<Secret<String>>,
}

#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct SepaBankDebitAdditionalData {
    /// Partially masked international bank account number (iban) for SEPA
    #[schema(value_type = String, example = "DE8937******013000")]
    #[smithy(value_type = "String")]
    pub iban: MaskedIban,

    /// Bank account's owner name
    #[schema(value_type = Option<String>, example = "John Doe")]
    #[smithy(value_type = "Option<String>")]
    pub bank_account_holder_name: Option<Secret<String>>,
}

#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct EftDebitOrderAdditionalData {
    /// Partially masked account number for eft bank debit payment
    #[schema(value_type = String, example = "0001****3456")]
    #[smithy(value_type = "String")]
    pub account_number: MaskedBankAccount,

    /// Partially masked branch code for eft bank debit payment
    #[schema(value_type = Option<String>, example = "110***000")]
    #[smithy(value_type = "Option<String>")]
    pub branch_code: Option<MaskedBranchCode>,

    /// Bank account's owner name
    #[schema(value_type = Option<String>, example = "John Doe")]
    #[smithy(value_type = "Option<String>")]
    pub bank_account_holder_name: Option<Secret<String>>,

    /// Name of the bank
    #[schema(value_type = Option<BankNames>, example = "absa")]
    #[smithy(value_type = "Option<BankNames>")]
    pub bank_name: Option<common_enums::BankNames>,

    /// Bank account type
    #[schema(value_type = Option<BankType>, example = "savings")]
    #[smithy(value_type = "Option<BankType>")]
    pub bank_type: Option<common_enums::BankType>,
}

#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum BankRedirectDetails {
    #[smithy(value_type = "BancontactBankRedirectAdditionalData")]
    #[schema(title = "Bancontact card")]
    BancontactCard(Box<BancontactBankRedirectAdditionalData>),
    #[smithy(value_type = "BlikBankRedirectAdditionalData")]
    #[schema(title = "Blik")]
    Blik(Box<BlikBankRedirectAdditionalData>),
    #[smithy(value_type = "GiropayBankRedirectAdditionalData")]
    #[schema(title = "Giropay")]
    Giropay(Box<GiropayBankRedirectAdditionalData>),
}

#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct BancontactBankRedirectAdditionalData {
    /// Last 4 digits of the card number
    #[schema(value_type = Option<String>, example = "4242")]
    #[smithy(value_type = "Option<String>")]
    pub last4: Option<String>,

    /// The card's expiry month
    #[schema(value_type = Option<String>, example = "12")]
    #[smithy(value_type = "Option<String>")]
    pub card_exp_month: Option<Secret<String>>,

    /// The card's expiry year
    #[schema(value_type = Option<String>, example = "30")]
    #[smithy(value_type = "Option<String>")]
    pub card_exp_year: Option<Secret<String>>,

    /// The card holder's name
    #[schema(value_type = Option<String>, example = "John Test")]
    #[smithy(value_type = "Option<String>")]
    pub card_holder_name: Option<Secret<String>>,
}

#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct BlikBankRedirectAdditionalData {
    #[schema(value_type = Option<String>, example = "3GD9MO")]
    #[smithy(value_type = "Option<String>")]
    pub blik_code: Option<String>,
}

#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct GiropayBankRedirectAdditionalData {
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    /// Masked bank account bic code
    pub bic: Option<MaskedSortCode>,

    /// Partially masked international bank account number (iban) for SEPA
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub iban: Option<MaskedIban>,

    /// Country for bank payment
    #[schema(value_type = Option<CountryAlpha2>, example = "US")]
    #[smithy(value_type = "Option<CountryAlpha2>")]
    pub country: Option<api_enums::CountryAlpha2>,
}

#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct SepaBankTransferPaymentAdditionalData {
    ///   debitor IBAN
    #[schema(value_type = Option<String>, example =  "DE89370400440532013000")]
    #[smithy(value_type = "Option<String>")]
    pub debitor_iban: Option<Secret<String>>,

    /// debitor BIC
    #[schema(value_type = Option<String>, example = "MARKDEF1100")]
    #[smithy(value_type = "Option<String>")]
    pub debitor_bic: Option<Secret<String>>,

    ///  debitor name
    #[schema(value_type = Option<String>, example = "John Doe")]
    #[smithy(value_type = "Option<String>")]
    pub debitor_name: Option<Secret<String>>,

    ///  debitor email
    #[schema(value_type = Option<String>, example = "johndoe@example.com")]
    #[smithy(value_type = "Option<String>")]
    pub debitor_email: Option<Secret<String>>,
}
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum BankTransferAdditionalData {
    #[smithy(nested_value_type)]
    #[schema(title = "ACH")]
    Ach {},
    #[smithy(value_type = "SepaBankTransferPaymentAdditionalData")]
    #[schema(title = "SEPA")]
    Sepa(Box<SepaBankTransferPaymentAdditionalData>),
    #[smithy(nested_value_type)]
    #[schema(title = "BACS")]
    Bacs {},
    #[smithy(nested_value_type)]
    #[schema(title = "Multibanco")]
    Multibanco {},
    #[smithy(nested_value_type)]
    #[schema(title = "Permata")]
    Permata {},
    #[smithy(nested_value_type)]
    #[schema(title = "BCA")]
    Bca {},
    #[smithy(nested_value_type)]
    #[schema(title = "BNI VA")]
    BniVa {},
    #[smithy(nested_value_type)]
    #[schema(title = "BRI VA")]
    BriVa {},
    #[smithy(nested_value_type)]
    #[schema(title = "CIMB VA")]
    CimbVa {},
    #[smithy(nested_value_type)]
    #[schema(title = "Danamon VA")]
    DanamonVa {},
    #[smithy(nested_value_type)]
    #[schema(title = "Mandiri VA")]
    MandiriVa {},
    #[smithy(value_type = "PixBankTransferAdditionalData")]
    #[schema(title = "Pix")]
    Pix(Box<PixBankTransferAdditionalData>),
    #[smithy(nested_value_type)]
    #[schema(title = "Pix EMV")]
    PixEmv {},
    #[smithy(nested_value_type)]
    #[schema(title = "Pix QR")]
    PixQr {},
    #[smithy(value_type = "PixAutomaticoPushAdditionalData")]
    #[schema(title = "Pix Automático push")]
    PixAutomaticoPush(Box<PixAutomaticoPushAdditionalData>),
    #[smithy(nested_value_type)]
    #[schema(title = "Pix Automático QR")]
    PixAutomaticoQr {},
    #[smithy(nested_value_type)]
    #[schema(title = "PSE")]
    Pse {},
    #[smithy(value_type = "LocalBankTransferAdditionalData")]
    #[schema(title = "Local bank transfer")]
    LocalBankTransfer(Box<LocalBankTransferAdditionalData>),
    #[smithy(nested_value_type)]
    #[schema(title = "Instant bank transfer")]
    InstantBankTransfer {},
    #[smithy(nested_value_type)]
    #[schema(title = "Instant bank transfer Finland")]
    InstantBankTransferFinland {},
    #[smithy(nested_value_type)]
    #[schema(title = "Instant bank transfer Poland")]
    InstantBankTransferPoland {},
    #[smithy(nested_value_type)]
    #[schema(title = "Indonesian bank transfer")]
    IndonesianBankTransfer {
        #[schema(value_type = Option<BankNames>, example = "bri")]
        #[smithy(value_type = "Option<BankNames>")]
        bank_name: Option<common_enums::BankNames>,
    },
}

#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct PixAutomaticoPushAdditionalData {
    /// Account number for Pix Automatico Push payment method
    #[schema(value_type = Option<String>, example = "550689")]
    #[smithy(value_type = "Option<String>")]
    pub account_number: Option<Secret<String>>,

    /// Branch code for Pix Automatico Push payment method
    #[schema(value_type = Option<String>, example = "2569")]
    #[smithy(value_type = "Option<String>")]
    pub branch_code: Option<Secret<String>>,

    /// Bank identifier for Pix Automatico Push payment method
    #[schema(value_type = Option<String>, example = "91193552")]
    #[smithy(value_type = "Option<String>")]
    pub bank_identifier: Option<Secret<String>>,
}

#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
#[schema(title = "Pix")]
pub struct PixBankTransferAdditionalData {
    /// Partially masked unique key for pix transfer
    #[schema(value_type = Option<String>, example = "a1f4102e ****** 6fa48899c1d1")]
    #[smithy(value_type = "Option<String>")]
    pub pix_key: Option<MaskedBankAccount>,

    /// Partially masked CPF - CPF is a Brazilian tax identification number
    #[schema(value_type = Option<String>, example = "**** 124689")]
    #[smithy(value_type = "Option<String>")]
    pub cpf: Option<MaskedBankAccount>,

    /// Partially masked CNPJ - CNPJ is a Brazilian company tax identification number
    #[schema(value_type = Option<String>, example = "**** 417312")]
    #[smithy(value_type = "Option<String>")]
    pub cnpj: Option<MaskedBankAccount>,

    /// Partially masked source bank account number
    #[schema(value_type = Option<String>, example = "********-****-4073-****-9fa964d08bc5")]
    #[smithy(value_type = "Option<String>")]
    pub source_bank_account_id: Option<MaskedBankAccount>,

    /// Partially masked destination bank account number.
    #[schema(value_type = Option<String>, example = "********-****-460b-****-f23b4e71c97b", deprecated)]
    #[smithy(value_type = "Option<String>")]
    pub destination_bank_account_id: Option<MaskedBankAccount>,

    /// The expiration date and time for the Pix QR code in ISO 8601 format
    #[schema(value_type = Option<String>, example = "2025-09-10T10:11:12Z")]
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    #[smithy(value_type = "Option<String>")]
    pub expiry_date: Option<time::PrimitiveDateTime>,
}

#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct LocalBankTransferAdditionalData {
    /// Partially masked bank code
    #[schema(value_type = Option<String>, example = "**** OA2312")]
    #[smithy(value_type = "Option<String>")]
    pub bank_code: Option<MaskedBankAccount>,
}

#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum GiftCardAdditionalData {
    #[smithy(value_type = "String")]
    #[schema(title = "Givex")]
    Givex(Box<GivexGiftCardAdditionalData>),
    #[smithy(nested_value_type)]
    #[schema(title = "Paysafecard")]
    PaySafeCard {},
    #[smithy(nested_value_type)]
    #[schema(title = "BHN card network")]
    BhnCardNetwork {},
}

#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct GivexGiftCardAdditionalData {
    /// Last 4 digits of the gift card number
    #[schema(value_type = String, example = "4242")]
    #[smithy(value_type = "String")]
    pub last4: Secret<String>,
}

#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct CardTokenAdditionalData {
    /// The card holder's name
    #[schema(value_type = String, example = "John Test")]
    #[smithy(value_type = "String")]
    pub card_holder_name: Option<Secret<String>>,
}

#[derive(
    Debug, Clone, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum UpiAdditionalData {
    #[smithy(value_type = "UpiCollectAdditionalData")]
    #[schema(title = "UPI collect")]
    UpiCollect(Box<UpiCollectAdditionalData>),
    #[schema(value_type = UpiIntentData)]
    #[smithy(value_type = "UpiIntentData")]
    #[schema(title = "UPI intent")]
    UpiIntent(Box<super::UpiIntentData>),
    #[schema(value_type = UpiQrData)]
    #[schema(title = "UPI QR")]
    UpiQr(Box<super::UpiQrData>),
}

#[derive(
    Debug, Clone, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct PaypalWalletAdditionalData {
    /// Email address associated with the payer's PayPal account
    #[schema(value_type = Option<String>, example = "johntest@test.com")]
    pub email: Option<common_utils::pii::Email>,
    /// Unique identifier of the payer in PayPal
    #[schema(value_type = Option<String>, example = "7DY7FRMPQ8CT6")]
    #[smithy(value_type = "Option<String>")]
    pub payer_id: Option<String>,
}

#[derive(
    Debug, Clone, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct UpiCollectAdditionalData {
    /// Masked VPA ID
    #[schema(value_type = Option<String>, example = "ab********@okhdfcbank")]
    #[smithy(value_type = "Option<String>")]
    pub vpa_id: Option<MaskedUpiVpaId>,
    #[schema(value_type = Option<UpiSource>)]
    #[smithy(value_type = "Option<UpiSource>")]
    pub upi_source: Option<payments::UpiSource>,
}

#[derive(
    Debug, Clone, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct WalletAdditionalDataForCard {
    /// The type of payment method
    #[serde(rename = "type")]
    #[smithy(value_type = "Option<String>")]
    pub payment_method_data_type: Option<String>,
    /// The information of the payment method
    #[smithy(value_type = "Option<String>")]
    pub card_network: Option<String>,
    /// The card's type (e.g. credit, debit), as returned by the connector
    #[schema(value_type = Option<CardType>)]
    pub card_type: Option<api_enums::CardType>,
    /// The card's product/subtype, as returned by the connector
    pub card_subtype: Option<String>,
    /// The card's segment (e.g. consumer, commercial), as returned by the connector
    #[schema(value_type = Option<CardSegmentType>)]
    pub card_segment_type: Option<api_enums::CardSegmentType>,
    /// The card's funding source (e.g. credit, debit), as returned by the connector
    #[schema(value_type = Option<FundingSource>)]
    pub funding_source: Option<api_enums::FundingSource>,
    /// Last 4 digits of the card number
    #[smithy(value_type = "Option<String>")]
    pub last4: Option<String>,
    /// Bin of the underlying card
    #[schema(value_type = Option<String>, example = "411111")]
    pub card_bin: Option<String>,
    /// Bin of the DPAN (device PAN) obtained from decrypting the wallet payment data.
    #[schema(value_type = Option<String>, example = "411111")]
    pub device_pan_bin: Option<String>,
    /// The card's expiry month
    #[schema(value_type = Option<String>, example = "03")]
    pub card_exp_month: Option<Secret<String>>,
    /// The card's expiry year
    #[schema(value_type = Option<String>, example = "30")]
    pub card_exp_year: Option<Secret<String>>,
    /// The name of the card issuer, as returned by the connector
    pub issuer_name: Option<String>,
    /// The country of the card issuer, as returned by the connector
    #[schema(value_type = Option<CountryAlpha2>, example = "US")]
    pub issuer_country: Option<api_enums::CountryAlpha2>,
    /// Additional payment checks done by the processor.
    pub payment_checks: Option<serde_json::Value>,
    /// Unique authorisation code generated for the payment
    #[schema(value_type = Option<String>, example = "009825")]
    pub auth_code: Option<String>,
    /// Email address associated with the wallet (e.g. PayPal email)
    #[schema(value_type = Option<String>, example = "johntest@test.com")]
    pub email: Option<common_utils::pii::Email>,
}
