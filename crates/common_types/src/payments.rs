//! Payment related types
use std::{
    collections::{HashMap, HashSet},
    num::NonZeroU8,
};

use common_enums::enums;
#[cfg(feature = "diesel")]
use common_utils::impl_to_sql_from_sql_json;
use common_utils::{
    consts, date_time, errors, events, ext_traits::OptionExt, pii, types::MinorUnit,
};
#[cfg(feature = "diesel")]
use diesel::{
    sql_types::{Jsonb, Text},
    AsExpression, FromSqlRow,
};
use error_stack::{Report, Result, ResultExt};
use euclid::frontend::{
    ast::Program,
    dir::{DirKeyKind, EuclidDirFilter},
};
use hyperswitch_masking::{ExposeInterface, PeekInterface, Secret};
use rust_decimal::{
    prelude::{FromPrimitive, ToPrimitive},
    Decimal, MathematicalOps,
};
use serde::{Deserialize, Serialize};
use smithy::SmithyModel;
use time::PrimitiveDateTime;
use utoipa::ToSchema;

use crate::{
    consts::PERCENTAGE_BASE,
    domain::{AdyenSplitData, PostCaptureVoidData, XenditSplitSubMerchantData},
};
/// A phone number and its country calling code.
#[derive(
    Debug,
    Clone,
    Default,
    Eq,
    PartialEq,
    ToSchema,
    serde::Deserialize,
    serde::Serialize,
    SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct PhoneDetails {
    /// The phone number, without the country calling code.
    #[schema(value_type = Option<String>, example = "9123456789")]
    #[smithy(value_type = "Option<String>")]
    pub number: Option<Secret<String>>,
    /// The country calling code, including the `+`, for example `+1`.
    #[schema(example = "+1")]
    #[smithy(value_type = "Option<String>")]
    pub country_code: Option<String>,
}

/// Merchant settlement leg for a single capture or refund. No conversion is recomputed.
#[derive(
    Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
#[serde(deny_unknown_fields)]
pub struct MultiCurrencyProcessingAmountData {
    /// Merchant settlement amount in minor units.
    #[schema(value_type = i64)]
    #[smithy(value_type = "i64")]
    pub amount: MinorUnit,
    /// Merchant settlement currency.
    #[schema(value_type = Currency)]
    #[smithy(value_type = "Currency")]
    pub currency: enums::Currency,
}

#[derive(
    Debug,
    Default,
    Clone,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    ToSchema,
    SmithyModel,
)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
#[serde(deny_unknown_fields)]
/// Feature metadata for a capture operation.
pub struct CaptureFeatureMetadata {
    /// Settlement amount and currency for this capture.
    #[smithy(value_type = "Option<MultiCurrencyProcessingAmountData>")]
    pub multi_currency_processing: Option<MultiCurrencyProcessingAmountData>,
}

#[cfg(feature = "diesel")]
impl_to_sql_from_sql_json!(CaptureFeatureMetadata);

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema, SmithyModel)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
/// Splits the payment between your platform and one or more connected accounts. Send exactly one provider object, matching the connector that processes the payment.
pub enum SplitPaymentsRequest {
    /// StripeSplitPayment
    #[schema(title = "Stripe")]
    #[smithy(value_type = "StripeSplitPaymentRequest")]
    StripeSplitPayment(StripeSplitPaymentRequest),
    /// AdyenSplitPayment
    #[schema(title = "Adyen")]
    #[smithy(value_type = "AdyenSplitData")]
    AdyenSplitPayment(AdyenSplitData),
    /// XenditSplitPayment
    #[schema(title = "Xendit")]
    #[smithy(value_type = "XenditSplitRequest")]
    XenditSplitPayment(XenditSplitRequest),
    /// PayloadSplitPayment
    #[schema(title = "Payload")]
    #[smithy(value_type = "PayloadSplitPaymentRequest")]
    PayloadSplitPayment(PayloadSplitPaymentRequest),
}
#[cfg(feature = "diesel")]
impl_to_sql_from_sql_json!(SplitPaymentsRequest);

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema, SmithyModel)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
/// Split settings for Stripe Connect: how the charge is created, which connected account receives the funds, and the fee your platform keeps.
pub struct StripeSplitPaymentRequest {
    /// Stripe's charge type
    #[schema(value_type = StripeChargeType, example = "direct")]
    #[smithy(value_type = "PaymentChargeType")]
    pub charge_type: enums::PaymentChargeType,

    /// The fee your platform keeps from this payment, in the smallest currency unit (for example, cents for USD).
    #[schema(value_type = Option<i64>, example = 6540)]
    #[smithy(value_type = "Option<i64>")]
    pub application_fees: Option<MinorUnit>,

    /// The connected Stripe account that receives the funds, for example `acct_1234567890`.
    #[smithy(value_type = "String")]
    pub transfer_account_id: String,

    /// The Stripe account ID that these funds are intended for
    #[schema(value_type = Option<String>, example = "acct_1234567890")]
    #[smithy(value_type = "Option<String>")]
    pub on_behalf_of: Option<String>,
}
#[cfg(feature = "diesel")]
impl_to_sql_from_sql_json!(StripeSplitPaymentRequest);

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema, SmithyModel)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
/// A single ledger entry distributing payment to one receiver for Payload split payments
pub struct PayloadLedgerItem {
    /// Amount in minor units to be routed to this receiver out of the payment
    #[schema(value_type = i64, example = 995)]
    #[smithy(value_type = "i64")]
    pub amount: MinorUnit,
    /// The processing ID of the receiver.
    #[smithy(value_type = "String")]
    pub receiver_id: String,
}
#[cfg(feature = "diesel")]
impl_to_sql_from_sql_json!(PayloadLedgerItem);

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema, SmithyModel)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
/// Split payment configuration for Payload — distributes a payment across multiple receivers via ledger entries
pub struct PayloadSplitPaymentRequest {
    /// Ledger entries specifying how the payment is distributed across receivers
    #[smithy(value_type = "Vec<PayloadLedgerItem>")]
    pub ledger: Vec<PayloadLedgerItem>,
}
#[cfg(feature = "diesel")]
impl_to_sql_from_sql_json!(PayloadSplitPaymentRequest);

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[serde(deny_unknown_fields)]
/// Hashmap to store mca_id's with product names
pub struct AuthenticationConnectorAccountMap(
    HashMap<enums::AuthenticationProduct, common_utils::id_type::MerchantConnectorAccountId>,
);
#[cfg(feature = "diesel")]
impl_to_sql_from_sql_json!(AuthenticationConnectorAccountMap);

impl AuthenticationConnectorAccountMap {
    /// fn to get click to pay connector_account_id
    pub fn get_click_to_pay_connector_account_id(
        &self,
    ) -> Result<common_utils::id_type::MerchantConnectorAccountId, errors::ValidationError> {
        self.0
            .get(&enums::AuthenticationProduct::ClickToPay)
            .ok_or(errors::ValidationError::MissingRequiredField {
                field_name: "authentication_product_id.click_to_pay".to_string(),
            })
            .map_err(Report::from)
            .cloned()
    }
}

/// A wrapper type for merchant country codes that provides validation and conversion functionality.
///
/// This type stores a country code as a string and provides methods to validate it
/// and convert it to a `Country` enum variant.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Text))]
#[serde(deny_unknown_fields)]
pub struct MerchantCountryCode(String);

impl MerchantCountryCode {
    /// Returns the country code as a string.
    pub fn get_country_code(&self) -> String {
        self.0.clone()
    }

    /// Validates the country code and returns a `Country` enum variant.
    ///
    /// This method attempts to parse the country code as a u32 and convert it to a `Country` enum variant.
    /// If the country code is invalid, it returns a `ValidationError` with the appropriate error message.
    pub fn validate_and_get_country_from_merchant_country_code(
        &self,
    ) -> errors::CustomResult<common_enums::Country, errors::ValidationError> {
        let country_code = self.get_country_code();
        let code = country_code
            .parse::<u32>()
            .map_err(Report::from)
            .change_context(errors::ValidationError::IncorrectValueProvided {
                field_name: "merchant_country_code".into(),
            })
            .attach_printable_lazy(|| {
                format!("Country code {country_code} is negative or too large")
            })?;

        common_enums::Country::from_numeric(code)
            .map_err(|_| errors::ValidationError::IncorrectValueProvided {
                field_name: "merchant_country_code".into(),
            })
            .attach_printable_lazy(|| format!("Invalid country code {code}"))
    }
    /// Creates a new `MerchantCountryCode` instance from a string.
    pub fn new(country_code: String) -> Self {
        Self(country_code)
    }
}

#[cfg(feature = "diesel")]
impl diesel::serialize::ToSql<Text, diesel::pg::Pg> for MerchantCountryCode {
    fn to_sql<'b>(
        &'b self,
        out: &mut diesel::serialize::Output<'b, '_, diesel::pg::Pg>,
    ) -> diesel::serialize::Result {
        <String as diesel::serialize::ToSql<Text, diesel::pg::Pg>>::to_sql(&self.0, out)
    }
}

