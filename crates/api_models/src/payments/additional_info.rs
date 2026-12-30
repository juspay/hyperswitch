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
    #[schema(title = "Bacs")]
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

/// Details of the ACH bank account used for the payment, with the account and routing numbers partly masked.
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

    /// The account holder's name.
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

/// Details of the Bacs bank account used for the payment.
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

    /// The account holder's name.
    #[schema(value_type = Option<String>, example = "John Doe")]
    #[smithy(value_type = "Option<String>")]
    pub bank_account_holder_name: Option<Secret<String>>,
}

/// Details of the BECS bank account used for the payment.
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

    /// The account holder's name.
    #[schema(value_type = Option<String>, example = "John Doe")]
    #[smithy(value_type = "Option<String>")]
    pub bank_account_holder_name: Option<Secret<String>>,
}

/// Details of the SEPA bank account used for the payment.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct SepaBankDebitAdditionalData {
    /// Partially masked international bank account number (iban) for SEPA
    #[schema(value_type = String, example = "DE8937******013000")]
    #[smithy(value_type = "String")]
    pub iban: MaskedIban,

    /// The account holder's name.
    #[schema(value_type = Option<String>, example = "John Doe")]
    #[smithy(value_type = "Option<String>")]
    pub bank_account_holder_name: Option<Secret<String>>,
}

/// Details of the bank account used for the EFT debit order.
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

    /// The account holder's name.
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
    #[schema(title = "BLIK")]
    Blik(Box<BlikBankRedirectAdditionalData>),
    #[smithy(value_type = "GiropayBankRedirectAdditionalData")]
    #[schema(title = "Giropay")]
    Giropay(Box<GiropayBankRedirectAdditionalData>),
}

/// Details of the Bancontact card used for the payment.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct BancontactBankRedirectAdditionalData {
    /// Last 4 digits of the card number
    #[schema(value_type = Option<String>, example = "4242")]
    #[smithy(value_type = "Option<String>")]
    pub last4: Option<String>,

    /// The card's expiry month.
    #[schema(value_type = Option<String>, example = "12")]
    #[smithy(value_type = "Option<String>")]
    pub card_exp_month: Option<Secret<String>>,

    /// The card's expiry year.
    #[schema(value_type = Option<String>, example = "30")]
    #[smithy(value_type = "Option<String>")]
    pub card_exp_year: Option<Secret<String>>,

    /// The cardholder's name.
    #[schema(value_type = Option<String>, example = "John Test")]
    #[smithy(value_type = "Option<String>")]
    pub card_holder_name: Option<Secret<String>>,
}

/// Details of the BLIK payment.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct BlikBankRedirectAdditionalData {
    /// The BLIK code used for the payment.
    #[schema(value_type = Option<String>, example = "3GD9MO")]
    #[smithy(value_type = "Option<String>")]
    pub blik_code: Option<String>,
}

/// Details of the bank account used for the Giropay payment.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct GiropayBankRedirectAdditionalData {
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    /// The BIC of the customer's bank account, partly masked.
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