#[cfg(feature = "diesel")]
impl diesel::deserialize::FromSql<Text, diesel::pg::Pg> for MerchantCountryCode {
    fn from_sql(bytes: diesel::pg::PgValue<'_>) -> diesel::deserialize::Result<Self> {
        let s = <String as diesel::deserialize::FromSql<Text, diesel::pg::Pg>>::from_sql(bytes)?;
        Ok(Self(s))
    }
}

#[derive(Serialize, Default, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
/// ConditionalConfigs
pub struct ConditionalConfigs {
    /// Override 3DS
    pub override_3ds: Option<common_enums::AuthenticationType>,
}
impl EuclidDirFilter for ConditionalConfigs {
    const ALLOWED: &'static [DirKeyKind] = &[
        DirKeyKind::PaymentMethod,
        DirKeyKind::CardType,
        DirKeyKind::CardNetwork,
        DirKeyKind::MetaData,
        DirKeyKind::PaymentAmount,
        DirKeyKind::PaymentCurrency,
        DirKeyKind::CaptureMethod,
        DirKeyKind::BillingCountry,
        DirKeyKind::BusinessCountry,
        DirKeyKind::NetworkTokenType,
    ];
}

#[cfg(feature = "diesel")]
impl_to_sql_from_sql_json!(ConditionalConfigs);

/// Records the customer's consent to save their payment method or set up a mandate: how it was given (online or offline), when, and from which device. Usually sent by the SDK or client.
#[derive(
    Default,
    Eq,
    PartialEq,
    Debug,
    serde::Deserialize,
    serde::Serialize,
    Clone,
    ToSchema,
    SmithyModel,
)]
#[cfg_attr(feature = "diesel", derive(AsExpression))]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct CustomerAcceptance {
    /// How the customer gave consent: `online` or `offline`.
    #[schema(example = "online")]
    #[smithy(value_type = "AcceptanceType")]
    pub acceptance_type: AcceptanceType,
    /// When the customer gave consent, as an ISO 8601 date-time with a time zone (`Z` or an offset such as `+05:30`), for example `2026-12-01T10:00:00.000Z`. Milliseconds are optional. Responses always return the time in UTC with milliseconds.
    #[schema(example = "2026-12-01T10:00:00.000Z")]
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    #[smithy(value_type = "Option<PrimitiveDateTime>")]
    pub accepted_at: Option<PrimitiveDateTime>,
    /// Information required for online mandate generation
    #[smithy(value_type = "Option<OnlineMandate>")]
    pub online: Option<OnlineMandate>,
}

#[cfg(feature = "diesel")]
impl_to_sql_from_sql_json!(CustomerAcceptance);

impl CustomerAcceptance {
    /// Get the IP address
    pub fn get_ip_address(&self) -> Option<String> {
        self.online
            .as_ref()
            .and_then(|data| data.ip_address.as_ref().map(|ip| ip.peek().to_owned()))
    }

    /// Get the User Agent
    pub fn get_user_agent(&self) -> Option<String> {
        self.online.as_ref().map(|data| data.user_agent.clone())
    }

    /// Get when the customer acceptance was provided
    pub fn get_accepted_at(&self) -> PrimitiveDateTime {
        self.accepted_at.unwrap_or_else(date_time::now)
    }
}

impl hyperswitch_masking::SerializableSecret for CustomerAcceptance {}

#[derive(
    Default,
    Debug,
    serde::Deserialize,
    serde::Serialize,
    PartialEq,
    Eq,
    Clone,
    Copy,
    ToSchema,
    SmithyModel,
)]
#[serde(rename_all = "lowercase")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
/// This is used to indicate if the mandate was accepted online or offline
pub enum AcceptanceType {
    /// Online
    Online,
    /// Offline
    #[default]
    Offline,
}

#[derive(
    Default,
    Eq,
    PartialEq,
    Debug,
    serde::Deserialize,
    serde::Serialize,
    Clone,
    ToSchema,
    SmithyModel,
)]
#[cfg_attr(feature = "diesel", derive(AsExpression))]
#[serde(deny_unknown_fields)]
/// How the customer gave consent online: the IP address and browser user agent they used.
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct OnlineMandate {
    /// The IP address of the device the customer used to accept the mandate.
    #[schema(value_type = String, example = "123.32.25.123")]
    #[smithy(value_type = "String")]
    pub ip_address: Option<Secret<String, pii::IpAddress>>,
    /// The user-agent of the customer's browser
    #[smithy(value_type = "String")]
    pub user_agent: String,
}

#[cfg(feature = "diesel")]
impl_to_sql_from_sql_json!(OnlineMandate);

#[derive(Serialize, Deserialize, Debug, Clone, ToSchema)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
/// DecisionManagerRecord
pub struct DecisionManagerRecord {
    /// Name of the Decision Manager
    pub name: String,
    /// Program to be executed
    pub program: Program<ConditionalConfigs>,
    /// Created at timestamp
    pub created_at: i64,
}

impl events::ApiEventMetric for DecisionManagerRecord {
    fn get_api_event_type(&self) -> Option<events::ApiEventsType> {
        Some(events::ApiEventsType::Routing)
    }
}
#[cfg(feature = "diesel")]
impl_to_sql_from_sql_json!(DecisionManagerRecord);

/// DecisionManagerResponse
pub type DecisionManagerResponse = DecisionManagerRecord;

/// Fee information to be charged on the payment being collected via Stripe
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema, SmithyModel)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct StripeChargeResponseData {
    /// Identifier for charge created for the payment
    #[smithy(value_type = "Option<String>")]
    pub charge_id: Option<String>,

    /// Type of charge (connector specific)
    #[schema(value_type = StripeChargeType, example = "direct")]
    #[smithy(value_type = "PaymentChargeType")]
    pub charge_type: enums::PaymentChargeType,

    /// The fee your platform kept from this payment, in the smallest currency unit (for example, cents for USD).
    #[schema(value_type = Option<i64>, example = 6540)]
    #[smithy(value_type = "Option<i64>")]
    pub application_fees: Option<MinorUnit>,

    /// The connected Stripe account that receives the funds, for example `acct_1234567890`.
    #[smithy(value_type = "String")]
    pub transfer_account_id: String,

    /// The Stripe account ID that these funds are intended for
    #[schema(value_type = Option<String>, example = "acct_1234567890")]
    #[smithy(value_type = "Option<String>")]
    pub on_behalf_of: Option<String>,
}
#[cfg(feature = "diesel")]
impl_to_sql_from_sql_json!(StripeChargeResponseData);

/// The split payment details returned by the processor.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema, SmithyModel)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum ConnectorChargeResponseData {
    /// StripeChargeResponseData
    #[smithy(value_type = "StripeChargeResponseData")]
    #[schema(title = "Stripe split payment")]
    StripeSplitPayment(StripeChargeResponseData),
    /// AdyenChargeResponseData
    #[smithy(value_type = "AdyenSplitData")]
    #[schema(title = "Adyen split payment")]
    AdyenSplitPayment(AdyenSplitData),
    /// XenditChargeResponseData
    #[smithy(value_type = "XenditChargeResponseData")]
    #[schema(title = "Xendit split payment")]
    XenditSplitPayment(XenditChargeResponseData),
    /// PayloadChargeResponseData
    #[smithy(value_type = "PayloadSplitPaymentRequest")]
    #[schema(title = "Payload split payment")]
    PayloadSplitPayment(PayloadSplitPaymentRequest),
}

#[cfg(feature = "diesel")]
impl_to_sql_from_sql_json!(ConnectorChargeResponseData);

/// Fee information to be charged on the payment being collected via xendit
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema, SmithyModel)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[serde(deny_unknown_fields)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct XenditSplitRoute {
    /// Amount of payments to be split
    #[smithy(value_type = "Option<i64>")]
    pub flat_amount: Option<MinorUnit>,
    /// Amount of payments to be split, using a percent rate as unit
    #[smithy(value_type = "Option<i64>")]
    pub percent_amount: Option<i64>,
    /// Currency code
    #[schema(value_type = Currency, example = "USD")]
    #[smithy(value_type = "Currency")]
    pub currency: enums::Currency,
    ///  ID of the destination account where the amount will be routed to
    #[smithy(value_type = "String")]
    pub destination_account_id: String,
    /// Reference ID which acts as an identifier of the route itself
    #[smithy(value_type = "String")]
    pub reference_id: String,
}
#[cfg(feature = "diesel")]
impl_to_sql_from_sql_json!(XenditSplitRoute);

/// Fee information to be charged on the payment being collected via xendit
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema, SmithyModel)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[serde(deny_unknown_fields)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct XenditMultipleSplitRequest {
    /// Name to identify split rule. Not required to be unique. Typically based on transaction and/or sub-merchant types.
    #[smithy(value_type = "String")]
    pub name: String,
    /// Description to identify fee rule
    #[smithy(value_type = "String")]
    pub description: String,
    /// The sub-account user-id that you want to make this transaction for.
    #[smithy(value_type = "Option<String>")]
    pub for_user_id: Option<String>,
    /// Array of objects that define how the platform wants to route the fees and to which accounts.
    #[smithy(value_type = "Vec<XenditSplitRoute>")]
    pub routes: Vec<XenditSplitRoute>,
}
#[cfg(feature = "diesel")]
impl_to_sql_from_sql_json!(XenditMultipleSplitRequest);

/// Split settings for Xendit. Send `multiple_splits` to split the payment across several accounts, or `single_split` to make the payment on behalf of one sub-account.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema, SmithyModel)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum XenditSplitRequest {
    /// Split Between Multiple Accounts
    #[schema(title = "Multiple splits")]
    #[smithy(value_type = "XenditMultipleSplitRequest")]
    MultipleSplits(XenditMultipleSplitRequest),
    /// Collect Fee for Single Account
    #[schema(title = "Single split")]
    #[smithy(value_type = "XenditSplitSubMerchantData")]
    SingleSplit(XenditSplitSubMerchantData),
}

#[cfg(feature = "diesel")]
impl_to_sql_from_sql_json!(XenditSplitRequest);

/// The Xendit split payment details returned for this payment.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema, SmithyModel)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum XenditChargeResponseData {
    /// Split Between Multiple Accounts
    #[smithy(value_type = "XenditMultipleSplitResponse")]
    #[schema(title = "Multiple splits")]
    MultipleSplits(XenditMultipleSplitResponse),
    /// Collect Fee for Single Account
    #[smithy(value_type = "XenditSplitSubMerchantData")]
    #[schema(title = "Single split")]
    SingleSplit(XenditSplitSubMerchantData),
}

#[cfg(feature = "diesel")]
impl_to_sql_from_sql_json!(XenditChargeResponseData);

/// Fee information charged on the payment being collected via xendit
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema, SmithyModel)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[serde(deny_unknown_fields)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct XenditMultipleSplitResponse {
    /// Identifier for split rule created for the payment
    #[smithy(value_type = "String")]
    pub split_rule_id: String,
    /// The sub-account user-id that you want to make this transaction for.
    #[smithy(value_type = "Option<String>")]
    pub for_user_id: Option<String>,
    /// Name to identify split rule. Not required to be unique. Typically based on transaction and/or sub-merchant types.
    #[smithy(value_type = "String")]
    pub name: String,
    /// Description to identify fee rule
    #[smithy(value_type = "String")]
    pub description: String,
    /// Array of objects that define how the platform wants to route the fees and to which accounts.
    #[smithy(value_type = "Vec<XenditSplitRoute>")]
    pub routes: Vec<XenditSplitRoute>,
}
#[cfg(feature = "diesel")]
impl_to_sql_from_sql_json!(XenditMultipleSplitResponse);

#[derive(
    Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[serde(untagged)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
/// This enum is used to represent the Gpay payment data, which can either be encrypted or decrypted.
pub enum GpayTokenizationData {
    /// This variant contains the decrypted Gpay payment data as a structured object.
    #[smithy(value_type = "GPayPredecryptData")]
    Decrypted(GPayPredecryptData),
    /// This variant contains the encrypted Gpay payment data as a string.
    #[smithy(value_type = "GpayEcryptedTokenizationData")]
    Encrypted(GpayEcryptedTokenizationData),
}

#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
/// This struct represents the encrypted Gpay payment data
#[schema(title = "Encrypted")]
pub struct GpayEcryptedTokenizationData {
    /// The tokenization type, as Google Pay reports it.
    #[serde(rename = "type")]
    #[smithy(value_type = "String")]
    pub token_type: String,
    /// Token generated for the wallet
    #[smithy(value_type = "String")]
    pub token: String,
    /// The authentication method used by Google Pay (PAN_ONLY or CRYPTOGRAM_3DS)
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<GooglePayAuthMethod>)]
    #[smithy(value_type = "Option<GooglePayAuthMethod>")]
    pub auth_method: Option<common_enums::GooglePayAuthMethod>,
}

#[derive(
    Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
/// This struct represents the decrypted Google Pay payment data
#[schema(title = "Decrypted")]
pub struct GPayPredecryptData {
    /// Indicates whether Google Pay supplied a funding PAN or a tokenized device PAN.
    #[schema(value_type = Option<GooglePayAuthMethod>)]
    #[smithy(value_type = "Option<GooglePayAuthMethod>")]
    pub auth_method: Option<common_enums::GooglePayAuthMethod>,

    /// The card's expiry month.
    #[schema(value_type = String)]
    #[smithy(value_type = "String")]
    pub card_exp_month: Secret<String>,

    /// The card's expiry year.
    #[schema(value_type = String)]
    #[smithy(value_type = "String")]
    pub card_exp_year: Secret<String>,

    /// The Primary Account Number (PAN) of the card
    #[schema(value_type = String, example = "4242424242424242")]
    #[smithy(value_type = "String")]
    pub application_primary_account_number: cards::CardNumber,

    /// Cryptogram generated by the Network
    #[schema(value_type = String, example = "AgAAAAAAAIR8CQrXcIhbQAAAAAA")]
    #[smithy(value_type = "Option<String>")]
    pub cryptogram: Option<Secret<String>>,

    /// The Electronic Commerce Indicator (ECI) for the payment.
    #[schema(value_type = String, example = "07")]
    #[smithy(value_type = "Option<String>")]
    pub eci_indicator: Option<String>,
}
impl GpayTokenizationData {
    /// Get the encrypted Google Pay payment data, returning an error if it does not exist
    pub fn get_encrypted_google_pay_payment_data_mandatory(
        &self,
    ) -> Result<&GpayEcryptedTokenizationData, errors::ValidationError> {
        match self {
            Self::Encrypted(encrypted_data) => Ok(encrypted_data),
            Self::Decrypted(_) => Err(errors::ValidationError::InvalidValue {
                message: "Encrypted Google Pay payment data is mandatory".to_string(),
            }
            .into()),
        }
    }
    /// Get the optional decrypted Google Pay payment data
    pub fn get_decrypted_google_pay_payment_data_optional(&self) -> Option<&GPayPredecryptData> {
        match self {
            Self::Decrypted(token) => Some(token),
            Self::Encrypted(_) => None,
        }
    }
    /// Get the token from Google Pay tokenization data
    /// Returns the token string if encrypted data exists, otherwise returns an error
    pub fn get_encrypted_google_pay_token(&self) -> Result<String, errors::ValidationError> {
        Ok(self
            .get_encrypted_google_pay_payment_data_mandatory()?
            .token
            .clone())
    }

    /// Get the token type from Google Pay tokenization data
    /// Returns the token_type string if encrypted data exists, otherwise returns an error
    pub fn get_encrypted_token_type(&self) -> Result<String, errors::ValidationError> {
        Ok(self
            .get_encrypted_google_pay_payment_data_mandatory()?
            .token_type
            .clone())
    }

    /// Get the Google Pay auth method (PAN_ONLY or CRYPTOGRAM_3DS)
    pub fn get_encrypted_auth_method(&self) -> Option<common_enums::GooglePayAuthMethod> {
        match self {
            Self::Encrypted(encrypted) => encrypted.auth_method,
            Self::Decrypted(_) => None,
        }
    }
}
impl GPayPredecryptData {
    /// The decrypted PAN, when it is a tokenized DPAN (`auth_method` is `CRYPTOGRAM_3DS`)
    fn get_device_pan(&self) -> Option<&cards::CardNumber> {
        match self.auth_method {
            Some(enums::GooglePayAuthMethod::Cryptogram) => {
                Some(&self.application_primary_account_number)
            }
            None if self.cryptogram.is_some() => Some(&self.application_primary_account_number),
            Some(enums::GooglePayAuthMethod::PanOnly) | None => None,
        }
    }

    /// Bin of the decrypted PAN, when it is a tokenized DPAN (`auth_method` is `CRYPTOGRAM_3DS`)
    pub fn get_device_pan_bin(&self) -> Option<String> {
        self.get_device_pan()
            .map(|device_pan| device_pan.get_card_isin())
    }

    /// Details of the decrypted PAN, when it is a tokenized DPAN (`auth_method` is
    /// `CRYPTOGRAM_3DS`)
    pub fn get_device_pan_details(&self) -> Option<DevicePanDetails> {
        self.get_device_pan().map(|device_pan| {
            DevicePanDetails::new(device_pan, &self.card_exp_month, &self.card_exp_year)
        })
    }

    /// Bin of the decrypted PAN, when it is the underlying card's real PAN (`auth_method` is
    /// `PAN_ONLY`)
    pub fn get_card_bin(&self) -> Option<String> {
        match self.auth_method {
            Some(enums::GooglePayAuthMethod::PanOnly) => {
                Some(self.application_primary_account_number.get_card_isin())
            }
            None if self.cryptogram.is_none() => {
                Some(self.application_primary_account_number.get_card_isin())
            }
            Some(enums::GooglePayAuthMethod::Cryptogram) | None => None,
        }
    }

    /// The decrypted PAN's card expiry month
    pub fn get_card_exp_month(&self) -> Secret<String> {
        self.card_exp_month.clone()
    }

    /// The decrypted PAN's card expiry year
    pub fn get_card_exp_year(&self) -> Secret<String> {
        self.card_exp_year.clone()
    }