/// Details of the debtor, the account that sent the SEPA transfer.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct SepaBankTransferPaymentAdditionalData {
    /// The debtor's IBAN.
    #[schema(value_type = Option<String>, example =  "DE89370400440532013000")]
    #[smithy(value_type = "Option<String>")]
    pub debitor_iban: Option<Secret<String>>,

    /// The debtor's BIC.
    #[schema(value_type = Option<String>, example = "MARKDEF1100")]
    #[smithy(value_type = "Option<String>")]
    pub debitor_bic: Option<Secret<String>>,

    /// The debtor's account holder name.
    #[schema(value_type = Option<String>, example = "John Doe")]
    #[smithy(value_type = "Option<String>")]
    pub debitor_name: Option<Secret<String>>,

    /// The debtor's email address.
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
    /// Paid by ACH bank transfer. No further details are returned.
    #[smithy(nested_value_type)]
    #[schema(title = "ACH")]
    Ach {},
    #[smithy(value_type = "SepaBankTransferPaymentAdditionalData")]
    #[schema(title = "SEPA")]
    Sepa(Box<SepaBankTransferPaymentAdditionalData>),
    /// Paid by Bacs bank transfer. No further details are returned.
    #[smithy(nested_value_type)]
    #[schema(title = "Bacs")]
    Bacs {},
    /// Paid by Multibanco. No further details are returned.
    #[smithy(nested_value_type)]
    #[schema(title = "Multibanco")]
    Multibanco {},
    /// Paid by Permata bank transfer. No further details are returned.
    #[smithy(nested_value_type)]
    #[schema(title = "Permata")]
    Permata {},
    /// Paid by BCA bank transfer. No further details are returned.
    #[smithy(nested_value_type)]
    #[schema(title = "BCA")]
    Bca {},
    /// Paid by BNI virtual account. No further details are returned.
    #[smithy(nested_value_type)]
    #[schema(title = "BNI VA")]
    BniVa {},
    /// Paid by BRI virtual account. No further details are returned.
    #[smithy(nested_value_type)]
    #[schema(title = "BRI VA")]
    BriVa {},
    /// Paid by CIMB virtual account. No further details are returned.
    #[smithy(nested_value_type)]
    #[schema(title = "CIMB VA")]
    CimbVa {},
    /// Paid by Danamon virtual account. No further details are returned.
    #[smithy(nested_value_type)]
    #[schema(title = "Danamon VA")]
    DanamonVa {},
    /// Paid by Mandiri virtual account. No further details are returned.
    #[smithy(nested_value_type)]
    #[schema(title = "Mandiri VA")]
    MandiriVa {},
    #[smithy(value_type = "PixBankTransferAdditionalData")]
    #[schema(title = "Pix")]
    Pix(Box<PixBankTransferAdditionalData>),
    /// Paid by Pix with an EMV code. No further details are returned.
    #[smithy(nested_value_type)]
    #[schema(title = "Pix EMV")]
    PixEmv {},
    /// Paid by Pix with a QR code. No further details are returned.
    #[smithy(nested_value_type)]
    #[schema(title = "Pix QR")]
    PixQr {},
    #[smithy(value_type = "PixAutomaticoPushAdditionalData")]
    #[schema(title = "Pix Automático push")]
    PixAutomaticoPush(Box<PixAutomaticoPushAdditionalData>),
    /// Paid by Pix Automático with a QR code. No further details are returned.
    #[smithy(nested_value_type)]
    #[schema(title = "Pix Automático QR")]
    PixAutomaticoQr {},
    /// Paid by PSE. No further details are returned.
    #[smithy(nested_value_type)]
    #[schema(title = "PSE")]
    Pse {},
    #[smithy(value_type = "LocalBankTransferAdditionalData")]
    #[schema(title = "Local bank transfer")]
    LocalBankTransfer(Box<LocalBankTransferAdditionalData>),
    /// Paid by instant bank transfer. No further details are returned.
    #[smithy(nested_value_type)]
    #[schema(title = "Instant bank transfer")]
    InstantBankTransfer {},
    /// Paid by instant bank transfer in Finland. No further details are returned.
    #[smithy(nested_value_type)]
    #[schema(title = "Instant bank transfer Finland")]
    InstantBankTransferFinland {},
    /// Paid by instant bank transfer in Poland. No further details are returned.
    #[smithy(nested_value_type)]
    #[schema(title = "Instant bank transfer Poland")]
    InstantBankTransferPoland {},
    /// Paid by Indonesian bank transfer.
    #[smithy(nested_value_type)]
    #[schema(title = "Indonesian bank transfer")]
    IndonesianBankTransfer {
        /// The customer's bank.
        #[schema(value_type = Option<BankNames>, example = "bri")]
        #[smithy(value_type = "Option<BankNames>")]
        bank_name: Option<common_enums::BankNames>,
    },
}

/// Details of the bank account used for the Pix Automático payment.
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

/// Details of the Pix transfer.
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

    /// Partially masked destination bank account number. Deprecated.
    #[schema(value_type = Option<String>, example = "********-****-460b-****-f23b4e71c97b", deprecated)]
    #[smithy(value_type = "Option<String>")]
    pub destination_bank_account_id: Option<MaskedBankAccount>,

    /// The expiration date and time for the Pix QR code in ISO 8601 format
    #[schema(value_type = Option<String>, example = "2025-09-10T10:11:12Z")]
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    #[smithy(value_type = "Option<String>")]
    pub expiry_date: Option<time::PrimitiveDateTime>,
}

/// Details of the local bank transfer.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct LocalBankTransferAdditionalData {
    /// The bank code, partly masked.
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
    /// Paid with Paysafecard. No further details are returned.
    #[smithy(nested_value_type)]
    #[schema(title = "Paysafecard")]
    PaySafeCard {},
    /// Paid with a BHN gift card. No further details are returned.
    #[smithy(nested_value_type)]
    #[schema(title = "BHN card network")]
    BhnCardNetwork {},
}

/// Details of the Givex gift card used for the payment.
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
    /// The cardholder's name.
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

/// Details of the PayPal account used for the payment.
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

/// Details of the UPI collect payment.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct UpiCollectAdditionalData {
    /// The customer's UPI ID, partly masked.
    #[schema(value_type = Option<String>, example = "ab********@okhdfcbank")]
    #[smithy(value_type = "Option<String>")]
    pub vpa_id: Option<MaskedUpiVpaId>,
    #[schema(value_type = Option<UpiSource>)]
    #[smithy(value_type = "Option<UpiSource>")]
    pub upi_source: Option<payments::UpiSource>,
}

/// Details of the card stored in the wallet.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct WalletAdditionalDataForCard {
    /// The payment method type, as the wallet reports it.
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
    /// The BIN of the underlying card.
    #[schema(value_type = Option<String>, example = "411111")]
    pub card_bin: Option<String>,
    /// Bin of the DPAN (device PAN) obtained from decrypting the wallet payment data.
    #[schema(value_type = Option<String>, example = "411111")]
    pub device_pan_bin: Option<String>,
    /// First eight digits of the DPAN, populated when the extended card BIN setting is enabled.
    #[schema(value_type = Option<String>, example = "41111111")]
    pub device_pan_extended_bin: Option<String>,
    /// The card's expiry month.
    #[schema(value_type = Option<String>, example = "03")]
    pub card_exp_month: Option<Secret<String>>,
    /// The card's expiry year.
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