    /// Get the four-digit expiration year from the Google Pay pre-decrypt data
    pub fn get_four_digit_expiry_year(&self) -> Result<Secret<String>, errors::ValidationError> {
        let mut year = self.card_exp_year.peek().clone();

        // If it's a 2-digit year, convert to 4-digit
        if year.len() == 2 {
            year = format!("20{year}");
        } else if year.len() != 4 {
            return Err(errors::ValidationError::InvalidValue {
                message: format!(
                    "Invalid expiry year length: {}. Must be 2 or 4 digits",
                    year.len()
                ),
            }
            .into());
        }
        Ok(Secret::new(year))
    }
    /// Get the 2-digit expiration year from the Google Pay pre-decrypt data
    pub fn get_two_digit_expiry_year(&self) -> Result<Secret<String>, errors::ValidationError> {
        let binding = self.card_exp_year.clone();
        let year = binding.peek();
        Ok(Secret::new(
            year.get(year.len() - 2..)
                .ok_or(errors::ValidationError::InvalidValue {
                    message: "Invalid two-digit year".to_string(),
                })?
                .to_string(),
        ))
    }
    /// Get the expiry date in MMYY format from the Google Pay pre-decrypt data
    pub fn get_expiry_date_as_mmyy(&self) -> Result<Secret<String>, errors::ValidationError> {
        let year = self.get_two_digit_expiry_year()?.expose();
        let month = self.get_expiry_month()?.clone().expose();
        Ok(Secret::new(format!("{month}{year}")))
    }

    /// Get the expiration month from the Google Pay pre-decrypt data
    pub fn get_expiry_month(&self) -> Result<Secret<String>, errors::ValidationError> {
        let month_str = self.card_exp_month.peek();
        let month = month_str
            .parse::<u8>()
            .map_err(|_| errors::ValidationError::InvalidValue {
                message: format!("Failed to parse expiry month: {month_str}"),
            })?;

        if !(1..=12).contains(&month) {
            return Err(errors::ValidationError::InvalidValue {
                message: format!("Invalid expiry month: {month}. Must be between 1 and 12"),
            }
            .into());
        }
        Ok(self.card_exp_month.clone())
    }
}
#[derive(
    Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[serde(untagged)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
/// This enum is used to represent the Apple Pay payment data, which can either be encrypted or decrypted.
pub enum ApplePayPaymentData {
    /// This variant contains the decrypted Apple Pay payment data as a structured object.
    #[smithy(value_type = "ApplePayPredecryptData")]
    Decrypted(ApplePayPredecryptData),
    /// This variant contains the encrypted Apple Pay payment data as a string.
    #[smithy(value_type = "String")]
    #[schema(title = "Encrypted")]
    Encrypted(String),
}

#[derive(
    Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
/// This struct represents the decrypted Apple Pay payment data
#[schema(title = "Decrypted")]
pub struct ApplePayPredecryptData {
    /// The card number from the decrypted Apple Pay token.
    #[schema(value_type = String, example = "4242424242424242")]
    #[smithy(value_type = "String")]
    pub application_primary_account_number: cards::CardNumber,
    /// The application expiration date (PAN expiry month)
    #[schema(value_type = String, example = "12")]
    #[smithy(value_type = "String")]
    pub application_expiration_month: Secret<String>,
    /// The application expiration date (PAN expiry year)
    #[schema(value_type = String, example = "30")]
    #[smithy(value_type = "String")]
    pub application_expiration_year: Secret<String>,
    /// The payment data, which contains the cryptogram and ECI indicator
    #[schema(value_type = ApplePayCryptogramData)]
    #[smithy(value_type = "ApplePayCryptogramData")]
    pub payment_data: ApplePayCryptogramData,
    /// Identifier of the device that generated the token.
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub device_manufacturer_identifier: Option<Secret<String>>,
}

impl ApplePayPredecryptData {
    /// The decrypted PAN's card expiry month
    pub fn get_application_expiration_month(&self) -> Secret<String> {
        self.application_expiration_month.clone()
    }

    /// The decrypted PAN's card expiry year
    pub fn get_application_expiration_year(&self) -> Secret<String> {
        self.application_expiration_year.clone()
    }

    /// Bin of the decrypted PAN
    pub fn get_device_pan_bin(&self) -> String {
        self.application_primary_account_number.get_card_isin()
    }

    /// Details of the decrypted PAN; an Apple Pay decrypted PAN is always a DPAN
    pub fn get_device_pan_details(&self) -> DevicePanDetails {
        DevicePanDetails::new(
            &self.application_primary_account_number,
            &self.application_expiration_month,
            &self.application_expiration_year,
        )
    }
}

/// Details of a device PAN (DPAN) taken from a decrypted wallet token
#[derive(Clone, Debug)]
pub struct DevicePanDetails {
    /// First six digits of the DPAN
    pub bin: String,
    /// First eight digits of the DPAN
    pub extended_bin: String,
    /// Expiry month of the DPAN
    pub exp_month: Secret<String>,
    /// Expiry year of the DPAN
    pub exp_year: Secret<String>,
}

impl DevicePanDetails {
    fn new(
        device_pan: &cards::CardNumber,
        exp_month: &Secret<String>,
        exp_year: &Secret<String>,
    ) -> Self {
        Self {
            bin: device_pan.get_card_isin(),
            extended_bin: device_pan.get_extended_card_bin(),
            exp_month: exp_month.clone(),
            exp_year: exp_year.clone(),
        }
    }
}

#[derive(
    Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
/// This struct represents the cryptogram data for Apple Pay transactions
pub struct ApplePayCryptogramData {
    /// The cryptogram from the Apple Pay token.
    #[schema(value_type = String, example = "A1B2C3D4E5F6G7H8")]
    #[smithy(value_type = "String")]
    pub online_payment_cryptogram: Secret<String>,
    /// The ECI (Electronic Commerce Indicator) value
    #[schema(value_type = String, example = "05")]
    #[smithy(value_type = "Option<String>")]
    pub eci_indicator: Option<String>,
}

impl ApplePayPaymentData {
    /// Get the encrypted Apple Pay payment data if it exists
    pub fn get_encrypted_apple_pay_payment_data_optional(&self) -> Option<&String> {
        match self {
            Self::Encrypted(encrypted_data) => Some(encrypted_data),
            Self::Decrypted(_) => None,
        }
    }

    /// Get the decrypted Apple Pay payment data if it exists
    pub fn get_decrypted_apple_pay_payment_data_optional(&self) -> Option<&ApplePayPredecryptData> {
        match self {
            Self::Encrypted(_) => None,
            Self::Decrypted(decrypted_data) => Some(decrypted_data),
        }
    }

    /// Get the encrypted Apple Pay payment data, returning an error if it does not exist
    pub fn get_encrypted_apple_pay_payment_data_mandatory(
        &self,
    ) -> Result<&String, errors::ValidationError> {
        self.get_encrypted_apple_pay_payment_data_optional()
            .get_required_value("Encrypted Apple Pay payment data")
            .attach_printable("Encrypted Apple Pay payment data is mandatory")
    }

    /// Get the decrypted Apple Pay payment data, returning an error if it does not exist
    pub fn get_decrypted_apple_pay_payment_data_mandatory(
        &self,
    ) -> Result<&ApplePayPredecryptData, errors::ValidationError> {
        self.get_decrypted_apple_pay_payment_data_optional()
            .get_required_value("Decrypted Apple Pay payment data")
            .attach_printable("Decrypted Apple Pay payment data is mandatory")
    }
}

impl ApplePayPredecryptData {
    /// Get the four-digit expiration year from the Apple Pay pre-decrypt data
    pub fn get_two_digit_expiry_year(&self) -> Result<Secret<String>, errors::ValidationError> {
        let binding = self.application_expiration_year.clone();
        let year = binding.peek();
        Ok(Secret::new(
            year.get(year.len() - 2..)
                .ok_or(errors::ValidationError::InvalidValue {
                    message: "Invalid two-digit year".to_string(),
                })?
                .to_string(),
        ))
    }

    /// Get the four-digit expiration year from the Apple Pay pre-decrypt data
    pub fn get_four_digit_expiry_year(&self) -> Secret<String> {
        let mut year = self.application_expiration_year.peek().clone();
        if year.len() == 2 {
            year = format!("20{year}");
        }
        Secret::new(year)
    }

    /// Get the expiration month from the Apple Pay pre-decrypt data
    pub fn get_expiry_month(&self) -> Result<Secret<String>, errors::ValidationError> {
        let month_str = self.application_expiration_month.peek();
        let month = month_str
            .parse::<u8>()
            .map_err(|_| errors::ValidationError::InvalidValue {
                message: format!("Failed to parse expiry month: {month_str}"),
            })?;

        if !(1..=12).contains(&month) {
            return Err(errors::ValidationError::InvalidValue {
                message: format!("Invalid expiry month: {month}. Must be between 1 and 12"),
            }
            .into());
        }
        Ok(self.application_expiration_month.clone())
    }

    /// Get the two-digit expiration month from the Apple Pay pre-decrypt data
    /// Returns the month with zero-padding if it's a single digit (e.g., "1" -> "01")
    pub fn get_two_digit_expiry_month(&self) -> Result<Secret<String>, errors::ValidationError> {
        let month_str = self.application_expiration_month.peek();
        let month = month_str
            .parse::<u8>()
            .map_err(|_| errors::ValidationError::InvalidValue {
                message: format!("Failed to parse expiry month: {month_str}"),
            })?;

        if !(1..=12).contains(&month) {
            return Err(errors::ValidationError::InvalidValue {
                message: format!("Invalid expiry month: {month}. Must be between 1 and 12"),
            }
            .into());
        }
        Ok(Secret::new(format!("{:02}", month)))
    }

    /// Get the expiry date in MMYY format from the Apple Pay pre-decrypt data
    pub fn get_expiry_date_as_mmyy(&self) -> Result<Secret<String>, errors::ValidationError> {
        let year = self.get_two_digit_expiry_year()?.expose();
        let month = self.get_expiry_month()?.expose();
        Ok(Secret::new(format!("{month}{year}")))
    }

    /// Get the expiry date in YYMM format from the Apple Pay pre-decrypt data
    pub fn get_expiry_date_as_yymm(&self) -> Result<Secret<String>, errors::ValidationError> {
        let year = self.get_two_digit_expiry_year()?.expose();
        let month = self.get_expiry_month()?.expose();
        Ok(Secret::new(format!("{year}{month}")))
    }
}

/// type of action that needs to taken after consuming recovery payload
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryAction {
    /// Stops the process tracker and update the payment intent.
    CancelInvoice,
    /// Records the external transaction against payment intent.
    ScheduleFailedPayment,
    /// Records the external payment and stops the internal process tracker.
    SuccessPaymentExternal,
    /// Pending payments from billing processor.
    PendingPayment,
    /// No action required.
    NoAction,
    /// Invalid event has been received.
    InvalidAction,
}

/// Status of the transaction reported.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryTransactionStatus {
    /// The transaction was charged in full.
    Charged,
    /// The transaction failed.
    Failure,
    /// The transaction was charged for a part of the amount. The captured amount must be sent
    /// in `amount_captured`.
    PartialCharged,
}

impl From<RecoveryTransactionStatus> for common_enums::AttemptStatus {
    fn from(status: RecoveryTransactionStatus) -> Self {
        match status {
            RecoveryTransactionStatus::Charged => Self::Charged,
            RecoveryTransactionStatus::Failure => Self::Failure,
            RecoveryTransactionStatus::PartialCharged => Self::PartialCharged,
        }
    }
}

/// Payment processor on which the reported transaction was made. Any other value is refused, as
/// the standardised error code of a transaction is looked up by its processor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryConnector {
    /// Adyen.
    Adyen,
    /// Stripe.
    Stripe,
    /// PayPal.
    Paypal,
    /// Shift4.
    Shift4,
    /// dLocal.
    Dlocal,
    /// Worldpay.
    Worldpay,
    /// Cybersource.
    Cybersource,
    /// Razorpay.
    Razorpay,
    /// Yuno.
    Yuno,
}

impl RecoveryConnector {
    /// The processor's name, as the merchant sends it and as standardised error codes are kept
    /// under.
    pub fn get_name(self) -> &'static str {
        match self {
            Self::Adyen => "adyen",
            Self::Stripe => "stripe",
            Self::Paypal => "paypal",
            Self::Shift4 => "shift4",
            Self::Dlocal => "dlocal",
            Self::Worldpay => "worldpay",
            Self::Cybersource => "cybersource",
            Self::Razorpay => "razorpay",
            Self::Yuno => "yuno",
        }
    }
}

/// The connector accounts a recovery transaction is recorded against.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryConnectorAccounts {
    /// Billing connector account the invoice belongs to.
    pub billing_connector_id: common_utils::id_type::MerchantConnectorAccountId,
    /// Payment connector account the transaction ran on and the retries run through.
    pub payment_connector_id: common_utils::id_type::MerchantConnectorAccountId,
    /// The payment connector of that account.
    pub connector: common_enums::connector_enums::Connector,
}

/// What is known about the connector of a recovery transaction, which decides how it is recorded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryConnectorDetails {
    /// Recorded against connector accounts, so Hyperswitch can sync the transaction with the
    /// connector and retry through it.
    ConnectorAccounts(RecoveryConnectorAccounts),
    /// Reported by the merchant without any connector account, so what was reported is final.
    ReportedByMerchant {
        /// The processor that was reported.
        connector: RecoveryConnector,
    },
}

impl RecoveryConnectorDetails {
    /// Whether the transaction is recorded against connector accounts.
    pub fn has_connector_accounts(&self) -> bool {
        matches!(self, Self::ConnectorAccounts(_))
    }

    /// The billing connector account, when the transaction is recorded against one.
    pub fn get_billing_connector_id(
        &self,
    ) -> Option<&common_utils::id_type::MerchantConnectorAccountId> {
        match self {
            Self::ConnectorAccounts(accounts) => Some(&accounts.billing_connector_id),
            Self::ReportedByMerchant { .. } => None,
        }
    }

    /// The payment connector account, when the transaction is recorded against one.
    pub fn get_payment_connector_id(
        &self,
    ) -> Option<&common_utils::id_type::MerchantConnectorAccountId> {
        match self {
            Self::ConnectorAccounts(accounts) => Some(&accounts.payment_connector_id),
            Self::ReportedByMerchant { .. } => None,
        }
    }

    /// The payment connector of the transaction.
    pub fn get_connector(&self) -> String {
        match self {
            Self::ConnectorAccounts(accounts) => accounts.connector.to_string(),
            Self::ReportedByMerchant { connector } => connector.get_name().to_string(),
        }
    }
}

/// Why no retry is scheduled for an invoice whose retries the merchant triggers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryNoRetryReason {
    /// The invoice is charged in full.
    Recovered,
    /// The invoice has used every retry it is allowed.
    RetriesExhausted,
    /// The grace period of the invoice is over, or would be over by the time of the next retry.
    #[serde(alias = "grace_period_exceeded")]
    GracePeriodExpired,
    /// Deprecated, use `hard_decline_limit_exceeded`. The card was hard declined, and the retries
    /// the profile allows after that are used up. No longer given; invoices decided with it keep it.
    #[deprecated(
        note = "use HardDeclineLimitExceeded; kept so invoices decided with it can be read"
    )]
    #[serde(alias = "hard_decline")]
    HardDeclined,
    /// The invoice has more merchant-initiated hard declined transactions than the
    /// `max_hard_decline_retries` of the profile allows.
    HardDeclineLimitExceeded,
    /// The retry algorithm of the profile is `monitoring`, so transactions are only recorded.
    Monitoring,
    /// The invoice is cancelled.
    Cancelled,
    /// The invoice has not reached the `billing_connector_retry_threshold` of the profile. The
    /// merchant's own retries come first, and recovery starts once they reach it.
    BelowRetryThreshold,
}

/// When the merchant should trigger the next retry of an invoice: at `schedule_time`, or not at all
/// when that is `null`, for the given `reason`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RecoveryNextRetry {
    /// Number of the next retry, counted the way the `max_retry_count` of the profile counts them:
    /// the first retry after the original payment is 1.
    pub retry_count: u16,
    /// The time to trigger the retry at, then report its result through the recovery API. `null`
    /// when no retry is scheduled.
    #[schema(value_type = Option<String>, example = "2022-09-10T10:11:12.000Z")]
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    pub schedule_time: Option<PrimitiveDateTime>,
    /// Why no retry is scheduled. `null` when one is.
    #[serde(default)]
    pub reason: Option<RecoveryNoRetryReason>,
}

impl RecoveryNextRetry {
    /// A retry to trigger at `schedule_time`.
    pub fn scheduled(retry_count: u16, schedule_time: PrimitiveDateTime) -> Self {
        Self {
            retry_count,
            schedule_time: Some(schedule_time),
            reason: None,
        }
    }

    /// No retry, for `reason`.
    pub fn not_scheduled(retry_count: u16, reason: RecoveryNoRetryReason) -> Self {
        Self {
            retry_count,
            schedule_time: None,
            reason: Some(reason),
        }
    }
}

/// The recovery state kept on an invoice whose retries the merchant triggers, since no scheduled
/// job holds it between the merchant's reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ExternalTriggerState {
    /// Positions of the static retry ladder the invoice has used.
    pub consumed_ladder_rungs: u32,
    /// What the merchant was last told to do.
    pub next_retry: RecoveryNextRetry,
    /// Id of the recovery request this state was last saved for, so a re-run of that request is
    /// recognised.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_recovery_request_id: Option<String>,
    /// When the transaction this state was last saved for was made. A transaction made before it is
    /// out of date and only recorded.
    #[schema(value_type = Option<String>, example = "2022-09-10T10:11:12.000Z")]
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "common_utils::custom_serde::iso8601::option"
    )]
    pub last_transaction_created_at: Option<PrimitiveDateTime>,
    /// A/B arm whose time `next_retry` is, recorded on the attempt that retry makes: `null` when the
    /// decision ran outside A/B routing or the fallback ladder chose the time, and absent on a state
    /// saved before the arm was kept.
    #[schema(value_type = Option<RevenueRecoveryABAlgorithm>, example = "adaptive_retry")]
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_present"
    )]
    pub next_retry_algorithm: Option<Option<enums::RevenueRecoveryABAlgorithm>>,
}

/// Reads a field that may be absent, `null` or a value as `None`, `Some(None)` or `Some(Some(_))`.
fn deserialize_present<'de, D, T>(
    deserializer: D,
) -> core::result::Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

/// Billing Descriptor information to be sent to the payment gateway
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema)]
#[cfg_attr(feature = "diesel", derive(AsExpression, FromSqlRow))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
pub struct BillingDescriptor {
    /// The business name to show on the customer's card statement.
    #[schema(value_type = Option<String>, example = "The Online Retailer")]
    pub name: Option<Secret<String>>,
    /// The city to show on the customer's card statement.
    #[schema(value_type = Option<String>, example = "San Francisco")]
    pub city: Option<Secret<String>>,
    /// The phone number to show on the customer's card statement.
    #[schema(value_type = Option<String>, example = "9123456789")]
    pub phone: Option<Secret<String>>,
    /// A short description of the payment to show on the customer's card statement.
    pub statement_descriptor: Option<String>,
    /// Concatenated with the prefix (shortened descriptor) or statement descriptor that’s set on the account to form the complete statement descriptor.
    pub statement_descriptor_suffix: Option<String>,
    /// A reference to be shown on billing description
    pub reference: Option<String>,
}

#[cfg(feature = "diesel")]
impl_to_sql_from_sql_json!(BillingDescriptor);

///  Information identifying partner / external platform details
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema)]
#[cfg_attr(feature = "diesel", derive(AsExpression, FromSqlRow))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
pub struct PartnerApplicationDetails {
    /// Name of the partner/external platform
    #[schema(value_type = Option<String>)]
    pub name: Option<String>,
    /// Version of the partner/external platform
    #[schema(value_type = Option<String>, example = "1.0.0")]
    pub version: Option<String>,
    /// The integrator of the partner platform. Sent to Adyen as `applicationInfo.externalPlatform.integrator`. Checkout.com uses it as `udf5` when `name` isn't set.
    #[schema(value_type = Option<String>)]
    pub integrator: Option<String>,
}
#[cfg(feature = "diesel")]
impl_to_sql_from_sql_json!(PartnerApplicationDetails);

///  Information identifying merchant details
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema)]
#[cfg_attr(feature = "diesel", derive(AsExpression, FromSqlRow))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
pub struct MerchantApplicationDetails {
    /// Name of the merchant application
    #[schema(value_type = Option<String>)]
    pub name: Option<String>,
    /// Version of the merchant application
    #[schema(value_type = Option<String>)]
    pub version: Option<String>,
}
#[cfg(feature = "diesel")]
impl_to_sql_from_sql_json!(MerchantApplicationDetails);

/// Information identifying partner and merchant application initiating the request
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, ToSchema)]
#[cfg_attr(feature = "diesel", derive(AsExpression, FromSqlRow))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
pub struct PartnerMerchantIdentifierDetails {
    ///  Information identifying partner/external platform details
    #[schema(value_type = Option<PartnerApplicationDetails>)]
    pub partner_details: Option<PartnerApplicationDetails>,
    ///  Information identifying merchant details
    #[schema(value_type = Option<MerchantApplicationDetails>)]
    pub merchant_details: Option<MerchantApplicationDetails>,
}

#[cfg(feature = "diesel")]
impl_to_sql_from_sql_json!(PartnerMerchantIdentifierDetails);

/// Additional metadata for payment intent state containing refunded and disputed amounts
#[derive(Default, Serialize, Deserialize, Debug, Clone, PartialEq, Eq, utoipa::ToSchema)]
#[cfg_attr(feature = "diesel", derive(AsExpression, FromSqlRow))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
pub struct PaymentIntentStateMetadata {
    /// Shows up the total refunded amount for a payment
    pub total_refunded_amount: Option<MinorUnit>,
    /// Shows up the total disputed amount across all disputes for a particular payment
    pub total_disputed_amount: Option<MinorUnit>,
    /// Post capture void response details
    pub post_capture_void: Option<PostCaptureVoidResponse>,
}

/// Additional metadata for payment intent state containing refunded and disputed amounts
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, utoipa::ToSchema)]
#[cfg_attr(feature = "diesel", derive(AsExpression, FromSqlRow))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
pub struct PostCaptureVoidResponse {
    /// Status of post capture void
    #[schema(value_type = PostCaptureVoidStatus)]
    pub status: enums::PostCaptureVoidStatus,
    /// Connector reference id for post capture void
    pub connector_reference_id: Option<String>,
    /// Description or message related to the post capture void
    pub description: Option<String>,
    /// Timestamp when the post capture void was last updated
    pub updated_at: PrimitiveDateTime,
}

impl PaymentIntentStateMetadata {
    /// Builder method to set total_refunded_amount
    pub fn with_total_refunded_amount(mut self, amount: MinorUnit) -> Self {
        self.total_refunded_amount = Some(amount);
        self
    }
    /// Builder method to set total_disputed_amount
    pub fn with_total_disputed_amount(mut self, amount: MinorUnit) -> Self {
        self.total_disputed_amount = Some(amount);
        self
    }
    /// Get the blocked amount which is the sum of total disputed and total refunded amounts
    pub fn get_blocked_amount(self) -> MinorUnit {
        let blocked_amount = self
            .total_disputed_amount
            .unwrap_or(MinorUnit::zero())
            .get_amount_as_i64()
            + self
                .total_refunded_amount
                .unwrap_or(MinorUnit::zero())
                .get_amount_as_i64();

        MinorUnit::new(blocked_amount)
    }

    /// Check if post capture void is pending for the payment intent
    pub fn is_post_capture_void_pending(&self) -> bool {
        matches!(
            self.post_capture_void
                .as_ref()
                .map(|post_capture_void| post_capture_void.status),
            Some(common_enums::PostCaptureVoidStatus::Pending)
        )
    }

    /// Check if post capture void is issued for the payment intent
    pub fn is_post_capture_void_issued(&self) -> bool {
        self.is_post_capture_void_pending() || self.is_post_capture_void_successful()
    }

    /// Check if post capture void is applied for the payment intent
    pub fn is_post_capture_void_successful(&self) -> bool {
        matches!(
            self.post_capture_void
                .as_ref()
                .map(|post_capture_void| post_capture_void.status),
            Some(common_enums::PostCaptureVoidStatus::Succeeded)
        )
    }

    /// Builder method to set post_capture_void data
    pub fn set_post_capture_void_data(
        mut self,
        post_capture_void_data: PostCaptureVoidData,
    ) -> Self {
        self.post_capture_void = Some(PostCaptureVoidResponse {
            status: post_capture_void_data.status,
            connector_reference_id: post_capture_void_data.connector_reference_id,
            description: post_capture_void_data.description,
            updated_at: date_time::now(),
        });
        self
    }

    /// Get the connector reference ID for post capture void transaction if it exists
    pub fn get_connector_post_capture_void_transaction_id(&self) -> Option<String> {
        self.post_capture_void
            .as_ref()
            .and_then(|post_capture_void| post_capture_void.connector_reference_id.clone())
    }
}

#[cfg(feature = "diesel")]
common_utils::impl_to_sql_from_sql_json!(PaymentIntentStateMetadata);

/// List of custom T&C messages grouped by payment method
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PaymentMethodsConfig(
    #[schema(example = json!([
        {
            "payment_method": "card",
            "payment_method_types": [
                {
                    "payment_method_type": "credit",
                    "message": {
                        "value": "I authorize this payment",
                        "display_mode": "default_sdk_message"
                    }
                }
            ]
        }
    ]))]
    pub Vec<PaymentMethodConfig>,
);

/// Custom T&C messages for a specific payment method
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PaymentMethodConfig {
    /// The payment method, for example `card`.
    #[schema(value_type = PaymentMethod, example = "card")]
    pub payment_method: common_enums::PaymentMethod,

    /// Custom messages for each payment method type.
    #[schema(example = json!([
        {
            "payment_method_type": "credit",
            "message": {
                "value": "Sample message",
                "display_mode": "custom"
            }
        }
    ]))]
    #[schema(value_type = Vec<CustomTerms>)]
    pub payment_method_types: Vec<CustomTerms>,
}

/// Custom T&C message for a specific payment method type
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct CustomTerms {
    /// Payment Method Type
    #[schema(value_type = PaymentMethodType, example = "sepa")]
    pub payment_method_type: common_enums::PaymentMethodType,

    /// The message to be shown
    #[schema(value_type = CustomMessage)]
    pub message: CustomMessage,
}

/// Custom T&C message content and display mode
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct CustomMessage {
    /// The text to be shown per payment method type
    #[schema(value_type = String, example = "I authorize Novalnet AG to debit my account.")]
    pub value: String,

    /// The display mode for terms and conditions
    #[schema(value_type = SdkDisplayMode , example = "custom")]
    #[serde(default)]
    pub display_mode: SdkDisplayMode,
}

/// Display mode options for controlling how messages are shown.
#[derive(Default, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SdkDisplayMode {
    /// Display the default terms and conditions in sdk
    #[default]
    DefaultSdkMessage,
    /// Display the custom configured by the merchant
    CustomMessage,
    /// No terms and conditions to be shown
    Hidden,
}

impl PaymentMethodsConfig {
    /// Validation function for custom terms and conditions
    pub fn validate(&self) -> Result<(), errors::ValidationError> {
        for pm_config in &self.0 {
            let parent_pm = pm_config.payment_method;

            for pm_type_config in &pm_config.payment_method_types {
                let pm_type = pm_type_config.payment_method_type;

                // Check if the payment_method_type belongs to the parent payment_method
                if common_enums::PaymentMethod::from(pm_type) != parent_pm {
                    return Err(errors::ValidationError::InvalidValue {
                        message: "Payment Method Type '{pm_type}' does not belong to Payment Method '{parent_pm}'".to_string(),
                    }
                    .into());
                }
            }
        }
        Ok(())
    }
}

/// Interac Customer Information Details
#[derive(Debug, Clone, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema)]
pub struct InteracCustomerInfoDetails {
    /// Customer Name
    #[schema(value_type = Option<String>)]
    pub customer_name: Option<Secret<String>>,
    /// Customer Email
    #[schema(value_type = Option<String>)]
    pub customer_email: Option<pii::Email>,
    /// Customer Phone Number
    #[schema(value_type = Option<String>)]
    pub customer_phone_number: Option<Secret<String>>,
    /// Customer Bank Id
    #[schema(value_type = Option<String>)]
    pub customer_bank_id: Option<Secret<String>>,
    /// Customer Bank Name
    #[schema(value_type = Option<String>)]
    pub customer_bank_name: Option<Secret<String>>,
}

/// Network Transaction ID and Decrypted Wallet Token Details
#[derive(
    Debug, Clone, serde::Serialize, serde::Deserialize, ToSchema, PartialEq, Eq, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct NetworkTransactionIdAndDecryptedWalletTokenDetails {
    /// The account number from the decrypted wallet token. It's sent to the processor in place of the card number.
    #[schema(value_type = String, example = "4604000460040787")]
    #[smithy(value_type = "String")]
    pub decrypted_token: cards::NetworkToken,

    /// The token's expiry month.
    #[schema(value_type = String, example = "05")]
    #[smithy(value_type = "String")]
    pub token_exp_month: Secret<String>,

    /// The token's expiry year.
    #[schema(value_type = String, example = "30")]
    #[smithy(value_type = "String")]
    pub token_exp_year: Secret<String>,

    /// The cardholder's name.
    #[schema(value_type = String, example = "John Test")]
    #[smithy(value_type = "Option<String>")]
    pub card_holder_name: Option<Secret<String>>,

    /// The network transaction ID provided by the card network during a Customer Initiated Transaction (CIT)
    /// when `setup_future_usage` is set to `off_session`.
    #[schema(value_type = String)]
    #[smithy(value_type = "String")]
    pub network_transaction_id: Secret<String>,

    /// The Mastercard Transaction Link Identifier (TLID) provided by the card network during a CIT (Customer Initiated Transaction),
    /// when `setup_future_usage` is set to `off_session`.
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub transaction_link_id: Option<String>,

    /// The Electronic Commerce Indicator (ECI) for the card.
    pub eci: Option<String>,

    /// Source of the token
    #[schema(value_type = Option<TokenSource>, example = "googlepay")]
    pub token_source: Option<TokenSource>,

    /// The network that facilitates payment card transactions
    #[schema(value_type = Option<CardNetwork>)]
    #[smithy(value_type = "Option<CardNetwork>")]
    pub card_network: Option<enums::CardNetwork>,

    /// Identifier of the device that generated the token
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub device_manufacturer_identifier: Option<Secret<String>>,
}

/// Billing frequency for a card installment plan
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, ToSchema, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum BillingFrequency {
    /// Monthly billing
    Month,
}

/// A non-empty list of unique installment counts.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq)]
#[serde(try_from = "Vec<NonZeroU8>")]
pub struct InstallmentCounts(Vec<NonZeroU8>);

impl InstallmentCounts {
    /// Check if this `InstallmentCounts` contains the given count.
    pub fn contains(&self, count: NonZeroU8) -> bool {
        self.0.contains(&count)
    }

    /// Returns a slice of the installment counts.
    pub fn as_slice(&self) -> &[NonZeroU8] {
        &self.0
    }

    fn validate_not_empty(counts: &[NonZeroU8]) -> Result<(), errors::ValidationError> {
        (!counts.is_empty()).then_some(()).ok_or_else(|| {
            error_stack::report!(errors::ValidationError::InvalidValue {
                message: "number_of_installments must not be empty.".to_string(),
            })
        })
    }

    fn validate_unique(counts: &[NonZeroU8]) -> Result<(), errors::ValidationError> {
        counts
            .iter()
            .try_fold(HashSet::new(), |mut seen, &n| {
                seen.insert(n).then_some(seen).ok_or_else(|| {
                    error_stack::report!(errors::ValidationError::InvalidValue {
                        message: "number_of_installments must contain unique values.".to_string(),
                    })
                })
            })
            .map(|_| ())
    }
}

impl TryFrom<Vec<NonZeroU8>> for InstallmentCounts {
    type Error = Report<errors::ValidationError>;

    fn try_from(counts: Vec<NonZeroU8>) -> Result<Self, errors::ValidationError> {
        Self::validate_not_empty(&counts)?;
        Self::validate_unique(&counts)?;
        Ok(Self(counts))
    }
}

/// An interest rate with at most 2 decimal places.
/// Serializes and deserializes as a plain float (e.g. `2.5`).
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize, PartialEq)]
#[serde(try_from = "f64")]
pub struct InstallmentInterestRate(f64);

impl InstallmentInterestRate {
    /// Calculate the total EMI interest for a given principal and number of installments
    pub fn calculate_emi_interest(
        &self,
        amount: MinorUnit,
        number_of_installments: NonZeroU8,
    ) -> errors::CustomResult<MinorUnit, errors::InstallmentInterestRateError> {
        let amount_decimal = Decimal::from_i64(amount.get_amount_as_i64())
            .ok_or(errors::InstallmentInterestRateError::UnableToApplyInterestRate)
            .map_err(Report::from)
            .attach_printable("Failed to convert amount to decimal")?;

        let rate_decimal = Decimal::from_f64(self.0 / PERCENTAGE_BASE)
            .ok_or(errors::InstallmentInterestRateError::UnableToApplyInterestRate)
            .map_err(Report::from)
            .attach_printable("Failed to convert interest rate to decimal")?;

        let n_decimal = Decimal::from_u8(u8::from(number_of_installments))
            .ok_or(errors::InstallmentInterestRateError::UnableToApplyInterestRate)
            .map_err(Report::from)
            .attach_printable("Failed to convert number of installments to decimal")?;
        // Formula: Total Interest = (EMI × n) - P
        // where:
        //   EMI = (P × r × (1 + r)^n) / ((1 + r)^n - 1)
        //   P = principal amount
        //   r = interest rate
        //   n = number of installments
        let total_interest = if rate_decimal.is_zero() {
            Decimal::ZERO
        } else {
            let one = Decimal::ONE;
            let factor = (one + rate_decimal).powd(n_decimal);
            let emi = (amount_decimal * rate_decimal * factor) / (factor - one);
            emi * n_decimal - amount_decimal
        };
        // - ceil() ensures merchant always receives at least the calculated interest
        let result = total_interest
            .ceil()
            .to_i64()
            .ok_or(errors::InstallmentInterestRateError::UnableToApplyInterestRate)
            .map_err(Report::from)
            .attach_printable("Failed to convert interest result to i64")?;

        Ok(MinorUnit::new(result))
    }

    fn is_valid_precision_length(value: &str) -> bool {
        if value.contains('.') {
            // if string has '.' then take the decimal part and verify precision length
            match value.split('.').next_back() {
                Some(decimal_part) => {
                    decimal_part.trim_end_matches('0').len()
                        <= usize::from(consts::INSTALLMENT_INTEREST_RATE_PRECISION_LENGTH)
                }
                // will never be None
                None => false,
            }
        } else {
            // if there is no '.' then it is a whole number with no decimal part. So return true
            true
        }
    }

    fn is_non_negative(rate: f64) -> bool {
        rate >= 0.0
    }
}

impl TryFrom<f64> for InstallmentInterestRate {
    type Error = Report<errors::ValidationError>;

    fn try_from(rate: f64) -> Result<Self, errors::ValidationError> {
        Self::is_non_negative(rate).then_some(()).ok_or_else(|| {
            error_stack::report!(errors::ValidationError::InvalidValue {
                message: "interest_rate must not be negative.".to_string(),
            })
        })?;
        Self::is_valid_precision_length(&rate.to_string())
            .then_some(Self(rate))
            .ok_or_else(|| {
                error_stack::report!(errors::ValidationError::InvalidValue {
                    message: "interest_rate must have at most 2 decimal places.".to_string(),
                })
            })
    }
}

/// A single installment plan option accepted in request payloads
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, ToSchema, PartialEq)]
pub struct InstallmentOptionData {
    /// Number of installments (e.g., [3, 6, 12])
    #[schema(value_type = Vec<u8>)]
    pub number_of_installments: InstallmentCounts,
    /// Billing frequency for each installment cycle
    pub billing_frequency: BillingFrequency,
    /// Interest rate per installment as a percentage max 2 decimal places
    #[schema(value_type = f64)]
    pub interest_rate: InstallmentInterestRate,
}

/// A validated list of installment entries with no duplicate counts per billing frequency.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq)]
#[serde(try_from = "Vec<InstallmentOptionData>")]
pub struct InstallmentEntries(Vec<InstallmentOptionData>);

impl InstallmentEntries {
    /// Validates that no installment count appears more than once for the same billing frequency
    /// across all entries.
    /// Uses two nested `try_fold`s because the data is two-dimensional:
    /// - The **outer** `try_fold` iterates over each `InstallmentOptionData` entry, carrying a
    ///   `HashMap<BillingFrequency, HashSet<count>>` as the accumulator to track all counts seen
    ///   so far grouped by frequency.
    /// - The **inner** `try_fold` iterates over the `number_of_installments` vec within a single
    ///   entry, attempting to insert each count into the set for its frequency. If `insert` returns
    ///   `false` (count already present), it short-circuits with a validation error.
    fn validate_no_duplicate_counts_per_frequency(
        installments: &[InstallmentOptionData],
    ) -> Result<(), errors::ValidationError> {
        installments
            .iter()
            .try_fold(
                HashMap::<&BillingFrequency, HashSet<NonZeroU8>>::new(),
                |mut seen, entry| {
                    entry
                        .number_of_installments
                        .as_slice()
                        .iter()
                        .try_fold(&mut seen, |seen, &count| {
                            seen.entry(&entry.billing_frequency)
                                .or_default()
                                .insert(count)
                                .then_some(seen)
                                .ok_or_else(|| {
                                    error_stack::report!(
                                        errors::ValidationError::InvalidValue {
                                            message: format!(
                                                "installment count {count} appears in multiple entries with the same billing frequency."
                                            ),
                                        }
                                    )
                                })
                        })?;
                    Ok(seen)
                },
            )
            .map(|_| ())
    }
}

impl TryFrom<Vec<InstallmentOptionData>> for InstallmentEntries {
    type Error = Report<errors::ValidationError>;

    fn try_from(entries: Vec<InstallmentOptionData>) -> Result<Self, errors::ValidationError> {
        Self::validate_no_duplicate_counts_per_frequency(&entries)?;
        Ok(Self(entries))
    }
}

impl std::ops::Deref for InstallmentEntries {
    type Target = Vec<InstallmentOptionData>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl IntoIterator for InstallmentEntries {
    type Item = InstallmentOptionData;
    type IntoIter = std::vec::IntoIter<InstallmentOptionData>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

/// Installment options grouped by payment method
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, ToSchema, PartialEq)]
pub struct InstallmentOption {
    /// Payment method for which these installment plans apply (e.g., "card")
    #[schema(value_type = PaymentMethod)]
    pub payment_method: common_enums::PaymentMethod,
    /// List of available installment configurations
    #[schema(value_type = Vec<InstallmentOptionData>)]
    pub installments: InstallmentEntries,
}

/// A list of installment options stored as a single JSONB column value.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, ToSchema, PartialEq)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
pub struct InstallmentOptions(pub Vec<InstallmentOption>);
#[cfg(feature = "diesel")]
impl_to_sql_from_sql_json!(InstallmentOptions);

/// Installment selection made by the customer during payment confirmation.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, ToSchema, PartialEq, Eq)]
#[cfg_attr(feature = "diesel", derive(FromSqlRow, AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
pub struct InstallmentData {
    /// Number of installments chosen by the customer
    #[schema(value_type = u8)]
    pub number_of_installments: NonZeroU8,
    /// Billing frequency for the chosen installment plan
    pub billing_frequency: BillingFrequency,
    /// Total interest amount applied for this installment plan
    pub installment_interest: Option<MinorUnit>,
}
#[cfg(feature = "diesel")]
impl_to_sql_from_sql_json!(InstallmentData);

#[derive(
    Debug, Clone, serde::Serialize, serde::Deserialize, ToSchema, PartialEq, Eq, SmithyModel,
)]
#[schema(example = "google_pay")]
#[serde(rename_all = "snake_case")]
/// The wallet that issued the token: `google_pay` or `apple_pay`.
pub enum TokenSource {
    /// Google Pay
    GooglePay,
    /// Apple Pay
    ApplePay,
}

/// Connector error details shared by surcharge responses, cached quotes, and stored attempts.
#[derive(
    Clone,
    Debug,
    Default,
    PartialEq,
    Eq,
    serde::Deserialize,
    serde::Serialize,
    ToSchema,
    smithy::SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct SurchargeErrorDetails {
    /// Connector error code when the external calculation failed.
    #[schema(example = "INVALID_NICN")]
    pub error_code: Option<String>,
    /// Connector error message when the external calculation failed.
    #[schema(example = "Card BIN is invalid")]
    pub error_message: Option<String>,
    /// Connector reason for a failed calculation.
    pub error_reason: Option<String>,
}

/// External surcharge details from InterPayments (stored as JSONB)
#[derive(Clone, Debug, serde::Deserialize, Eq, ToSchema, PartialEq, serde::Serialize)]
#[cfg_attr(feature = "diesel", derive(diesel::AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
pub struct ExternalSurchargeDetails {
    /// sTxId from InterPayments (the last one received before confirm)
    pub external_surcharge_id: String,
    /// Surcharge amount in minor units
    pub external_surcharge_amount: MinorUnit,
    /// Surcharge percentage returned by the connector (e.g. InterPayments), if provided.
    /// Stored as a `Decimal` so the enclosing attempt model can keep deriving `Eq`.
    #[schema(value_type = Option<f64>)]
    pub surcharge_percentage: Option<Decimal>,
    /// Whether /v1/ch/sale has been successfully called
    pub sale_notified: bool,
    /// Connector error details when the calculation failed; null on success.
    #[serde(default)]
    pub error_details: Option<SurchargeErrorDetails>,
}

impl ExternalSurchargeDetails {
    /// Whether any connector error details are present.
    pub fn has_error(&self) -> bool {
        self.error_details.is_some()
    }

    /// Connector ID only when a successful calculation can be notified or reused.
    pub fn usable_connector_id(&self) -> Option<&str> {
        match self {
            details
                if !details.has_error()
                    && !details.external_surcharge_id.is_empty()
                    && details.external_surcharge_id != crate::consts::NO_SURCHARGE_ID_FOUND =>
            {
                Some(details.external_surcharge_id.as_str())
            }
            _ => None,
        }
    }

    /// Convert an `f64` surcharge percentage (as produced by the surcharge connector) into the
    /// `Decimal` representation stored on the attempt. Returns `None` for `None`/non-finite input.
    pub fn decimal_percentage_from_f64(value: Option<f64>) -> Option<Decimal> {
        value.and_then(Decimal::from_f64)
    }

    /// The surcharge percentage as an `f64` for API responses, if present.
    pub fn surcharge_percentage_as_f64(&self) -> Option<f64> {
        self.surcharge_percentage.and_then(|value| value.to_f64())
    }
}

#[cfg(feature = "diesel")]
impl_to_sql_from_sql_json!(ExternalSurchargeDetails);

/// Applied-offer details from Offer Engine `/apply`, persisted on `payment_attempt`
/// as JSONB. Versioned (tagged by `version`) for forward-compatible schema evolution.
#[derive(Clone, Debug, serde::Deserialize, Eq, ToSchema, PartialEq, serde::Serialize)]
#[cfg_attr(feature = "diesel", derive(diesel::AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
#[serde(tag = "version", rename_all = "snake_case")]
pub enum AppliedOfferDetails {
    /// Version 1 of the applied-offer details.
    V1(AppliedOfferDetailsV1),
}

impl AppliedOfferDetails {
    /// Borrow the inner current-version details.
    pub fn inner(&self) -> &AppliedOfferDetailsV1 {
        match self {
            Self::V1(details) => details,
        }
    }

    /// Consume into the inner current-version details.
    pub fn into_inner(self) -> AppliedOfferDetailsV1 {
        match self {
            Self::V1(details) => details,
        }
    }
}

/// Version 1 of the applied-offer details.
#[derive(Clone, Debug, serde::Deserialize, Eq, ToSchema, PartialEq, serde::Serialize)]
pub struct AppliedOfferDetailsV1 {
    /// Quote id issued at eligibility and echoed back at confirm to apply this offer
    pub offer_quote_id: String,
    /// Offer Engine merchant id the offer was applied under
    pub offer_engine_merchant_id: String,
    /// Offer Engine transaction id (the Hyperswitch payment attempt id used at `/apply`)
    pub offer_engine_txn_id: String,
    /// Offer Engine offer id that was applied
    pub offer_id: String,
    /// Charge-reducing offer amount in minor units
    pub offer_amount: MinorUnit,
    /// Currency of the applied offer amount
    #[schema(value_type = Currency, example = "USD")]
    pub currency: enums::Currency,
}

#[cfg(feature = "diesel")]
impl_to_sql_from_sql_json!(AppliedOfferDetails);

/// Values the router applied to a payment attempt in place of what was requested (stored as JSONB)
#[derive(Clone, Debug, serde::Deserialize, Eq, PartialEq, serde::Serialize)]
#[cfg_attr(feature = "diesel", derive(diesel::AsExpression))]
#[cfg_attr(feature = "diesel", diesel(sql_type = Jsonb))]
pub struct AppliedOverrides {
    /// Capture method actually sent to the connector for this attempt
    pub capture_method_applied: Option<enums::CaptureMethod>,
}

#[cfg(feature = "diesel")]
impl_to_sql_from_sql_json!(AppliedOverrides);
