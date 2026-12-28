#[cfg(any(feature = "v1", feature = "v2"))]
use std::fmt;
use std::{
    collections::{HashMap, HashSet},
    num::{NonZeroI64, NonZeroU8},
};
pub mod additional_info;
pub mod google_pay_mit;
pub mod recipient;
pub mod trait_impls;
use cards::{CardBin, CardNumber, NetworkToken};
#[cfg(feature = "v2")]
use common_enums::enums::PaymentConnectorTransmission;
#[cfg(feature = "v1")]
pub use common_enums::FingerprintType;
use common_enums::{self, GooglePayCardFundingSource, ProductType};
pub use common_types::payments::{CaptureFeatureMetadata, MultiCurrencyProcessingAmountData};
#[cfg(feature = "v1")]
use common_types::primitive_wrappers::{
    ExtendedAuthorizationAppliedBool, RequestExtendedAuthorizationBool,
};
use common_types::{
    customers::DocumentKind, payments as common_payments_types, primitive_wrappers,
};
use common_utils::{
    consts::DISCOUNT_PERCENTAGE_PRECISION_LENGTH,
    crypto,
    errors::ValidationError,
    ext_traits::{ConfigExt, Encode, SecretStringExt, ValueExt},
    hashing::HashedString,
    id_type,
    new_type::MaskedBankAccount,
    pii::{self, Email},
    types::{
        AmountConvertor, MinorUnit, Percentage, ScalarPercentage, SemanticVersion, StringMajorUnit,
        TimeRange,
    },
};
use error_stack::ResultExt;

pub use self::{
    google_pay_mit::{
        GpayDeferredTransactionInfo, GpayMitTransactionInfo, GpayRecurrenceItem,
        GpayRecurringTransactionInfo,
    },
    recipient::{
        MaskedRecipientAccount, MaskedRecipientBankAccount, MaskedRecipientDetails,
        RecipientAccount, RecipientBankAccount, RecipientDetails,
    },
};
use crate::{
    customers::CustomerDocumentDetails,
    sender::{SenderDetails, SenderDetailsResponse},
};

#[cfg(any(feature = "v1", feature = "v2"))]
pub(crate) fn parse_comma_separated<'de, D, T>(v: D) -> Result<Option<Vec<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: std::str::FromStr,
    <T as std::str::FromStr>::Err: fmt::Debug + fmt::Display + std::error::Error,
{
    let opt_str: Option<String> = Option::deserialize(v)?;
    match opt_str {
        Some(s) if s.is_empty() => Ok(None),
        Some(s) => {
            // Estimate capacity based on comma count
            let capacity = s.matches(',').count() + 1;
            let mut result = Vec::with_capacity(capacity);

            for item in s.split(',') {
                let trimmed_item = item.trim();
                if !trimmed_item.is_empty() {
                    let parsed_item = trimmed_item.parse::<T>().map_err(|e| {
                        <D::Error as de::Error>::custom(format!(
                            "Invalid value '{trimmed_item}': {e}"
                        ))
                    })?;
                    result.push(parsed_item);
                }
            }
            Ok(Some(result))
        }
        None => Ok(None),
    }
}
pub use common_types::payments::PhoneDetails;
#[cfg(feature = "v1")]
use hyperswitch_masking::ExposeInterface;
use hyperswitch_masking::{PeekInterface, Secret, WithType};
use router_derive::Setter;
#[cfg(any(feature = "v1", feature = "v2"))]
use serde::{de, Deserializer};
use serde::{ser::Serializer, Deserialize, Serialize};
use smithy::SmithyModel;
use strum::Display;
use time::{Date, PrimitiveDateTime};
use url::Url;
use utoipa::ToSchema;

#[cfg(all(feature = "v1", feature = "errors"))]
use crate::errors::types::ErrorResponse;
#[cfg(feature = "v2")]
use crate::mandates;
#[cfg(feature = "v2")]
use crate::types;
use crate::{
    admin::{self, MerchantConnectorInfo},
    enums as api_enums,
    mandates::{
        NetworkTransactionIdAndCardDetails, NetworkTransactionIdAndNetworkTokenDetails,
        RecurringDetails,
    },
    payment_methods,
    payments::additional_info::{
        BankDebitAdditionalData, BankRedirectDetails, BankTransferAdditionalData,
        CardTokenAdditionalData, GiftCardAdditionalData, PaypalWalletAdditionalData,
        UpiAdditionalData, WalletAdditionalDataForCard,
    },
    platform,
};
#[cfg(feature = "v1")]
use crate::{disputes, refunds, ValidateFieldAndGet};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PaymentOp {
    Create,
    Update,
    Confirm,
}

use crate::enums;
#[derive(serde::Deserialize)]
pub struct BankData {
    pub payment_method_type: api_enums::PaymentMethodType,
    pub code_information: Vec<BankCodeInformation>,
}

#[derive(serde::Deserialize)]
pub struct BankCodeInformation {
    pub bank_name: common_enums::BankNames,
    pub connector_codes: Vec<ConnectorCode>,
}

#[derive(serde::Deserialize)]
pub struct ConnectorCode {
    pub connector: api_enums::Connector,
    pub code: String,
}
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, ToSchema, PartialEq, Eq)]
pub struct BankCodeResponse {
    #[schema(value_type = Vec<BankNames>)]
    pub bank_name: Vec<common_enums::BankNames>,
    pub eligible_connectors: Vec<String>,
}

/// Passing this object creates a new customer or attaches an existing customer to the payment
#[derive(
    Debug, Default, serde::Deserialize, serde::Serialize, Clone, ToSchema, PartialEq, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct CustomerDetails {
    /// The identifier for the customer.
    #[schema(value_type = Option<String>, max_length = 64, min_length = 1, example = "cus_y3oqhf46pyzuxjbcn2giaqnb44")]
    #[smithy(value_type = "Option<String>")]
    pub id: Option<id_type::CustomerId>,

    /// The customer's name.
    #[schema(max_length = 255, value_type = Option<String>, example = "John Doe")]
    #[smithy(value_type = "Option<String>")]
    pub name: Option<Secret<String>>,

    /// The customer's email address.
    #[schema(max_length = 255, value_type = Option<String>, example = "johntest@test.com")]
    #[smithy(value_type = "Option<String>")]
    pub email: Option<Email>,

    /// The customer's phone number.
    #[schema(value_type = Option<String>, max_length = 10, example = "9123456789")]
    #[smithy(value_type = "Option<String>")]
    pub phone: Option<Secret<String>>,

    /// The country code for the customer's phone number
    #[schema(max_length = 2, example = "+1")]
    #[smithy(value_type = "Option<String>")]
    pub phone_country_code: Option<String>,

    /// The tax registration identifier of the customer.
    #[schema(value_type=Option<String>,max_length = 255)]
    #[smithy(value_type = "Option<String>")]
    pub tax_registration_id: Option<Secret<String>>,

    /// Customer’s country-specific identification number and type used for regulatory or tax purposes
    #[schema(value_type = Option<CustomerDocumentDetails>)]
    #[smithy(value_type = "Option<CustomerDocumentDetails>")]
    pub document_details: Option<CustomerDocumentDetails>,

    /// The customer's date of birth.
    #[schema(value_type = Option<Date>, example = "1990-01-31")]
    #[smithy(value_type = "Option<String>")]
    pub date_of_birth: Option<Secret<Date>>,
}

#[cfg(feature = "v1")]
/// Details of customer attached to this payment
#[derive(
    Debug,
    Default,
    serde::Serialize,
    serde::Deserialize,
    Clone,
    ToSchema,
    PartialEq,
    Setter,
    SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct CustomerDetailsResponse {
    /// The identifier for the customer.
    #[schema(value_type = Option<String>, max_length = 64, min_length = 1, example = "cus_y3oqhf46pyzuxjbcn2giaqnb44")]
    #[smithy(value_type = "Option<String>")]
    pub id: Option<id_type::CustomerId>,

    /// The customer's name.
    #[schema(max_length = 255, value_type = Option<String>, example = "John Doe")]
    #[smithy(value_type = "Option<String>")]
    pub name: Option<Secret<String>>,

    /// The customer's email address.
    #[schema(max_length = 255, value_type = Option<String>, example = "johntest@test.com")]
    #[smithy(value_type = "Option<String>")]
    pub email: Option<Email>,

    /// The customer's phone number.
    #[schema(value_type = Option<String>, max_length = 10, example = "9123456789")]
    #[smithy(value_type = "Option<String>")]
    pub phone: Option<Secret<String>>,

    /// The country code for the customer's phone number
    #[schema(max_length = 2, example = "+1")]
    #[smithy(value_type = "Option<String>")]
    pub phone_country_code: Option<String>,

    /// Customer’s country-specific identification number and type used for regulatory or tax purposes
    #[schema(value_type = Option<CustomerDocumentDetails>)]
    #[smithy(value_type = "Option<CustomerDocumentDetails>")]
    pub customer_document_details: Option<CustomerDocumentDetails>,
}

#[cfg(feature = "v2")]
/// Details of customer attached to this payment
#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, ToSchema, PartialEq, Setter)]
pub struct CustomerDetailsResponse {
    /// The customer's name.
    #[schema(max_length = 255, value_type = Option<String>, example = "John Doe")]
    pub name: Option<Secret<String>>,

    /// The customer's email address.
    #[schema(max_length = 255, value_type = Option<String>, example = "johntest@test.com")]
    pub email: Option<Email>,

    /// The customer's phone number.
    #[schema(value_type = Option<String>, max_length = 10, example = "9123456789")]
    pub phone: Option<Secret<String>>,

    /// The country code for the customer's phone number
    #[schema(max_length = 2, example = "+1")]
    pub phone_country_code: Option<String>,
}

// Serialize is required because the api event requires Serialize to be implemented
#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, ToSchema)]
#[serde(deny_unknown_fields)]
#[cfg(feature = "v2")]
pub struct PaymentsCreateIntentRequest {
    /// The amount details for the payment
    pub amount_details: AmountDetails,

    /// Unique identifier for the payment. This ensures idempotency for multiple payments
    /// that have been done by a single merchant.
    #[schema(
        value_type = Option<String>,
        min_length = 30,
        max_length = 30,
        example = "pay_mbabizu24mvu3mela5njyhpit4"
    )]
    pub merchant_reference_id: Option<id_type::PaymentReferenceId>,

    /// The routing algorithm id to be used for the payment
    #[schema(value_type = Option<String>)]
    pub routing_algorithm_id: Option<id_type::RoutingId>,

    #[schema(value_type = Option<CaptureMethod>, example = "automatic")]
    pub capture_method: Option<api_enums::CaptureMethod>,

    #[schema(value_type = Option<AuthenticationType>, example = "no_three_ds", default = "no_three_ds")]
    pub authentication_type: Option<api_enums::AuthenticationType>,

    /// The billing details of the payment. This address will be used for invoicing.
    pub billing: Option<Address>,

    /// Payer details stored with the payment intent; does not create or attach a customer.
    pub customer_details: Option<CustomerDetails>,

    /// The shipping address for the payment
    pub shipping: Option<Address>,

    /// The identifier for the customer
    #[schema(
        min_length = 32,
        max_length = 64,
        example = "0a_cus_01926c58bc6e77c09e809964e72af8c8",
        value_type = String
    )]
    pub customer_id: Option<id_type::GlobalCustomerId>,

    /// Set to `present` to indicate that the customer is in your checkout flow during this payment, and therefore is able to authenticate. This parameter should be `absent` when merchant's doing merchant initiated payments and customer is not present while doing the payment.
    #[schema(example = "present", value_type = Option<PresenceOfCustomerDuringPayment>)]
    pub customer_present: Option<common_enums::PresenceOfCustomerDuringPayment>,

    /// A description for the payment
    #[schema(example = "It's my first payment request", value_type = Option<String>)]
    pub description: Option<types::Description>,

    /// The URL to which you want the user to be redirected after the completion of the payment operation
    #[schema(value_type = Option<String>, example = "https://hyperswitch.io")]
    pub return_url: Option<common_utils::types::Url>,

    #[schema(value_type = Option<FutureUsage>, example = "off_session")]
    pub setup_future_usage: Option<api_enums::FutureUsage>,

    /// Apply MIT exemption for a payment
    #[schema(value_type = Option<MitExemptionRequest>)]
    pub apply_mit_exemption: Option<common_enums::MitExemptionRequest>,

    /// For non-card charges, you can use this value as the complete description that appears on your customers’ statements. Must contain at least one letter, maximum 22 characters.
    #[schema(max_length = 22, example = "Hyperswitch Router", value_type = Option<String>)]
    pub statement_descriptor: Option<common_utils::types::StatementDescriptor>,

    /// Use this object to capture the details about the different products for which the payment is being made. The sum of amount across different products here should be equal to the overall payment amount
    #[schema(value_type = Option<Vec<OrderDetailsWithAmount>>, example = r#"[{
        "product_name": "Apple iPhone 16",
        "quantity": 1,
        "amount" : 69000
        "product_img_link" : "https://dummy-img-link.com"
    }]"#)]
    pub order_details: Option<Vec<OrderDetailsWithAmount>>,

    /// Use this parameter to restrict the Payment Method Types to show for a given PaymentIntent
    #[schema(value_type = Option<Vec<PaymentMethodType>>)]
    pub allowed_payment_method_types: Option<Vec<api_enums::PaymentMethodType>>,

    /// Metadata is useful for storing additional, unstructured information on an object.
    #[schema(value_type = Option<Object>, example = r#"{ "udf1": "some-value", "udf2": "some-value" }"#)]
    pub metadata: Option<untrusted_input::SecretUntrustedJson>,

    /// Some connectors like Airwallex and Noon might require some additional information, find specific details in the child attributes below.
    pub connector_metadata: Option<ConnectorMetadata>,

    /// Additional data that might be required by hyperswitch based on the requested features by the merchants.
    pub feature_metadata: Option<FeatureMetadata>,

    /// Whether to generate the payment link for this payment or not (if applicable)
    #[schema(value_type = Option<EnablePaymentLinkRequest>)]
    pub payment_link_enabled: Option<common_enums::EnablePaymentLinkRequest>,

    /// Configure a custom payment link for the particular payment
    #[schema(value_type = Option<PaymentLinkConfigRequest>)]
    pub payment_link_config: Option<admin::PaymentLinkConfigRequest>,

    ///Request an incremental authorization, i.e., increase the authorized amount on a confirmed payment before you capture it.
    #[schema(value_type = Option<RequestIncrementalAuthorization>)]
    pub request_incremental_authorization: Option<common_enums::RequestIncrementalAuthorization>,

    ///Will be used to expire client secret after certain amount of time to be supplied in seconds, if not sent it will be taken from profile config
    ///(900) for 15 mins
    #[schema(example = 900)]
    pub session_expiry: Option<u32>,

    /// Additional data related to some frm(Fraud Risk Management) connectors
    #[schema(value_type = Option<Object>, example = r#"{ "coverage_request" : "fraud", "fulfillment_method" : "delivery" }"#)]
    pub frm_metadata: Option<untrusted_input::SecretUntrustedJson>,

    /// Whether to perform external authentication (if applicable)
    #[schema(value_type = Option<External3dsAuthenticationRequest>)]
    pub request_external_three_ds_authentication:
        Option<common_enums::External3dsAuthenticationRequest>,

    /// Indicates if 3ds challenge is forced
    pub force_3ds_challenge: Option<bool>,

    /// Merchant connector details used to make payments.
    #[schema(value_type = Option<MerchantConnectorAuthDetails>)]
    pub merchant_connector_details: Option<common_types::domain::MerchantConnectorAuthDetails>,

    /// Allow partial authorization for this payment
    #[schema(value_type = Option<bool>, default = false)]
    pub enable_partial_authorization: Option<primitive_wrappers::EnablePartialAuthorizationBool>,

    /// Indicates whether this payment is an account funded transaction, where funds are pulled
    /// from a card account to fund another account rather than to pay for goods or services.
    #[schema(value_type = Option<bool>, example = true)]
    pub is_account_funded_transaction: Option<bool>,

    /// Details of the party receiving the funds in an account funded transaction.
    #[schema(value_type = Option<RecipientDetails>)]
    pub recipient_details: Option<RecipientDetails>,

    /// Details of the party providing the funds in an account funded transaction.
    #[schema(value_type = Option<SenderDetails>)]
    pub sender_details: Option<SenderDetails>,

    /// Request address verification using the billing address for supported card payments.
    #[schema(default = false, example = true)]
    pub enable_avs_check: Option<bool>,
    /// Request account name verification for supported payments.
    #[schema(default = false, example = true)]
    pub enable_account_name_verification: Option<bool>,

    /// Specifies the category of a Merchant Initiated Transaction (MIT). In the case of MIT, `mit_category` tells what kind of MIT is being processed. In the case of CIT, it tells the future intended MIT type.
    #[schema(value_type = Option<MitCategory>, example = "recurring")]
    pub mit_category: Option<api_enums::MitCategory>,
}
#[cfg(feature = "v2")]
#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, ToSchema)]
pub struct PaymentAttemptListRequest {
    #[schema(value_type = String)]
    pub payment_intent_id: id_type::GlobalPaymentId,
}

#[cfg(feature = "v2")]
#[derive(Debug, serde::Serialize, Clone, ToSchema)]
pub struct PaymentAttemptListResponse {
    pub payment_attempt_list: Vec<PaymentAttemptResponse>,
}
#[cfg(feature = "v2")]
impl PaymentsCreateIntentRequest {
    pub fn get_feature_metadata_as_value(
        &self,
    ) -> common_utils::errors::CustomResult<
        Option<pii::SecretSerdeValue>,
        common_utils::errors::ParsingError,
    > {
        Ok(self
            .feature_metadata
            .as_ref()
            .map(Encode::encode_to_value)
            .transpose()?
            .map(Secret::new))
    }

    pub fn get_connector_metadata_as_value(
        &self,
    ) -> common_utils::errors::CustomResult<
        Option<pii::SecretSerdeValue>,
        common_utils::errors::ParsingError,
    > {
        Ok(self
            .connector_metadata
            .as_ref()
            .map(Encode::encode_to_value)
            .transpose()?
            .map(Secret::new))
    }

    pub fn get_allowed_payment_method_types_as_value(
        &self,
    ) -> common_utils::errors::CustomResult<
        Option<pii::SecretSerdeValue>,
        common_utils::errors::ParsingError,
    > {
        Ok(self
            .allowed_payment_method_types
            .as_ref()
            .map(Encode::encode_to_value)
            .transpose()?
            .map(Secret::new))
    }

    pub fn get_order_details_as_value(
        &self,
    ) -> common_utils::errors::CustomResult<
        Option<Vec<pii::SecretSerdeValue>>,
        common_utils::errors::ParsingError,
    > {
        self.order_details
            .as_ref()
            .map(|od| {
                od.iter()
                    .map(|order| order.encode_to_value().map(Secret::new))
                    .collect::<Result<Vec<_>, _>>()
            })
            .transpose()
    }
}

// This struct is only used internally, not visible in API Reference
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[cfg(feature = "v2")]
pub struct PaymentsGetIntentRequest {
    pub id: id_type::GlobalPaymentId,
}

#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, ToSchema)]
#[serde(deny_unknown_fields)]
#[cfg(feature = "v2")]
pub struct PaymentsUpdateIntentRequest {
    pub amount_details: Option<AmountDetailsUpdate>,

    /// The routing algorithm id to be used for the payment
    #[schema(value_type = Option<String>)]
    pub routing_algorithm_id: Option<id_type::RoutingId>,

    #[schema(value_type = Option<CaptureMethod>, example = "automatic")]
    pub capture_method: Option<api_enums::CaptureMethod>,

    #[schema(value_type = Option<AuthenticationType>, example = "no_three_ds", default = "no_three_ds")]
    pub authentication_type: Option<api_enums::AuthenticationType>,

    /// The billing details of the payment. This address will be used for invoicing.
    pub billing: Option<Address>,

    /// The shipping address for the payment
    pub shipping: Option<Address>,

    /// Set to `present` to indicate that the customer is in your checkout flow during this payment, and therefore is able to authenticate. This parameter should be `absent` when merchant's doing merchant initiated payments and customer is not present while doing the payment.
    #[schema(example = "present", value_type = Option<PresenceOfCustomerDuringPayment>)]
    pub customer_present: Option<common_enums::PresenceOfCustomerDuringPayment>,

    /// A description for the payment
    #[schema(example = "It's my first payment request", value_type = Option<String>)]
    pub description: Option<types::Description>,

    /// The URL to which you want the user to be redirected after the completion of the payment operation
    #[schema(value_type = Option<String>, example = "https://hyperswitch.io")]
    pub return_url: Option<common_utils::types::Url>,

    #[schema(value_type = Option<FutureUsage>, example = "off_session")]
    pub setup_future_usage: Option<api_enums::FutureUsage>,

    /// Apply MIT exemption for a payment
    #[schema(value_type = Option<MitExemptionRequest>)]
    pub apply_mit_exemption: Option<common_enums::MitExemptionRequest>,

    /// For non-card charges, you can use this value as the complete description that appears on your customers’ statements. Must contain at least one letter, maximum 22 characters.
    #[schema(max_length = 22, example = "Hyperswitch Router", value_type = Option<String>)]
    pub statement_descriptor: Option<common_utils::types::StatementDescriptor>,

    /// Use this object to capture the details about the different products for which the payment is being made. The sum of amount across different products here should be equal to the overall payment amount
    #[schema(value_type = Option<Vec<OrderDetailsWithAmount>>, example = r#"[{
        "product_name": "Apple iPhone 16",
        "quantity": 1,
        "amount" : 69000
        "product_img_link" : "https://dummy-img-link.com"
    }]"#)]
    pub order_details: Option<Vec<OrderDetailsWithAmount>>,

    /// Use this parameter to restrict the Payment Method Types to show for a given PaymentIntent
    #[schema(value_type = Option<Vec<PaymentMethodType>>)]
    pub allowed_payment_method_types: Option<Vec<api_enums::PaymentMethodType>>,

    /// Metadata is useful for storing additional, unstructured information on an object. This metadata will override the metadata that was passed in payments
    #[schema(value_type = Option<Object>, example = r#"{ "udf1": "some-value", "udf2": "some-value" }"#)]
    pub metadata: Option<untrusted_input::SecretUntrustedJson>,

    /// Some connectors like Airwallex and Noon might require some additional information, find specific details in the child attributes below.
    #[schema(value_type = Option<ConnectorMetadata>)]
    pub connector_metadata: Option<ConnectorMetadata>,

    /// Additional data that might be required by hyperswitch based on the requested features by the merchants.
    #[schema(value_type = Option<FeatureMetadata>)]
    pub feature_metadata: Option<FeatureMetadata>,

    /// Configure a custom payment link for the particular payment
    #[schema(value_type = Option<PaymentLinkConfigRequest>)]
    pub payment_link_config: Option<admin::PaymentLinkConfigRequest>,

    /// Request an incremental authorization, i.e., increase the authorized amount on a confirmed payment before you capture it.
    #[schema(value_type = Option<RequestIncrementalAuthorization>)]
    pub request_incremental_authorization: Option<common_enums::RequestIncrementalAuthorization>,

    /// Will be used to expire client secret after certain amount of time to be supplied in seconds, if not sent it will be taken from profile config
    ///(900) for 15 mins
    #[schema(value_type = Option<u32>, example = 900)]
    pub session_expiry: Option<u32>,

    /// Additional data related to some frm(Fraud Risk Management) connectors
    #[schema(value_type = Option<Object>, example = r#"{ "coverage_request" : "fraud", "fulfillment_method" : "delivery" }"#)]
    pub frm_metadata: Option<untrusted_input::SecretUntrustedJson>,

    /// Whether to perform external authentication (if applicable)
    #[schema(value_type = Option<External3dsAuthenticationRequest>)]
    pub request_external_three_ds_authentication:
        Option<common_enums::External3dsAuthenticationRequest>,

    #[schema(value_type = Option<UpdateActiveAttempt>)]
    /// Whether to set / unset the active attempt id
    pub set_active_attempt_id: Option<api_enums::UpdateActiveAttempt>,

    /// Allow partial authorization for this payment
    #[schema(value_type = Option<bool>, default = false)]
    pub enable_partial_authorization: Option<primitive_wrappers::EnablePartialAuthorizationBool>,

    /// Indicates whether this payment is an account funded transaction.
    #[schema(value_type = Option<bool>, example = true)]
    pub is_account_funded_transaction: Option<bool>,

    /// Details of the party receiving the funds in an account funded transaction.
    #[schema(value_type = Option<RecipientDetails>)]
    pub recipient_details: Option<RecipientDetails>,

    /// Details of the party providing the funds in an account funded transaction.
    #[schema(value_type = Option<SenderDetails>)]
    pub sender_details: Option<SenderDetails>,

    /// Request address verification using the billing address for supported card payments.
    /// Omit this field on updates or confirmation to preserve the existing setting.
    #[schema(default = false, example = true)]
    pub enable_avs_check: Option<bool>,
    /// Request account name verification for supported payments.
    #[schema(default = false, example = true)]
    pub enable_account_name_verification: Option<bool>,
}

#[cfg(feature = "v2")]
impl PaymentsUpdateIntentRequest {
    pub fn update_feature_metadata_and_active_attempt_with_api(
        feature_metadata: FeatureMetadata,
        set_active_attempt_id: api_enums::UpdateActiveAttempt,
    ) -> Self {
        Self {
            feature_metadata: Some(feature_metadata),
            set_active_attempt_id: Some(set_active_attempt_id),
            amount_details: None,
            routing_algorithm_id: None,
            capture_method: None,
            authentication_type: None,
            billing: None,
            shipping: None,
            customer_present: None,
            description: None,
            return_url: None,
            setup_future_usage: None,
            apply_mit_exemption: None,
            statement_descriptor: None,
            order_details: None,
            allowed_payment_method_types: None,
            metadata: None,
            connector_metadata: None,
            payment_link_config: None,
            request_incremental_authorization: None,
            session_expiry: None,
            frm_metadata: None,
            request_external_three_ds_authentication: None,
            enable_partial_authorization: None,
            is_account_funded_transaction: None,
            recipient_details: None,
            sender_details: None,
            enable_avs_check: None,
            enable_account_name_verification: None,
        }
    }
}

#[derive(Debug, serde::Serialize, Clone, ToSchema)]
#[serde(deny_unknown_fields)]
#[cfg(feature = "v2")]
pub struct PaymentsIntentResponse {
    /// Global Payment Id for the payment
    #[schema(value_type = String)]
    pub id: id_type::GlobalPaymentId,

    /// The status of the payment
    #[schema(value_type = IntentStatus, example = "succeeded")]
    pub status: common_enums::IntentStatus,

    /// The amount details for the payment
    pub amount_details: AmountDetailsResponse,

    /// It's a token used for client side verification.
    #[schema(value_type = String, example = "cs_0195b34da95d75239c6a4bf514458896")]
    pub client_secret: Option<Secret<String>>,

    /// The identifier for the profile. This is inferred from the `x-profile-id` header
    #[schema(value_type = String)]
    pub profile_id: id_type::ProfileId,

    /// Unique identifier for the payment. This ensures idempotency for multiple payments
    /// that have been done by a single merchant.
    #[schema(
        value_type = Option<String>,
        min_length = 30,
        max_length = 30,
        example = "pay_mbabizu24mvu3mela5njyhpit4"
    )]
    pub merchant_reference_id: Option<id_type::PaymentReferenceId>,

    /// The routing algorithm id to be used for the payment
    #[schema(value_type = Option<String>)]
    pub routing_algorithm_id: Option<id_type::RoutingId>,

    #[schema(value_type = CaptureMethod, example = "automatic")]
    pub capture_method: api_enums::CaptureMethod,

    /// The authentication type for the payment
    #[schema(value_type = Option<AuthenticationType>, example = "no_three_ds")]
    pub authentication_type: Option<api_enums::AuthenticationType>,

    /// The billing details of the payment. This address will be used for invoicing.
    #[schema(value_type = Option<Address>)]
    pub billing: Option<Address>,

    /// The shipping address for the payment
    #[schema(value_type = Option<Address>)]
    pub shipping: Option<Address>,

    /// The identifier for the customer
    #[schema(
        min_length = 32,
        max_length = 64,
        example = "0a_cus_01926c58bc6e77c09e809964e72af8c8",
        value_type = String
    )]
    pub customer_id: Option<id_type::GlobalCustomerId>,

    /// Set to `present` to indicate that the customer is in your checkout flow during this payment, and therefore is able to authenticate. This parameter should be `absent` when merchant's doing merchant initiated payments and customer is not present while doing the payment.
    #[schema(example = "present", value_type = PresenceOfCustomerDuringPayment)]
    pub customer_present: common_enums::PresenceOfCustomerDuringPayment,

    /// A description for the payment
    #[schema(example = "It's my first payment request", value_type = Option<String>)]
    pub description: Option<common_utils::types::Description>,

    /// The URL to which you want the user to be redirected after the completion of the payment operation
    #[schema(value_type = Option<String>, example = "https://hyperswitch.io")]
    pub return_url: Option<common_utils::types::Url>,

    #[schema(value_type = FutureUsage, example = "off_session")]
    pub setup_future_usage: api_enums::FutureUsage,

    /// Apply MIT exemption for a payment
    #[schema(value_type = MitExemptionRequest)]
    pub apply_mit_exemption: common_enums::MitExemptionRequest,

    /// For non-card charges, you can use this value as the complete description that appears on your customers’ statements. Must contain at least one letter, maximum 22 characters.
    #[schema(max_length = 22, example = "Hyperswitch Router", value_type = Option<String>)]
    pub statement_descriptor: Option<common_utils::types::StatementDescriptor>,

    /// Use this object to capture the details about the different products for which the payment is being made. The sum of amount across different products here should be equal to the overall payment amount
    #[schema(value_type = Option<Vec<OrderDetailsWithAmount>>, example = r#"[{
        "product_name": "Apple iPhone 16",
        "quantity": 1,
        "amount" : 69000
        "product_img_link" : "https://dummy-img-link.com"
    }]"#)]
    pub order_details: Option<Vec<OrderDetailsWithAmount>>,

    /// Use this parameter to restrict the Payment Method Types to show for a given PaymentIntent
    #[schema(value_type = Option<Vec<PaymentMethodType>>)]
    pub allowed_payment_method_types: Option<Vec<api_enums::PaymentMethodType>>,

    /// Metadata is useful for storing additional, unstructured information on an object.
    #[schema(value_type = Option<Object>, example = r#"{ "udf1": "some-value", "udf2": "some-value" }"#)]
    pub metadata: Option<pii::SecretSerdeValue>,

    /// Some connectors like Airwallex and Noon might require some additional information, find specific details in the child attributes below.
    #[schema(value_type = Option<ConnectorMetadata>)]
    pub connector_metadata: Option<ConnectorMetadata>,

    /// Additional data that might be required by hyperswitch based on the requested features by the merchants.
    #[schema(value_type = Option<FeatureMetadata>)]
    pub feature_metadata: Option<FeatureMetadata>,

    /// Whether to generate the payment link for this payment or not (if applicable)
    #[schema(value_type = EnablePaymentLinkRequest)]
    pub payment_link_enabled: common_enums::EnablePaymentLinkRequest,

    /// Configure a custom payment link for the particular payment
    #[schema(value_type = Option<PaymentLinkConfigRequest>)]
    pub payment_link_config: Option<admin::PaymentLinkConfigRequest>,

    ///Request an incremental authorization, i.e., increase the authorized amount on a confirmed payment before you capture it.
    #[schema(value_type = RequestIncrementalAuthorization)]
    pub request_incremental_authorization: common_enums::RequestIncrementalAuthorization,

    /// Enable split payments, i.e., split the amount between multiple payment methods
    #[schema(value_type = SplitTxnsEnabled, default = "skip")]
    pub split_txns_enabled: common_enums::SplitTxnsEnabled,

    ///Will be used to expire client secret after certain amount of time to be supplied in seconds
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub expires_on: PrimitiveDateTime,

    /// Additional data related to some frm(Fraud Risk Management) connectors
    #[schema(value_type = Option<Object>, example = r#"{ "coverage_request" : "fraud", "fulfillment_method" : "delivery" }"#)]
    pub frm_metadata: Option<pii::SecretSerdeValue>,

    /// Whether to perform external authentication (if applicable)
    #[schema(value_type = External3dsAuthenticationRequest)]
    pub request_external_three_ds_authentication: common_enums::External3dsAuthenticationRequest,

    /// The type of the payment that differentiates between normal and various types of mandate payments
    #[schema(value_type = PaymentType)]
    pub payment_type: api_enums::PaymentType,

    /// Allow partial authorization for this payment
    #[schema(value_type = Option<bool>, default = false)]
    pub enable_partial_authorization: Option<primitive_wrappers::EnablePartialAuthorizationBool>,

    /// Indicates whether this payment is an account funded transaction.
    #[schema(value_type = Option<bool>, example = true)]
    pub is_account_funded_transaction: Option<bool>,

    /// Partially masked details of the party receiving the funds in an account funded transaction.
    #[schema(value_type = Option<MaskedRecipientDetails>)]
    pub recipient_details: Option<MaskedRecipientDetails>,

    /// Partially masked details of the party providing the funds in an account funded
    /// transaction. The sender's date of birth is never returned.
    #[schema(value_type = Option<SenderDetailsResponse>)]
    pub sender_details: Option<SenderDetailsResponse>,

    /// Whether address verification was requested for this payment.
    #[schema(example = true)]
    pub enable_avs_check: Option<bool>,
    /// Whether account name verification was requested for this payment.
    #[schema(example = true)]
    pub enable_account_name_verification: Option<bool>,
}

#[derive(Debug, serde::Serialize, Clone, ToSchema)]
#[serde(deny_unknown_fields)]
#[cfg(feature = "v2")]
pub struct RevenueRecoveryGetIntentResponse {
    /// Global Payment Id for the payment
    #[schema(value_type = String)]
    pub id: id_type::GlobalPaymentId,

    /// The recovery status of the payment
    #[schema(value_type = RecoveryStatus, example = "scheduled")]
    pub status: common_enums::RecoveryStatus,

    /// When to trigger the next retry of the invoice. Sent when the merchant triggers its retries and has reported a transaction made off session with the customer absent.
    #[schema(value_type = Option<RecoveryNextRetry>)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_retry: Option<common_payments_types::RecoveryNextRetry>,

    /// The amount details for the payment
    pub amount_details: AmountDetailsResponse,

    /// It's a token used for client side verification.
    #[schema(value_type = String, example = "cs_0195b34da95d75239c6a4bf514458896")]
    pub client_secret: Option<Secret<String>>,

    /// The identifier for the profile. This is inferred from the `x-profile-id` header
    #[schema(value_type = String)]
    pub profile_id: id_type::ProfileId,

    /// Unique identifier for the payment. This ensures idempotency for multiple payments
    /// that have been done by a single merchant.
    #[schema(
        value_type = Option<String>,
        min_length = 30,
        max_length = 30,
        example = "pay_mbabizu24mvu3mela5njyhpit4"
    )]
    pub merchant_reference_id: Option<id_type::PaymentReferenceId>,

    /// The routing algorithm id to be used for the payment
    #[schema(value_type = Option<String>)]
    pub routing_algorithm_id: Option<id_type::RoutingId>,

    #[schema(value_type = CaptureMethod, example = "automatic")]
    pub capture_method: api_enums::CaptureMethod,

    /// The authentication type for the payment
    #[schema(value_type = Option<AuthenticationType>, example = "no_three_ds")]
    pub authentication_type: Option<api_enums::AuthenticationType>,

    /// The billing details of the payment. This address will be used for invoicing.
    #[schema(value_type = Option<Address>)]
    pub billing: Option<Address>,

    /// The shipping address for the payment
    #[schema(value_type = Option<Address>)]
    pub shipping: Option<Address>,

    /// The identifier for the customer
    #[schema(
        min_length = 32,
        max_length = 64,
        example = "0a_cus_01926c58bc6e77c09e809964e72af8c8",
        value_type = String
    )]
    pub customer_id: Option<id_type::GlobalCustomerId>,

    /// Set to `present` to indicate that the customer is in your checkout flow during this payment, and therefore is able to authenticate. This parameter should be `absent` when merchant's doing merchant initiated payments and customer is not present while doing the payment.
    #[schema(example = "present", value_type = PresenceOfCustomerDuringPayment)]
    pub customer_present: common_enums::PresenceOfCustomerDuringPayment,

    /// A description for the payment
    #[schema(example = "It's my first payment request", value_type = Option<String>)]
    pub description: Option<common_utils::types::Description>,

    /// The URL to which you want the user to be redirected after the completion of the payment operation
    #[schema(value_type = Option<String>, example = "https://hyperswitch.io")]
    pub return_url: Option<common_utils::types::Url>,

    #[schema(value_type = FutureUsage, example = "off_session")]
    pub setup_future_usage: api_enums::FutureUsage,

    /// Apply MIT exemption for a payment
    #[schema(value_type = MitExemptionRequest)]
    pub apply_mit_exemption: common_enums::MitExemptionRequest,

    /// For non-card charges, you can use this value as the complete description that appears on your customers’ statements. Must contain at least one letter, maximum 22 characters.
    #[schema(max_length = 22, example = "Hyperswitch Router", value_type = Option<String>)]
    pub statement_descriptor: Option<common_utils::types::StatementDescriptor>,

    /// Use this object to capture the details about the different products for which the payment is being made. The sum of amount across different products here should be equal to the overall payment amount
    #[schema(value_type = Option<Vec<OrderDetailsWithAmount>>, example = r#"[{
        "product_name": "Apple iPhone 16",
        "quantity": 1,
        "amount" : 69000
        "product_img_link" : "https://dummy-img-link.com"
    }]"#)]
    pub order_details: Option<Vec<OrderDetailsWithAmount>>,

    /// Use this parameter to restrict the Payment Method Types to show for a given PaymentIntent
    #[schema(value_type = Option<Vec<PaymentMethodType>>)]
    pub allowed_payment_method_types: Option<Vec<api_enums::PaymentMethodType>>,

    /// Metadata is useful for storing additional, unstructured information on an object.
    #[schema(value_type = Option<Object>, example = r#"{ "udf1": "some-value", "udf2": "some-value" }"#)]
    pub metadata: Option<pii::SecretSerdeValue>,

    /// Some connectors like Airwallex and Noon might require some additional information, find specific details in the child attributes below.
    #[schema(value_type = Option<ConnectorMetadata>)]
    pub connector_metadata: Option<ConnectorMetadata>,

    /// Additional data that might be required by hyperswitch based on the requested features by the merchants.
    #[schema(value_type = Option<FeatureMetadata>)]
    pub feature_metadata: Option<FeatureMetadata>,

    /// Whether to generate the payment link for this payment or not (if applicable)
    #[schema(value_type = EnablePaymentLinkRequest)]
    pub payment_link_enabled: common_enums::EnablePaymentLinkRequest,

    /// Configure a custom payment link for the particular payment
    #[schema(value_type = Option<PaymentLinkConfigRequest>)]
    pub payment_link_config: Option<admin::PaymentLinkConfigRequest>,

    ///Request an incremental authorization, i.e., increase the authorized amount on a confirmed payment before you capture it.
    #[schema(value_type = RequestIncrementalAuthorization)]
    pub request_incremental_authorization: common_enums::RequestIncrementalAuthorization,

    /// Enable split payments, i.e., split the amount between multiple payment methods
    #[schema(value_type = SplitTxnsEnabled, default = "skip")]
    pub split_txns_enabled: common_enums::SplitTxnsEnabled,

    ///Will be used to expire client secret after certain amount of time to be supplied in seconds
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub expires_on: PrimitiveDateTime,

    /// Additional data related to some frm(Fraud Risk Management) connectors
    #[schema(value_type = Option<Object>, example = r#"{ "coverage_request" : "fraud", "fulfillment_method" : "delivery" }"#)]
    pub frm_metadata: Option<pii::SecretSerdeValue>,

    /// Whether to perform external authentication (if applicable)
    #[schema(value_type = External3dsAuthenticationRequest)]
    pub request_external_three_ds_authentication: common_enums::External3dsAuthenticationRequest,

    /// Allow partial authorization for this payment
    #[schema(value_type = Option<bool>, default = false)]
    pub enable_partial_authorization: Option<primitive_wrappers::EnablePartialAuthorizationBool>,

    /// Number of cards/tokens attached to the connector customer in Redis
    #[schema(value_type = u32, example = 2)]
    pub card_attached: u32,
}

#[cfg(feature = "v2")]
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, ToSchema)]
pub struct AmountDetails {
    /// The payment amount. Amount for the payment in the lowest denomination of the currency, (i.e) in cents for USD denomination, in yen for JPY denomination etc. E.g., Pass 100 to charge $1.00 and 1 for 1¥ since ¥ is a zero-decimal currency. Read more about [the Decimal and Non-Decimal Currencies](https://github.com/juspay/hyperswitch/wiki/Decimal-and-Non%E2%80%90Decimal-Currencies)
    #[schema(value_type = u64, example = 6540)]
    #[serde(default, deserialize_with = "amount::deserialize")]
    order_amount: Amount,
    /// The currency of the order
    #[schema(example = "USD", value_type = Currency)]
    currency: common_enums::Currency,
    /// The shipping cost of the order. This has to be collected from the merchant
    shipping_cost: Option<MinorUnit>,
    /// Tax amount related to the order. This will be calculated by the external tax provider
    order_tax_amount: Option<MinorUnit>,
    /// The action to whether calculate tax by calling external tax provider or not
    #[serde(default)]
    #[schema(value_type = TaxCalculationOverride)]
    skip_external_tax_calculation: common_enums::TaxCalculationOverride,
    /// The action to whether calculate surcharge or not
    #[serde(default)]
    #[schema(value_type = SurchargeCalculationOverride)]
    skip_surcharge_calculation: common_enums::SurchargeCalculationOverride,
    /// The surcharge amount to be added to the order, collected from the merchant
    surcharge_amount: Option<MinorUnit>,
    /// Tax on surcharge amount
    tax_on_surcharge: Option<MinorUnit>,
}

#[cfg(feature = "v2")]
impl AmountDetails {
    pub fn new_for_zero_auth_payment(currency: common_enums::Currency) -> Self {
        Self {
            order_amount: Amount::Zero,
            currency,
            shipping_cost: None,
            order_tax_amount: None,
            skip_external_tax_calculation: common_enums::TaxCalculationOverride::Skip,
            skip_surcharge_calculation: common_enums::SurchargeCalculationOverride::Skip,
            surcharge_amount: None,
            tax_on_surcharge: None,
        }
    }
}

#[cfg(feature = "v2")]
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, ToSchema)]
pub struct AmountDetailsUpdate {
    /// The payment amount. Amount for the payment in the lowest denomination of the currency, (i.e) in cents for USD denomination, in yen for JPY denomination etc. E.g., Pass 100 to charge $1.00 and 1 for 1¥ since ¥ is a zero-decimal currency. Read more about [the Decimal and Non-Decimal Currencies](https://github.com/juspay/hyperswitch/wiki/Decimal-and-Non%E2%80%90Decimal-Currencies)
    #[schema(value_type = Option<u64>, example = 6540)]
    #[serde(default, deserialize_with = "amount::deserialize_option")]
    order_amount: Option<Amount>,
    /// The currency of the order
    #[schema(example = "USD", value_type = Option<Currency>)]
    currency: Option<common_enums::Currency>,
    /// The shipping cost of the order. This has to be collected from the merchant
    shipping_cost: Option<MinorUnit>,
    /// Tax amount related to the order. This will be calculated by the external tax provider
    order_tax_amount: Option<MinorUnit>,
    /// The action to whether calculate tax by calling external tax provider or not
    #[schema(value_type = Option<TaxCalculationOverride>)]
    skip_external_tax_calculation: Option<common_enums::TaxCalculationOverride>,
    /// The action to whether calculate surcharge or not
    #[schema(value_type = Option<SurchargeCalculationOverride>)]
    skip_surcharge_calculation: Option<common_enums::SurchargeCalculationOverride>,
    /// The surcharge amount to be added to the order, collected from the merchant
    surcharge_amount: Option<MinorUnit>,
    /// Tax on surcharge amount
    tax_on_surcharge: Option<MinorUnit>,
}

#[cfg(feature = "v2")]
pub struct AmountDetailsSetter {
    pub order_amount: Amount,
    pub currency: common_enums::Currency,
    pub shipping_cost: Option<MinorUnit>,
    pub order_tax_amount: Option<MinorUnit>,
    pub skip_external_tax_calculation: common_enums::TaxCalculationOverride,
    pub skip_surcharge_calculation: common_enums::SurchargeCalculationOverride,
    pub surcharge_amount: Option<MinorUnit>,
    pub tax_on_surcharge: Option<MinorUnit>,
}

#[cfg(feature = "v2")]
#[derive(Clone, Debug, PartialEq, serde::Serialize, ToSchema)]
pub struct AmountDetailsResponse {
    /// The payment amount. Amount for the payment in the lowest denomination of the currency, (i.e) in cents for USD denomination, in yen for JPY denomination etc. E.g., Pass 100 to charge $1.00 and 1 for 1¥ since ¥ is a zero-decimal currency. Read more about [the Decimal and Non-Decimal Currencies](https://github.com/juspay/hyperswitch/wiki/Decimal-and-Non%E2%80%90Decimal-Currencies)
    #[schema(value_type = u64, example = 6540)]
    pub order_amount: MinorUnit,
    /// The currency of the order
    #[schema(example = "USD", value_type = Currency)]
    pub currency: common_enums::Currency,
    /// The shipping cost of the order. This has to be collected from the merchant
    pub shipping_cost: Option<MinorUnit>,
    /// Tax amount related to the order. This will be calculated by the external tax provider
    pub order_tax_amount: Option<MinorUnit>,
    /// The action to whether calculate tax by calling external tax provider or not
    #[schema(value_type = TaxCalculationOverride)]
    pub external_tax_calculation: common_enums::TaxCalculationOverride,
    /// The action to whether calculate surcharge or not
    #[schema(value_type = SurchargeCalculationOverride)]
    pub surcharge_calculation: common_enums::SurchargeCalculationOverride,
    /// The surcharge amount to be added to the order, collected from the merchant
    pub surcharge_amount: Option<MinorUnit>,
    /// Tax on surcharge amount
    pub tax_on_surcharge: Option<MinorUnit>,
    /// The total amount captured for the order. This is the sum of all the captured amounts for the order.
    /// For automatic captures, this will be the same as net amount for the order
    pub amount_captured: Option<MinorUnit>,
}

#[cfg(feature = "v2")]
#[derive(Clone, Debug, PartialEq, serde::Serialize, ToSchema)]
pub struct PaymentAmountDetailsResponse {
    /// The payment amount. Amount for the payment in the lowest denomination of the currency, (i.e) in cents for USD denomination, in yen for JPY denomination etc. E.g., Pass 100 to charge $1.00 and 1 for 1¥ since ¥ is a zero-decimal currency. Read more about [the Decimal and Non-Decimal Currencies](https://github.com/juspay/hyperswitch/wiki/Decimal-and-Non%E2%80%90Decimal-Currencies)
    #[schema(value_type = u64, example = 6540)]
    #[serde(default, deserialize_with = "amount::deserialize")]
    pub order_amount: MinorUnit,
    /// The currency of the order
    #[schema(example = "USD", value_type = Currency)]
    pub currency: common_enums::Currency,
    /// The shipping cost of the order. This has to be collected from the merchant
    pub shipping_cost: Option<MinorUnit>,
    /// Tax amount related to the order. This will be calculated by the external tax provider
    pub order_tax_amount: Option<MinorUnit>,
    /// The action to whether calculate tax by calling external tax provider or not
    #[schema(value_type = TaxCalculationOverride)]
    pub external_tax_calculation: common_enums::TaxCalculationOverride,
    /// The action to whether calculate surcharge or not
    #[schema(value_type = SurchargeCalculationOverride)]
    pub surcharge_calculation: common_enums::SurchargeCalculationOverride,
    /// The surcharge amount to be added to the order, collected from the merchant
    pub surcharge_amount: Option<MinorUnit>,
    /// Tax on surcharge amount
    pub tax_on_surcharge: Option<MinorUnit>,
    /// The total amount of the order including tax, surcharge and shipping cost
    pub net_amount: MinorUnit,
    /// The amount that was requested to be captured for this payment
    pub amount_to_capture: Option<MinorUnit>,
    /// The amount that can be captured on the payment. Either in one go or through multiple captures.
    /// This is applicable in case the capture method was either `manual` or `manual_multiple`
    pub amount_capturable: MinorUnit,
    /// The amount that was captured for this payment. This is the sum of all the captures done on this payment
    pub amount_captured: Option<MinorUnit>,
}

#[cfg(feature = "v2")]
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, ToSchema)]

pub struct PaymentAttemptAmountDetails {
    /// The total amount of the order including tax, surcharge and shipping cost
    pub net_amount: MinorUnit,
    /// The amount that was requested to be captured for this payment
    pub amount_to_capture: Option<MinorUnit>,
    /// Surcharge amount for the payment attempt.
    /// This is either derived by surcharge rules, or sent by the merchant
    pub surcharge_amount: Option<MinorUnit>,
    /// Tax amount for the payment attempt
    /// This is either derived by surcharge rules, or sent by the merchant
    pub tax_on_surcharge: Option<MinorUnit>,
    /// The total amount that can be captured for this payment attempt.
    pub amount_capturable: MinorUnit,
    /// Shipping cost for the payment attempt.
    /// Shipping cost for the payment attempt.
    pub shipping_cost: Option<MinorUnit>,
    /// Tax amount for the order.
    /// This is either derived by calling an external tax processor, or sent by the merchant
    pub order_tax_amount: Option<MinorUnit>,
    /// The total amount that is captured for this payment attempt.
    pub amount_captured: Option<MinorUnit>,
}

#[cfg(feature = "v2")]
impl AmountDetails {
    pub fn new(amount_details_setter: AmountDetailsSetter) -> Self {
        Self {
            order_amount: amount_details_setter.order_amount,
            currency: amount_details_setter.currency,
            shipping_cost: amount_details_setter.shipping_cost,
            order_tax_amount: amount_details_setter.order_tax_amount,
            skip_external_tax_calculation: amount_details_setter.skip_external_tax_calculation,
            skip_surcharge_calculation: amount_details_setter.skip_surcharge_calculation,
            surcharge_amount: amount_details_setter.surcharge_amount,
            tax_on_surcharge: amount_details_setter.tax_on_surcharge,
        }
    }
    pub fn order_amount(&self) -> Amount {
        self.order_amount
    }
    pub fn currency(&self) -> common_enums::Currency {
        self.currency
    }
    pub fn shipping_cost(&self) -> Option<MinorUnit> {
        self.shipping_cost
    }
    pub fn order_tax_amount(&self) -> Option<MinorUnit> {
        self.order_tax_amount
    }
    pub fn skip_external_tax_calculation(&self) -> common_enums::TaxCalculationOverride {
        self.skip_external_tax_calculation
    }
    pub fn skip_surcharge_calculation(&self) -> common_enums::SurchargeCalculationOverride {
        self.skip_surcharge_calculation
    }
    pub fn surcharge_amount(&self) -> Option<MinorUnit> {
        self.surcharge_amount
    }
    pub fn tax_on_surcharge(&self) -> Option<MinorUnit> {
        self.tax_on_surcharge
    }
}

#[cfg(feature = "v2")]
impl AmountDetailsUpdate {
    pub fn order_amount(&self) -> Option<Amount> {
        self.order_amount
    }
    pub fn currency(&self) -> Option<common_enums::Currency> {
        self.currency
    }
    pub fn shipping_cost(&self) -> Option<MinorUnit> {
        self.shipping_cost
    }
    pub fn order_tax_amount(&self) -> Option<MinorUnit> {
        self.order_tax_amount
    }
    pub fn skip_external_tax_calculation(&self) -> Option<common_enums::TaxCalculationOverride> {
        self.skip_external_tax_calculation
    }
    pub fn skip_surcharge_calculation(&self) -> Option<common_enums::SurchargeCalculationOverride> {
        self.skip_surcharge_calculation
    }
    pub fn surcharge_amount(&self) -> Option<MinorUnit> {
        self.surcharge_amount
    }
    pub fn tax_on_surcharge(&self) -> Option<MinorUnit> {
        self.tax_on_surcharge
    }
}

/// Installment selection sent by the customer during payment confirmation.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct InstallmentRequest {
    /// Number of installments chosen by the customer
    #[schema(value_type = u8)]
    pub number_of_installments: NonZeroU8,
    /// Billing frequency for the chosen installment plan
    #[schema(value_type = BillingFrequency)]
    pub billing_frequency: common_payments_types::BillingFrequency,
}

impl From<InstallmentRequest> for common_payments_types::InstallmentData {
    fn from(data: InstallmentRequest) -> Self {
        Self {
            number_of_installments: data.number_of_installments,
            billing_frequency: data.billing_frequency,
            installment_interest: None,
        }
    }
}

#[cfg(feature = "v1")]
#[derive(
    Default,
    Debug,
    serde::Deserialize,
    serde::Serialize,
    Clone,
    ToSchema,
    router_derive::PolymorphicSchema,
    router_derive::ValidateSchema,
    SmithyModel,
)]
#[generate_schemas(PaymentsCreateRequest, PaymentsUpdateRequest, PaymentsConfirmRequest)]
#[serde(deny_unknown_fields)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct PaymentsRequest {
    /// The primary amount for the payment, provided in the lowest denomination of the specified currency (e.g., 6540 for $65.40 USD). This field is mandatory for creating a payment.
    #[schema(value_type = Option<u64>, example = 6540)]
    #[serde(default, deserialize_with = "amount::deserialize_option")]
    #[mandatory_in(PaymentsCreateRequest = u64)]
    #[smithy(value_type = "Option<u64>")]
    // Makes the field mandatory in PaymentsCreateRequest
    pub amount: Option<Amount>,

    /// Total tax amount applicable to the order, in the lowest denomination of the currency.
    #[schema(value_type = Option<i64>, example = 6540)]
    #[smithy(value_type = "Option<i64>")]
    pub order_tax_amount: Option<MinorUnit>,

    /// The three-letter ISO 4217 currency code (e.g., "USD", "EUR") for the payment amount. This field is mandatory for creating a payment.
    #[schema(example = "USD", value_type = Option<Currency>)]
    #[mandatory_in(PaymentsCreateRequest = Currency)]
    #[smithy(value_type = "Option<Currency>")]
    pub currency: Option<api_enums::Currency>,

    /// The amount to be captured from the user's payment method, in the lowest denomination. If not provided, and `capture_method` is `automatic`, the full payment `amount` will be captured. If `capture_method` is `manual`, this can be specified in the `/capture` call. Must be less than or equal to the authorized amount.
    #[schema(value_type = Option<i64>, example = 6540)]
    #[smithy(value_type = "Option<i64>")]
    pub amount_to_capture: Option<MinorUnit>,

    /// The shipping cost for the payment. This is required for tax calculation in some regions.
    #[schema(value_type = Option<i64>, example = 6540)]
    #[smithy(value_type = "Option<i64>")]
    pub shipping_cost: Option<MinorUnit>,

    /// Your unique identifier for the payment, up to 64 characters long (for example, "pay_mbabizu24mvu3mela5njyhpit4"). If provided, it ensures idempotency for the payment creation request. If omitted, Hyperswitch generates a unique ID for the payment.
    #[schema(
        value_type = Option<String>,
        min_length = 1,
        max_length = 64,
        example = "pay_mbabizu24mvu3mela5njyhpit4"
    )]
    #[serde(default, deserialize_with = "payment_id_type::deserialize_option")]
    #[smithy(value_type = "Option<String>", length = "30..=30")]
    pub payment_id: Option<PaymentIdType>,

    /// This is an identifier for the merchant account. This is inferred from the API key
    /// provided during the request
    #[schema(max_length = 255, example = "merchant_1668273825", value_type = Option<String>)]
    #[remove_in(PaymentsUpdateRequest, PaymentsCreateRequest, PaymentsConfirmRequest)]
    pub merchant_id: Option<id_type::MerchantId>,

    /// Details of the routing configuration for that payment
    #[schema(value_type = Option<StraightThroughAlgorithm>, example = json!({
        "type": "single",
        "data": {"connector": "stripe", "merchant_connector_id": "mca_123"}
    }))]
    #[smithy(value_type = "Option<Object>")]
    pub routing: Option<serde_json::Value>,

    /// This allows to manually select a connector with which the payment can go through.
    #[schema(value_type = Option<Vec<Connector>>, max_length = 255, example = json!(["stripe", "adyen"]))]
    #[smithy(value_type = "Option<Vec<Connector>>")]
    pub connector: Option<Vec<api_enums::Connector>>,

    #[schema(value_type = Option<CaptureMethod>, example = "automatic")]
    #[smithy(value_type = "Option<CaptureMethod>")]
    pub capture_method: Option<api_enums::CaptureMethod>,

    #[schema(value_type = Option<AuthenticationType>, example = "no_three_ds", default = "three_ds")]
    #[smithy(value_type = "Option<AuthenticationType>")]
    pub authentication_type: Option<api_enums::AuthenticationType>,

    /// The billing details of the payment. This address will be used for invoicing.
    #[smithy(value_type = "Option<Address>")]
    pub billing: Option<Address>,

    /// A timestamp (ISO 8601 code) that determines when the payment should be captured.
    /// Providing this field will automatically set `capture` to true
    #[schema(example = "2022-09-10T10:11:12Z")]
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    #[remove_in(PaymentsUpdateRequest, PaymentsCreateRequest, PaymentsConfirmRequest)]
    pub capture_on: Option<PrimitiveDateTime>,

    /// If set to `true`, Hyperswitch attempts to confirm and authorize the payment immediately after creation, provided sufficient payment method details are included. If `false` or omitted (default is `false`), the payment is created with a status such as `requires_payment_method` or `requires_confirmation`, and a separate `POST /payments/{payment_id}/confirm` call is necessary to proceed with authorization.
    #[schema(default = false, example = true)]
    #[smithy(value_type = "Option<bool>")]
    pub confirm: Option<bool>,

    /// Passing this object creates a new customer or attaches an existing customer to the payment
    #[smithy(value_type = "Option<CustomerDetails>")]
    pub customer: Option<CustomerDetails>,

    /// The ID of the customer this payment belongs to. Use `customer.id` instead.
    #[schema(value_type = Option<String>, max_length = 64, min_length = 1, example = "cus_y3oqhf46pyzuxjbcn2giaqnb44", deprecated)]
    #[smithy(value_type = "Option<String>")]
    pub customer_id: Option<id_type::CustomerId>,

    /// The customer's email address. Use `customer.email` instead.
    #[schema(max_length = 255, value_type = Option<String>, example = "johntest@test.com", deprecated)]
    #[remove_in(PaymentsUpdateRequest, PaymentsCreateRequest, PaymentsConfirmRequest)]
    pub email: Option<Email>,

    /// The customer's name. Use `customer.name` instead.
    #[schema(value_type = Option<String>, max_length = 255, example = "John Test", deprecated)]
    #[remove_in(PaymentsUpdateRequest, PaymentsCreateRequest, PaymentsConfirmRequest)]
    pub name: Option<Secret<String>>,

    /// The customer's phone number. Use `customer.phone` instead.
    #[schema(value_type = Option<String>, max_length = 255, example = "9123456789", deprecated)]
    #[remove_in(PaymentsUpdateRequest, PaymentsCreateRequest, PaymentsConfirmRequest)]
    pub phone: Option<Secret<String>>,

    /// The country calling code of the customer's phone number. Use `customer.phone_country_code` instead.
    #[schema(max_length = 255, example = "+1", deprecated)]
    #[remove_in(PaymentsUpdateRequest, PaymentsCreateRequest, PaymentsConfirmRequest)]
    pub phone_country_code: Option<String>,

    /// Set to true to indicate that the customer is not in your checkout flow during this payment, and therefore is unable to authenticate. This parameter is intended for scenarios where you collect card details and charge them later. When making a recurring payment by passing a mandate_id, this parameter is mandatory
    #[schema(example = true)]
    #[smithy(value_type = "Option<bool>")]
    pub off_session: Option<bool>,

    /// An arbitrary string attached to the payment. Often useful for displaying to users or for your own internal record-keeping.
    #[schema(value_type = Option<String>, example = "It's my first payment request")]
    #[smithy(value_type = "Option<String>")]
    pub description: Option<untrusted_input::UntrustedText>,

    /// The URL to redirect the customer to after they complete the payment process or authentication. This is crucial for flows that involve off-site redirection (e.g., 3DS, some bank redirects, wallet payments).
    #[schema(value_type = Option<String>, example = "https://hyperswitch.io", max_length = 2048)]
    #[smithy(value_type = "Option<String>")]
    pub return_url: Option<common_utils::types::Url>,

    #[schema(value_type = Option<FutureUsage>, example = "off_session")]
    #[smithy(value_type = "Option<FutureUsage>")]
    pub setup_future_usage: Option<api_enums::FutureUsage>,

    #[schema(example = "bank_transfer")]
    #[serde(with = "payment_method_data_serde", default)]
    #[smithy(value_type = "Option<PaymentMethodDataRequest>")]
    pub payment_method_data: Option<PaymentMethodDataRequest>,

    #[schema(value_type = Option<PaymentMethod>, example = "card")]
    #[smithy(value_type = "Option<PaymentMethod>")]
    pub payment_method: Option<api_enums::PaymentMethod>,

    /// As Hyperswitch tokenises the sensitive details about the payments method, it provides the payment_token as a reference to a stored payment method, ensuring that the sensitive details are not exposed in any manner.
    #[schema(example = "187282ab-40ef-47a9-9206-5099ba31e432")]
    #[smithy(value_type = "Option<String>")]
    pub payment_token: Option<String>,

    /// The card's CVC, sent with `payment_token` when paying with a saved card. Use `payment_method_data.card_token.card_cvc` instead.
    #[schema(value_type = Option<String>, deprecated)]
    #[remove_in(PaymentsUpdateRequest, PaymentsCreateRequest, PaymentsConfirmRequest)]
    pub card_cvc: Option<Secret<String>>,

    /// The shipping address for the payment
    #[smithy(value_type = "Option<Address>")]
    pub shipping: Option<Address>,

    /// For non-card charges, you can use this value as the complete description that appears on your customers’ statements. Must contain at least one letter, maximum 22 characters. Use `billing_descriptor` instead.
    #[schema(max_length = 255, example = "Hyperswitch Router", deprecated)]
    #[smithy(value_type = "Option<String>")]
    pub statement_descriptor_name: Option<String>,

    /// Provides information about a card payment that customers see on their statements. Concatenated with the prefix (shortened descriptor) or statement descriptor that’s set on the account to form the complete statement descriptor. Maximum 22 characters for the concatenated descriptor. Use `billing_descriptor` instead.
    #[schema(max_length = 255, example = "Payment for shoes purchase", deprecated)]
    #[smithy(value_type = "Option<String>")]
    pub statement_descriptor_suffix: Option<String>,

    /// Use this object to capture the details about the different products for which the payment is being made. The sum of amount across different products here should be equal to the overall payment amount
    #[schema(value_type = Option<Vec<OrderDetailsWithAmount>>, example = r#"[{
        "product_name": "Apple iPhone 16",
        "quantity": 1,
        "amount" : 69000
        "product_img_link" : "https://dummy-img-link.com"
    }]"#)]
    #[smithy(value_type = "Option<OrderDetailsWithAmount>")]
    pub order_details: Option<Vec<OrderDetailsWithAmount>>,

    /// It's a token used for client side verification.
    #[schema(example = "pay_U42c409qyHwOkWo3vK60_secret_el9ksDkiB8hi6j9N78yo")]
    #[remove_in(PaymentsUpdateRequest, PaymentsCreateRequest)]
    #[smithy(value_type = "Option<String>")]
    pub client_secret: Option<String>,

    /// Passing this object during payments creates a mandate. The mandate_type sub object is passed by the server.
    #[schema(deprecated)]
    #[smithy(value_type = "Option<MandateData>")]
    pub mandate_data: Option<MandateData>,

    /// This "CustomerAcceptance" object is passed during Payments-Confirm request, it enlists the type, time, and mode of acceptance properties related to an acceptance done by the customer. The customer_acceptance sub object is usually passed by the SDK or client.
    #[schema(value_type = Option<CustomerAcceptance>)]
    #[smithy(value_type = "Option<CustomerAcceptance>")]
    pub customer_acceptance: Option<common_payments_types::CustomerAcceptance>,

    /// The ID of an existing mandate to charge for this payment. Use `recurring_details` with `type: mandate_id` instead.
    #[schema(max_length = 64, example = "mandate_iwer89rnjef349dni3", deprecated)]
    #[remove_in(PaymentsUpdateRequest)]
    #[smithy(value_type = "Option<String>")]
    pub mandate_id: Option<String>,

    /// Additional details required by 3DS 2.0
    #[schema(value_type = Option<BrowserInformation>, example = r#"{
        "user_agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/70.0.3538.110 Safari/537.36",
        "accept_header": "text/html,application/xhtml+xml,application/xml;q=0.9,image/webp,image/apng,*/*;q=0.8",
        "language": "nl-NL",
        "color_depth": 24,
        "screen_height": 723,
        "screen_width": 1536,
        "time_zone": 0,
        "java_enabled": true,
        "java_script_enabled":true
    }"#)]
    #[smithy(value_type = "Option<BrowserInformation>")]
    pub browser_info: Option<serde_json::Value>,

    /// To indicate the type of payment experience that the payment method would go through
    #[schema(value_type = Option<PaymentExperience>, example = "redirect_to_url")]
    #[smithy(value_type = "Option<PaymentExperience>")]
    pub payment_experience: Option<api_enums::PaymentExperience>,

    /// Can be used to specify the Payment Method Type
    #[schema(value_type = Option<PaymentMethodType>, example = "google_pay")]
    #[smithy(value_type = "Option<PaymentMethodType>")]
    pub payment_method_type: Option<api_enums::PaymentMethodType>,

    /// Business country of the merchant for this payment. Use `profile_id` instead.
    #[schema(value_type = Option<CountryAlpha2>, example = "US", deprecated)]
    #[remove_in(PaymentsUpdateRequest, PaymentsConfirmRequest)]
    #[smithy(value_type = "Option<CountryAlpha2>")]
    pub business_country: Option<api_enums::CountryAlpha2>,

    /// Business label of the merchant for this payment. Use `profile_id` instead.
    #[schema(example = "food", deprecated)]
    #[remove_in(PaymentsUpdateRequest, PaymentsConfirmRequest)]
    #[smithy(value_type = "Option<String>")]
    pub business_label: Option<String>,

    #[schema(value_type = Option<MerchantConnectorDetailsWrap>)]
    #[smithy(value_type = "Option<MerchantConnectorDetailsWrap>")]
    pub merchant_connector_details: Option<admin::MerchantConnectorDetailsWrap>,

    /// Use this parameter to restrict the Payment Method Types to show for a given PaymentIntent
    #[schema(value_type = Option<Vec<PaymentMethodType>>)]
    #[smithy(value_type = "Option<Vec<PaymentMethodType>>")]
    pub allowed_payment_method_types: Option<Vec<api_enums::PaymentMethodType>>,

    /// Business sub-label for the payment. Use `profile_id` instead.
    #[schema(deprecated)]
    #[remove_in(PaymentsUpdateRequest, PaymentsConfirmRequest, PaymentsCreateRequest)]
    pub business_sub_label: Option<String>,

    /// How to retry the payment: `requeue`, or `manual_retry`. For `manual_retry`, configure retries on the profile instead.
    #[schema(value_type = Option<RetryAction>)]
    #[remove_in(PaymentsCreateRequest)]
    #[smithy(value_type = "Option<RetryAction>")]
    pub retry_action: Option<api_enums::RetryAction>,

    /// Metadata is useful for storing additional, structured information on an object.
    #[schema(value_type = Option<Object>, example = r#"{ "udf1": "some-value", "udf2": "some-value" }"#)]
    #[smithy(value_type = "Option<Object>")]
    pub metadata: Option<untrusted_input::UntrustedJson>,

    /// Some connectors like Airwallex and Noon might require some additional information, find specific details in the child attributes below.
    #[smithy(value_type = "Option<ConnectorMetadata>")]
    pub connector_metadata: Option<ConnectorMetadata>,

    /// Additional data that might be required by hyperswitch based on the requested features by the merchants.
    #[remove_in(PaymentsUpdateRequest, PaymentsCreateRequest, PaymentsConfirmRequest)]
    pub feature_metadata: Option<FeatureMetadata>,

    /// Whether to generate the payment link for this payment or not (if applicable)
    #[schema(default = false, example = true)]
    #[smithy(value_type = "Option<bool>")]
    pub payment_link: Option<bool>,

    #[schema(value_type = Option<PaymentCreatePaymentLinkConfig>)]
    pub payment_link_config: Option<PaymentCreatePaymentLinkConfig>,

    /// Custom payment link config id set at business profile, send only if business_specific_configs is configured
    #[smithy(value_type = "Option<String>")]
    pub payment_link_config_id: Option<String>,

    /// The business profile to be used for this payment, if not passed the default business profile associated with the merchant account will be used. It is mandatory in case multiple business profiles have been set up.
    #[remove_in(PaymentsUpdateRequest, PaymentsConfirmRequest)]
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub profile_id: Option<id_type::ProfileId>,

    #[remove_in(PaymentsConfirmRequest)]
    #[schema(value_type = Option<RequestSurchargeDetails>)]
    #[smithy(value_type = "Option<RequestSurchargeDetails>")]
    pub surcharge_details: Option<RequestSurchargeDetails>,

    /// Offer Engine offer selection to apply during confirm. When present, the
    /// referenced quote is applied via Offer Engine `/apply` before the PSP call.
    #[schema(value_type = Option<OfferSelection>)]
    pub offer_details: Option<OfferSelection>,

    /// The type of the payment that differentiates between normal and various types of mandate payments
    #[schema(value_type = Option<PaymentType>)]
    #[smithy(value_type = "Option<PaymentType>")]
    pub payment_type: Option<api_enums::PaymentType>,

    ///Request an incremental authorization, i.e., increase the authorized amount on a confirmed payment before you capture it.
    #[smithy(value_type = "Option<bool>")]
    pub request_incremental_authorization: Option<bool>,

    /// How long the client secret stays valid, in seconds. For example, 900 means 15 minutes.
    #[schema(example = 900)]
    #[smithy(value_type = "Option<u32>")]
    pub session_expiry: Option<u32>,

    /// Additional data related to some frm(Fraud Risk Management) connectors
    #[schema(value_type = Option<Object>, example = r#"{ "coverage_request" : "fraud", "fulfillment_method" : "delivery" }"#)]
    #[smithy(value_type = "Option<Object>")]
    pub frm_metadata: Option<untrusted_input::SecretUntrustedJson>,

    /// Whether to perform external authentication (if applicable)
    #[schema(example = true)]
    #[smithy(value_type = "Option<bool>")]
    pub request_external_three_ds_authentication: Option<bool>,

    /// Three Ds Data supplied by the Merchant, Merchant have done the external authentication
    pub three_ds_data: Option<ExternalThreeDsData>,

    /// Details required for recurring payment
    #[smithy(value_type = "Option<RecurringDetails>")]
    pub recurring_details: Option<RecurringDetails>,

    /// Fee information to be charged on the payment being collected
    #[schema(value_type = Option<SplitPaymentsRequest>)]
    #[smithy(value_type = "Option<SplitPaymentsRequest>")]
    pub split_payments: Option<common_types::payments::SplitPaymentsRequest>,

    /// Request a longer authorization period for this payment, where the connector supports it.
    ///
    /// Requires `capture_method` to be `manual` or `manual_multiple`.
    #[schema(value_type = Option<bool>, default = false)]
    #[smithy(value_type = "Option<bool>")]
    pub request_extended_authorization: Option<RequestExtendedAuthorizationBool>,

    /// Your unique identifier for this payment or order. This ID helps you reconcile payments on your system. If provided, it is passed to the connector if supported.
    #[schema(
        value_type = Option<String>,
        max_length = 255,
        example = "Custom_Order_id_123"
    )]
    #[smithy(value_type = "Option<String>")]
    pub merchant_order_reference_id: Option<String>,

    /// Set to `true` to skip tax calculation by the external tax connector for this payment. Defaults to `false`.
    #[smithy(value_type = "Option<bool>")]
    pub skip_external_tax_calculation: Option<bool>,

    /// Choose what kind of sca exemption is required for this payment
    #[schema(value_type = Option<ScaExemptionType>)]
    #[smithy(value_type = "Option<ScaExemptionType>")]
    pub psd2_sca_exemption_type: Option<api_enums::ScaExemptionType>,

    /// Service details for click to pay external authentication
    #[schema(value_type = Option<CtpServiceDetails>)]
    #[smithy(value_type = "Option<CtpServiceDetails>")]
    pub ctp_service_details: Option<CtpServiceDetails>,

    /// Set to `true` to require a 3DS challenge for this payment. If not sent, the profile's `force_3ds_challenge` setting is used.
    #[smithy(value_type = "Option<bool>")]
    pub force_3ds_challenge: Option<bool>,

    /// Indicates if 3DS method data was successfully completed or not
    #[smithy(value_type = "Option<ThreeDsCompletionIndicator>")]
    pub threeds_method_comp_ind: Option<ThreeDsCompletionIndicator>,

    /// Indicates if the redirection has to open in the iframe
    #[smithy(value_type = "Option<bool>")]
    pub is_iframe_redirection_enabled: Option<bool>,

    /// If enabled, provides whole connector response
    #[smithy(value_type = "Option<bool>")]
    pub all_keys_required: Option<bool>,

    /// Indicates whether the `payment_id` was provided by the merchant
    /// This value is inferred internally based on the request
    #[serde(skip_deserializing)]
    #[remove_in(PaymentsUpdateRequest, PaymentsCreateRequest, PaymentsConfirmRequest)]
    pub is_payment_id_from_merchant: bool,

    /// How the payment was initiated: `ecommerce`, `mail_order` or `telephone_order`. Any other value is accepted as a custom channel name, for example `pos`.
    #[schema(value_type = Option<String>, example = "ecommerce")]
    #[smithy(value_type = "Option<PaymentChannel>")]
    pub payment_channel: Option<common_enums::PaymentChannel>,

    /// Your tax status for this order or transaction.
    #[schema(value_type = Option<TaxStatus>)]
    #[smithy(value_type = "Option<TaxStatus>")]
    pub tax_status: Option<api_enums::TaxStatus>,

    /// Total amount of the discount you have applied to the order or transaction.
    #[schema(value_type = Option<i64>, example = 6540)]
    #[smithy(value_type = "Option<i64>")]
    pub discount_amount: Option<MinorUnit>,

    /// Tax amount applied to shipping charges, in the smallest currency unit.
    #[schema(value_type = Option<i64>, example = 120)]
    #[smithy(value_type = "Option<i64>")]
    pub shipping_amount_tax: Option<MinorUnit>,

    /// Value added tax (VAT) amount applied to the order or transaction.
    #[schema(value_type = Option<i64>, example = 54)]
    #[smithy(value_type = "Option<i64>")]
    pub value_added_tax_amount: Option<MinorUnit>,

    /// Value added tax (VAT) rate applied to the order or transaction.
    #[schema(value_type = Option<f64>, example = 2.5)]
    #[smithy(value_type = "Option<f64>")]
    pub value_added_tax_percent: Option<VatPercentage>,

    /// Duty or customs fee amount for international transactions, in the smallest currency unit.
    #[schema(value_type = Option<i64>, example = 500)]
    #[smithy(value_type = "Option<i64>")]
    pub duty_amount: Option<MinorUnit>,

    /// Commodity code classifying the order as a whole, as opposed to the
    /// per-item codes in `order_details`.
    #[schema(value_type = Option<String>, example = "4900")]
    #[smithy(value_type = "Option<String>")]
    pub order_commodity_code: Option<String>,

    /// Reference number of the value added tax (VAT) invoice for this order.
    #[schema(value_type = Option<String>, example = "9999")]
    #[smithy(value_type = "Option<String>")]
    pub vat_invoice_reference_number: Option<String>,

    /// When the customer placed the order, as an ISO 8601 date-time with a time zone, for example `2026-12-01T10:00:00.000Z`. Sent to the processor as part of Level 2 / Level 3 card data.
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    pub order_date: Option<PrimitiveDateTime>,

    /// Allow partial authorization for this payment
    #[schema(value_type = Option<bool>, default = false)]
    #[smithy(value_type = "Option<bool>")]
    pub enable_partial_authorization: Option<primitive_wrappers::EnablePartialAuthorizationBool>,

    /// Boolean indicating whether to enable overcapture for this payment
    #[remove_in(PaymentsConfirmRequest)]
    #[schema(value_type = Option<bool>, example = true)]
    #[smithy(value_type = "Option<bool>")]
    pub enable_overcapture: Option<primitive_wrappers::EnableOvercaptureBool>,

    /// Boolean flag indicating whether this payment method is stored and has been previously used for payments
    #[schema(value_type = Option<bool>, example = true)]
    #[smithy(value_type = "Option<bool>")]
    pub is_stored_credential: Option<bool>,

    /// Specifies the category of a Merchant Initiated Transaction (MIT). In the case of MIT, `mit_category` tells what kind of MIT is being processed. In the case of CIT, it tells the future intended MIT type.
    #[schema(value_type = Option<MitCategory>, example = "recurring")]
    #[smithy(value_type = "Option<MitCategory>")]
    pub mit_category: Option<api_enums::MitCategory>,

    /// Billing descriptor information for the payment
    #[schema(value_type = Option<BillingDescriptor>)]
    pub billing_descriptor: Option<common_types::payments::BillingDescriptor>,

    /// Indicates whether this payment is an account funded transaction.
    #[schema(value_type = Option<bool>, example = true)]
    #[remove_in(PaymentsConfirmRequest)]
    pub is_account_funded_transaction: Option<bool>,

    /// Details of the party receiving the funds in an account funded transaction.
    #[schema(value_type = Option<RecipientDetails>)]
    #[remove_in(PaymentsConfirmRequest)]
    pub recipient_details: Option<RecipientDetails>,

    /// Details of the party providing the funds in an account funded transaction.
    #[schema(value_type = Option<SenderDetails>)]
    #[remove_in(PaymentsConfirmRequest)]
    pub sender_details: Option<SenderDetails>,

    /// The tokenization preference for the payment method. This is used to control whether a PSP token is created or not.
    #[schema(value_type = Option<Tokenization>, example = "tokenize_at_psp")]
    pub tokenization: Option<enums::Tokenization>,

    /// Information identifying partner and merchant details
    #[schema(value_type = Option<PartnerMerchantIdentifierDetails>)]
    pub partner_merchant_identifier_details:
        Option<common_types::payments::PartnerMerchantIdentifierDetails>,

    /// Installment payment options grouped by payment method. When provided, the payment is treated as an installment payment.
    #[schema(value_type = Option<Vec<InstallmentOption>>)]
    pub installment_options: Option<Vec<common_types::payments::InstallmentOption>>,

    /// Installment data selected by the customer during payment confirmation. This is used to specify the chosen number of installments and billing frequency.
    pub installment_data: Option<InstallmentRequest>,

    /// Identification for the profile acquirer to be used for this payment.
    #[schema(value_type = Option<String>)]
    pub profile_acquirer_id: Option<id_type::ProfileAcquirerId>,

    /// The strategy to use when applying surcharge for this payment.
    #[schema(value_type = Option<SurchargeStrategy>)]
    pub external_surcharge_strategy: Option<common_enums::SurchargeStrategy>,

    /// Request address verification using the billing address for supported card payments.
    /// Omit this field on updates or confirmation to preserve the existing setting.
    #[schema(default = false, example = true)]
    #[smithy(value_type = "Option<bool>")]
    pub enable_avs_check: Option<bool>,

    /// Request account name verification for supported payments.
    #[schema(default = false, example = true)]
    #[smithy(value_type = "Option<bool>")]
    pub enable_account_name_verification: Option<bool>,

    /// Indicates that the merchant has concluded settlement and supplied final amounts.
    /// When true, Hyperswitch skips tax and surcharge calculations that would change
    /// those amounts. Omit this field on updates or confirmation to preserve the setting.
    #[schema(default = false, example = false)]
    #[smithy(value_type = "Option<bool>")]
    pub settlement_conclusion_applied: Option<bool>,
}

/// Details of a Click to Pay session, for payments authenticated through a Click to Pay provider such as Visa or Mastercard.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct CtpServiceDetails {
    /// The merchant transaction ID from the Click to Pay session.
    #[smithy(value_type = "Option<String>")]
    pub merchant_transaction_id: Option<String>,
    /// The correlation ID from the Click to Pay session.
    #[smithy(value_type = "Option<String>")]
    pub correlation_id: Option<String>,
    /// The flow ID from the Click to Pay session.
    #[smithy(value_type = "Option<String>")]
    pub x_src_flow_id: Option<String>,
    /// provider Eg: Visa, Mastercard
    #[schema(value_type = Option<CtpServiceProvider>)]
    #[smithy(value_type = "Option<CtpServiceProvider>")]
    pub provider: Option<api_enums::CtpServiceProvider>,
    /// The encrypted payload from the Click to Pay session. It's passed to the authentication service when Click to Pay authentication starts.
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub encrypted_payload: Option<Secret<String>>,
}

impl CtpServiceDetails {
    pub fn is_network_confirmation_call_required(&self) -> bool {
        self.provider == Some(api_enums::CtpServiceProvider::Mastercard)
    }
}

#[cfg(feature = "v1")]
/// Checks if the inner values of two options are equal
/// Returns true if values are not equal, returns false in other cases
fn are_optional_values_invalid<T: PartialEq>(
    first_option: Option<&T>,
    second_option: Option<&T>,
) -> bool {
    match (first_option, second_option) {
        (Some(first_option), Some(second_option)) => first_option != second_option,
        _ => false,
    }
}

#[cfg(feature = "v1")]
impl PaymentsRequest {
    /// Get the customer id
    ///
    /// First check the id for `customer.id`
    /// If not present, check for `customer_id` at the root level
    pub fn get_customer_id(&self) -> Option<&id_type::CustomerId> {
        self.customer_id.as_ref().or_else(|| {
            self.customer
                .as_ref()
                .and_then(|customer| customer.id.as_ref())
        })
    }

    pub fn validate_and_get_request_extended_authorization(
        &self,
    ) -> common_utils::errors::CustomResult<Option<RequestExtendedAuthorizationBool>, ValidationError>
    {
        self.request_extended_authorization
            .as_ref()
            .map(|request_extended_authorization| {
                request_extended_authorization.validate_field_and_get(self)
            })
            .transpose()
    }

    /// Checks if the customer details are passed in both places
    /// If they are passed in both places, check for both the values to be equal
    /// Or else, return the field which has inconsistent data
    pub fn validate_customer_details_in_request(&self) -> Option<Vec<&str>> {
        if let Some(CustomerDetails {
            id,
            name,
            email,
            phone,
            phone_country_code,
            ..
        }) = self.customer.as_ref()
        {
            let invalid_fields = [
                are_optional_values_invalid(self.customer_id.as_ref(), id.as_ref())
                    .then_some("customer_id and customer.id"),
                are_optional_values_invalid(self.email.as_ref(), email.as_ref())
                    .then_some("email and customer.email"),
                are_optional_values_invalid(self.name.as_ref(), name.as_ref())
                    .then_some("name and customer.name"),
                are_optional_values_invalid(self.phone.as_ref(), phone.as_ref())
                    .then_some("phone and customer.phone"),
                are_optional_values_invalid(
                    self.phone_country_code.as_ref(),
                    phone_country_code.as_ref(),
                )
                .then_some("phone_country_code and customer.phone_country_code"),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();

            if invalid_fields.is_empty() {
                None
            } else {
                Some(invalid_fields)
            }
        } else {
            None
        }
    }

    pub fn validate_google_pay_mit_details(
        &self,
    ) -> common_utils::errors::CustomResult<(), ValidationError> {
        self.feature_metadata
            .as_ref()
            .and_then(|feature_metadata| feature_metadata.google_pay_mit_details.as_ref())
            .map_or(Ok(()), |details| details.validate())
    }

    pub fn validate_document_details(
        &self,
    ) -> common_utils::errors::CustomResult<(), ValidationError> {
        self.customer
            .as_ref()
            .and_then(|data| data.document_details.as_ref())
            .map(|doc| doc.validate())
            .unwrap_or(Ok(()))
    }

    pub fn get_feature_metadata_as_value(
        &self,
    ) -> common_utils::errors::CustomResult<
        Option<serde_json::Value>,
        common_utils::errors::ParsingError,
    > {
        self.feature_metadata
            .as_ref()
            .map(Encode::encode_to_value)
            .transpose()
    }

    pub fn get_connector_metadata_as_value(
        &self,
    ) -> common_utils::errors::CustomResult<
        Option<serde_json::Value>,
        common_utils::errors::ParsingError,
    > {
        self.connector_metadata
            .as_ref()
            .map(Encode::encode_to_value)
            .transpose()
    }

    pub fn get_allowed_payment_method_types_as_value(
        &self,
    ) -> common_utils::errors::CustomResult<
        Option<serde_json::Value>,
        common_utils::errors::ParsingError,
    > {
        self.allowed_payment_method_types
            .as_ref()
            .map(Encode::encode_to_value)
            .transpose()
    }

    pub fn get_order_details_as_value(
        &self,
    ) -> common_utils::errors::CustomResult<
        Option<Vec<pii::SecretSerdeValue>>,
        common_utils::errors::ParsingError,
    > {
        self.order_details
            .as_ref()
            .map(|od| {
                od.iter()
                    .map(|order| order.encode_to_value().map(Secret::new))
                    .collect::<Result<Vec<_>, _>>()
            })
            .transpose()
    }
    pub fn validate_stored_credential(
        &self,
    ) -> common_utils::errors::CustomResult<(), ValidationError> {
        if self.is_stored_credential == Some(false)
            && (self.recurring_details.is_some()
                || self.payment_token.is_some()
                || self.mandate_id.is_some())
        {
            Err(ValidationError::InvalidValue {
                message:
                    "is_stored_credential should be true when reusing stored payment method data"
                        .to_string(),
            }
            .into())
        } else {
            Ok(())
        }
    }

    pub fn validate_installment_options(
        &self,
    ) -> common_utils::errors::CustomResult<(), ValidationError> {
        if let Some(installment_options) = &self.installment_options {
            installment_options
                .iter()
                .try_fold(HashSet::new(), |mut seen, opt| {
                    opt.payment_method
                        .supports_installments()
                        .then_some(())
                        .ok_or_else(|| ValidationError::InvalidValue {
                            message:
                                "installment_options is only supported for payment method card."
                                    .to_string(),
                        })?;
                    seen.insert(opt.payment_method)
                        .then_some(seen)
                        .ok_or_else(|| ValidationError::InvalidValue {
                            message: format!(
                                "duplicate payment_method '{}' in installment_options.",
                                opt.payment_method
                            ),
                        })
                })?;
        }
        Ok(())
    }

    pub fn for_payment_link(self) -> Self {
        Self {
            amount: self.amount,
            currency: self.currency,
            return_url: self.return_url,
            payment_id: self.payment_id,
            authentication_type: self.authentication_type,
            billing: self.billing,
            customer: self.customer,
            description: self.description,
            setup_future_usage: self.setup_future_usage,
            order_details: self.order_details,
            metadata: self.metadata,
            payment_link_config_id: self.payment_link_config_id,
            profile_id: self.profile_id,
            routing: self.routing,
            session_expiry: self.session_expiry,
            merchant_order_reference_id: self.merchant_order_reference_id,
            allowed_payment_method_types: self.allowed_payment_method_types,
            capture_method: self.capture_method,
            payment_link: Some(true),
            confirm: Some(false),
            ..Default::default()
        }
    }

    /// Rejects contradictory or empty-token `vault_wallet` requests before anything is stored.
    pub fn validate_proxy_wallet_data(
        &self,
    ) -> common_utils::errors::CustomResult<(), ValidationError> {
        if let Some(PaymentMethodData::ProxyWallet(wallet)) = self
            .payment_method_data
            .as_ref()
            .and_then(|pmd| pmd.payment_method_data.as_ref())
        {
            common_utils::fp_utils::when(self.recurring_details.is_some(), || {
                Err(ValidationError::InvalidValue {
                    message: "recurring_details cannot be combined with vault_wallet".into(),
                })
            })?;

            common_utils::fp_utils::when(
                self.payment_method.is_some_and(|payment_method| {
                    payment_method != api_enums::PaymentMethod::Wallet
                }),
                || {
                    Err(ValidationError::InvalidValue {
                        message: "payment_method must be wallet for vault_wallet".into(),
                    })
                },
            )?;

            common_utils::fp_utils::when(
                self.payment_method_type.is_some_and(|payment_method_type| {
                    payment_method_type != wallet.get_payment_method_type()
                }),
                || {
                    Err(ValidationError::InvalidValue {
                        message: "payment_method_type must match the vault_wallet wallet".into(),
                    })
                },
            )?;

            common_utils::fp_utils::when(
                self.setup_future_usage == Some(api_enums::FutureUsage::OffSession)
                    && self.get_customer_id().is_none(),
                || {
                    Err(ValidationError::InvalidValue {
                        message: "customer_id is required when setup_future_usage is off_session for vault_wallet".into(),
                    })
                },
            )?;

            if let ProxyWalletData::ApplePay(apple_pay) = wallet.as_ref() {
                common_utils::fp_utils::when(
                    apple_pay
                        .transaction_identifier
                        .as_deref()
                        .is_some_and(str::is_empty),
                    || {
                        Err(ValidationError::InvalidValue {
                            message:
                                "vault_wallet.apple_pay.transaction_identifier must not be empty"
                                    .into(),
                        })
                    },
                )?;
            }

            wallet
                .get_vault_tokens()
                .into_iter()
                .try_for_each(|(field_path, token)| {
                    common_utils::fp_utils::when(
                        token.is_some_and(|token| token.peek().is_empty()),
                        || {
                            Err(ValidationError::InvalidValue {
                                message: format!("vault_wallet.{field_path} must not be empty"),
                            })
                        },
                    )
                })?;
        }
        Ok(())
    }
}

/// Details of surcharge applied on this payment, if applicable
#[derive(
    Default,
    Debug,
    Clone,
    serde::Serialize,
    serde::Deserialize,
    Copy,
    ToSchema,
    PartialEq,
    SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct RequestSurchargeDetails {
    /// The surcharge to add on top of the payment amount, in the smallest currency unit.
    #[schema(value_type = i64, example = 6540)]
    #[smithy(value_type = "i64")]
    pub surcharge_amount: MinorUnit,
    #[smithy(value_type = "Option<i64>")]
    pub tax_amount: Option<MinorUnit>,
    /// The surcharge percentage returned by the surcharge connector (e.g. InterPayments), if
    /// available. Present only on responses when an external surcharge connector supplied it;
    /// ignored on requests.
    #[schema(value_type = Option<f64>, example = 3.25)]
    #[smithy(value_type = "Option<f64>")]
    pub surcharge_percentage: Option<f64>,
}

/// Surcharge applied to a payment, or a zero surcharge with connector error details.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct PaymentSurchargeDetailsResponse {
    /// The surcharge applied, in the smallest currency unit.
    #[schema(value_type = i64, example = 325)]
    #[smithy(value_type = "i64")]
    pub surcharge_amount: MinorUnit,
    #[smithy(value_type = "Option<i64>")]
    pub tax_amount: Option<MinorUnit>,
    /// The surcharge as a percentage, if the surcharge processor returned one.
    #[smithy(value_type = "Option<f64>")]
    pub surcharge_percentage: Option<f64>,
    /// Connector error details when the external calculation failed; null on success.
    #[schema(value_type = Option<SurchargeErrorDetails>)]
    #[smithy(value_type = "Option<SurchargeErrorDetails>")]
    pub error_details: Option<payment_methods::SurchargeErrorDetails>,
}

impl PaymentSurchargeDetailsResponse {
    pub fn from_calculated_amounts(
        surcharge_amount: MinorUnit,
        tax_amount: Option<MinorUnit>,
        surcharge_percentage: Option<f64>,
    ) -> Self {
        Self {
            surcharge_amount,
            tax_amount,
            surcharge_percentage,
            error_details: None,
        }
    }

    pub fn from_connector_error(
        code: Option<String>,
        message: Option<String>,
        reason: Option<String>,
    ) -> Self {
        Self {
            surcharge_amount: MinorUnit::zero(),
            tax_amount: None,
            surcharge_percentage: None,
            error_details: Some(payment_methods::SurchargeErrorDetails {
                error_code: code,
                error_message: message,
                error_reason: reason,
            }),
        }
    }

    pub fn from_surcharge_details(
        amount: Option<MinorUnit>,
        tax_amount: Option<MinorUnit>,
        external: Option<&common_types::payments::ExternalSurchargeDetails>,
    ) -> Option<Self> {
        match external {
            Some(details) if details.has_error() => Some(Self {
                surcharge_amount: MinorUnit::zero(),
                tax_amount: None,
                surcharge_percentage: None,
                error_details: details.error_details.clone(),
            }),
            _ => amount.map(|value| {
                Self::from_calculated_amounts(
                    value,
                    tax_amount,
                    external.and_then(|details| details.surcharge_percentage_as_f64()),
                )
            }),
        }
    }
}

// for v2 use the type from common_utils::types
#[cfg(feature = "v1")]
/// Browser information to be used for 3DS 2.0
#[derive(ToSchema, Debug, serde::Deserialize, serde::Serialize, Clone, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct BrowserInformation {
    /// The screen's color depth in bits, as returned by JavaScript's `screen.colorDepth`.
    #[smithy(value_type = "Option<u8>")]
    pub color_depth: Option<u8>,

    /// Whether java is enabled in the browser
    #[smithy(value_type = "Option<bool>")]
    pub java_enabled: Option<bool>,

    /// Whether javascript is enabled in the browser
    #[smithy(value_type = "Option<bool>")]
    pub java_script_enabled: Option<bool>,

    /// The browser's language, as an IETF language tag, for example `en-US`.
    #[smithy(value_type = "Option<String>")]
    pub language: Option<String>,

    /// The customer's screen height in pixels (`screen.height`).
    #[smithy(value_type = "Option<u32>")]
    pub screen_height: Option<u32>,

    /// The customer's screen width in pixels (`screen.width`).
    #[smithy(value_type = "Option<u32>")]
    pub screen_width: Option<u32>,

    /// The difference between UTC and the browser's local time, in minutes, as returned by JavaScript's `getTimezoneOffset()`. For example, `-330` for UTC+05:30.
    #[smithy(value_type = "Option<i32>")]
    pub time_zone: Option<i32>,

    /// The customer's IP address.
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub ip_address: Option<std::net::IpAddr>,

    /// The browser's `Accept` header.
    #[schema(
        example = "text/html,application/xhtml+xml,application/xml;q=0.9,image/webp,image/apng,*/*;q=0.8"
    )]
    #[smithy(value_type = "Option<String>")]
    pub accept_header: Option<String>,

    /// The browser's `User-Agent` header.
    #[smithy(value_type = "Option<String>")]
    pub user_agent: Option<String>,

    /// The os type of the client device
    #[smithy(value_type = "Option<String>")]
    pub os_type: Option<String>,

    /// The os version of the client device
    #[smithy(value_type = "Option<String>")]
    pub os_version: Option<String>,

    /// The device model of the client
    #[smithy(value_type = "Option<String>")]
    pub device_model: Option<String>,

    /// The browser's `Accept-Language` header.
    #[smithy(value_type = "Option<String>")]
    pub accept_language: Option<String>,

    /// Identifier of the source that initiated the request.
    #[smithy(value_type = "Option<String>")]
    pub referer: Option<String>,
}

impl RequestSurchargeDetails {
    pub fn is_surcharge_zero(&self) -> bool {
        self.surcharge_amount == MinorUnit::new(0)
            && self.tax_amount.unwrap_or_default() == MinorUnit::new(0)
    }
    pub fn get_total_surcharge_amount(&self) -> MinorUnit {
        self.surcharge_amount + self.tax_amount.unwrap_or_default()
    }

    pub fn get_surcharge_amount(&self) -> MinorUnit {
        self.surcharge_amount
    }

    pub fn get_tax_amount(&self) -> Option<MinorUnit> {
        self.tax_amount
    }
}

#[cfg(feature = "v1")]
#[derive(
    Debug,
    serde::Serialize,
    Clone,
    PartialEq,
    ToSchema,
    router_derive::PolymorphicSchema,
    SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct PaymentAttemptResponse {
    /// A unique identifier for this specific payment attempt.
    #[smithy(value_type = "String")]
    pub attempt_id: String,
    /// The status of the attempt
    #[schema(value_type = AttemptStatus, example = "charged")]
    #[smithy(value_type = "AttemptStatus")]
    pub status: enums::AttemptStatus,
    /// The payment attempt amount. Amount for the payment in lowest denomination of the currency. (i.e) in cents for USD denomination, in paisa for INR denomination etc.,
    #[schema(value_type = i64, example = 6540)]
    #[smithy(value_type = "i64")]
    pub amount: MinorUnit,
    /// The payment attempt tax_amount.
    #[schema(value_type = Option<i64>, example = 6540)]
    #[smithy(value_type = "Option<i64>")]
    pub order_tax_amount: Option<MinorUnit>,
    /// The currency of the amount of the payment attempt
    #[schema(value_type = Option<Currency>, example = "USD")]
    #[smithy(value_type = "Option<Currency>")]
    pub currency: Option<enums::Currency>,
    /// The name of the payment connector (e.g., 'stripe', 'adyen') used for this attempt.
    #[smithy(value_type = "Option<String>")]
    pub connector: Option<String>,
    /// A human-readable message from the connector explaining the error, if one occurred during this payment attempt.
    #[smithy(value_type = "Option<String>")]
    pub error_message: Option<String>,
    /// The payment method that is to be used
    #[schema(value_type = Option<PaymentMethod>, example = "bank_transfer")]
    #[smithy(value_type = "Option<PaymentMethod>")]
    pub payment_method: Option<enums::PaymentMethod>,
    /// A unique identifier for a payment provided by the connector
    #[smithy(value_type = "Option<String>")]
    pub connector_transaction_id: Option<String>,
    /// This is the instruction for capture/ debit the money from the users' card. On the other hand authorization refers to blocking the amount on the users' payment method.
    #[schema(value_type = Option<CaptureMethod>, example = "scheduled")]
    #[smithy(value_type = "Option<CaptureMethod>")]
    pub capture_method: Option<enums::CaptureMethod>,
    /// The transaction authentication can be set to undergo payer authentication. By default, the authentication will be marked as NO_THREE_DS
    #[schema(value_type = Option<AuthenticationType>, example = "no_three_ds", default = "three_ds")]
    #[smithy(value_type = "Option<AuthenticationType>")]
    pub authentication_type: Option<enums::AuthenticationType>,
    /// Time at which the payment attempt was created
    #[schema(value_type = PrimitiveDateTime, example = "2022-09-10T10:11:12Z")]
    #[serde(with = "common_utils::custom_serde::iso8601")]
    #[smithy(value_type = "String")]
    pub created_at: PrimitiveDateTime,
    /// Time at which the payment attempt was last modified
    #[schema(value_type = PrimitiveDateTime, example = "2022-09-10T10:11:12Z")]
    #[serde(with = "common_utils::custom_serde::iso8601")]
    #[smithy(value_type = "String")]
    pub modified_at: PrimitiveDateTime,
    /// If the payment was cancelled the reason will be provided here
    #[smithy(value_type = "Option<String>")]
    pub cancellation_reason: Option<String>,
    /// If this payment attempt is associated with a mandate (e.g., for a recurring or subsequent payment), this field will contain the ID of that mandate.
    #[schema(deprecated)]
    #[smithy(value_type = "Option<String>")]
    pub mandate_id: Option<String>,
    /// The error code returned by the connector if this payment attempt failed. This code is specific to the connector.
    #[smithy(value_type = "Option<String>")]
    pub error_code: Option<String>,
    /// If a tokenized (saved) payment method was used for this attempt, this field contains the payment token representing that payment method.
    #[smithy(value_type = "Option<String>")]
    pub payment_token: Option<String>,
    /// Additional data related to some connectors
    #[smithy(value_type = "Option<Object>")]
    pub connector_metadata: Option<serde_json::Value>,
    /// Payment Experience for the current payment
    #[schema(value_type = Option<PaymentExperience>, example = "redirect_to_url")]
    #[smithy(value_type = "Option<PaymentExperience>")]
    pub payment_experience: Option<enums::PaymentExperience>,
    /// Payment Method Type
    #[schema(value_type = Option<PaymentMethodType>, example = "google_pay")]
    #[smithy(value_type = "Option<PaymentMethodType>")]
    pub payment_method_type: Option<enums::PaymentMethodType>,
    /// The connector's own reference or transaction ID for this specific payment attempt. Useful for reconciliation with the connector.
    #[schema(value_type = Option<String>, example = "993672945374576J")]
    #[smithy(value_type = "Option<String>")]
    pub reference_id: Option<String>,
    /// The request reference ID sent to the connector for this payment attempt (for example, merchant `payment_id`, `attempt_id`, or a connector-compliant generated ID). Useful for reconciliation with the connector.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>, example = "pay_mbabizu24mvu3mela5njyhpit4")]
    #[smithy(value_type = "Option<String>")]
    pub connector_request_reference_id: Option<String>,
    /// (This field is not live yet)Error code unified across the connectors is received here if there was an error while calling connector
    #[smithy(value_type = "Option<String>")]
    pub unified_code: Option<String>,
    /// (This field is not live yet)Error message unified across the connectors is received here if there was an error while calling connector
    #[smithy(value_type = "Option<String>")]
    pub unified_message: Option<String>,
    /// Value passed in X-CLIENT-SOURCE header during payments confirm request by the client
    #[smithy(value_type = "Option<String>")]
    pub client_source: Option<String>,
    /// Value passed in X-CLIENT-VERSION header during payments confirm request by the client
    #[smithy(value_type = "Option<String>")]
    pub client_version: Option<String>,
    /// Complete error details containing unified, issuer, and connector-level error information
    #[schema(value_type = Option<PaymentErrorDetails>)]
    #[smithy(value_type = "Option<PaymentErrorDetails>")]
    pub error_details: Option<PaymentErrorDetails>,
}

#[cfg(feature = "v2")]
#[derive(Debug, serde::Serialize, Clone, PartialEq, ToSchema, router_derive::PolymorphicSchema)]
pub struct PaymentAttemptResponse {
    /// The global identifier for the payment attempt
    #[schema(value_type = String)]
    pub id: id_type::GlobalAttemptId,

    /// /// The status of the attempt
    #[schema(value_type = AttemptStatus, example = "charged")]
    pub status: enums::AttemptStatus,

    /// Amount related information for this payment and attempt
    pub amount: PaymentAttemptAmountDetails,

    /// Name of the connector that was used for the payment attempt.
    #[schema(example = "stripe")]
    pub connector: Option<String>,

    /// Error details for the payment if any
    pub error: Option<ErrorDetails>,

    /// The transaction authentication can be set to undergo payer authentication. By default, the authentication will be marked as NO_THREE_DS, as the 3DS method helps with more robust payer authentication
    #[schema(value_type = AuthenticationType, example = "no_three_ds", default = "three_ds")]
    pub authentication_type: api_enums::AuthenticationType,

    /// Date and time of Payment attempt creation
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub created_at: PrimitiveDateTime,

    /// Time at which the payment attempt was last modified
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub modified_at: PrimitiveDateTime,

    /// The reason for the cancellation of the payment attempt. Some connectors will have strict rules regarding the values this can have
    /// Cancellation reason will be validated at the connector level when building the request
    pub cancellation_reason: Option<String>,

    /// Payment token is the token used for temporary use in case the payment method is stored in vault
    #[schema(example = "187282ab-40ef-47a9-9206-5099ba31e432")]
    pub payment_token: Option<String>,

    /// Additional data related to some connectors
    #[schema(value_type = Option<ConnectorMetadata>)]
    pub connector_metadata: Option<pii::SecretSerdeValue>,

    /// Payment Experience for the current payment
    #[schema(value_type = Option<PaymentExperience>, example = "redirect_to_url")]
    pub payment_experience: Option<enums::PaymentExperience>,

    /// Payment method type for the payment attempt
    #[schema(value_type = Option<PaymentMethod>, example = "wallet")]
    pub payment_method_type: common_enums::PaymentMethod,

    /// The processor's reference for the payment.
    #[schema(value_type = Option<String>, example = "993672945374576J")]
    pub connector_reference_id: Option<String>,

    /// The payment method subtype for the payment attempt.
    #[schema(value_type = Option<PaymentMethodType>, example = "apple_pay")]
    pub payment_method_subtype: Option<api_enums::PaymentMethodType>,

    /// A unique identifier for a payment provided by the connector
    #[schema(value_type = String)]
    pub connector_payment_id: Option<common_utils::types::ConnectorTransactionId>,

    /// Identifier for Payment Method used for the payment attempt
    #[schema(value_type = Option<String>, example = "0a_pm_01926c58bc6e77c09e809964e72af8c8")]
    pub payment_method_id: Option<id_type::GlobalPaymentMethodId>,

    /// Value passed in X-CLIENT-SOURCE header during payments confirm request by the client
    pub client_source: Option<String>,

    /// Value passed in X-CLIENT-VERSION header during payments confirm request by the client
    pub client_version: Option<String>,

    /// Additional data that might be required by hyperswitch, to enable some specific features.
    pub feature_metadata: Option<PaymentAttemptFeatureMetadata>,

    /// The payment method information for the payment attempt
    pub payment_method_data: Option<PaymentMethodDataResponseWithBilling>,
}

#[cfg(feature = "v2")]
#[derive(Debug, serde::Serialize, Clone, ToSchema)]
pub struct PaymentAttemptRecordResponse {
    /// The global identifier for the payment attempt
    #[schema(value_type = String)]
    pub id: id_type::GlobalAttemptId,
    /// The status of the attempt
    #[schema(value_type = AttemptStatus, example = "charged")]
    pub status: enums::AttemptStatus,
    /// The amount of the payment attempt
    #[schema(value_type = i64, example = 6540)]
    pub amount: MinorUnit,
    /// Error details for the payment attempt, if any.
    /// This includes fields like error code, network advice code, and network decline code.
    pub error_details: Option<RecordAttemptErrorDetails>,
    /// Additional data that might be required by hyperswitch based on the requested features by the merchants.
    #[schema(value_type = Option<FeatureMetadata>)]
    pub payment_intent_feature_metadata: Option<FeatureMetadata>,
    /// Additional data that might be required by hyperswitch, to enable some specific features.
    pub payment_attempt_feature_metadata: Option<PaymentAttemptFeatureMetadata>,
    /// attempt created at timestamp
    pub created_at: PrimitiveDateTime,
}

#[cfg(feature = "v2")]
#[derive(Debug, serde::Serialize, Clone, ToSchema)]
#[schema(title = "Fully Managed Recovery")]
pub struct RecoveryPaymentsResponse {
    /// Unique identifier of the invoice in Hyperswitch against which the transaction has been recorded.
    #[schema(
        min_length = 30,
        max_length = 30,
        example = "pay_mbabizu24mvu3mela5njyhpit4",
        value_type = String,
    )]
    pub id: id_type::GlobalPaymentId,

    /// Current status of the payment after the transaction has been recorded.
    #[schema(value_type = IntentStatus, example = "failed", default = "requires_confirmation")]
    pub intent_status: api_enums::IntentStatus,

    /// Unique identifier of the invoice in the merchant's billing system against which the
    /// transaction is being recorded.
    #[schema(
        value_type = Option<String>,
        min_length = 30,
        max_length = 30,
        example = "invoice_mbabizu24mvu3mela5njyh"
    )]
    pub merchant_reference_id: Option<id_type::PaymentReferenceId>,
}

/// A transaction reported under Schedule Only Recovery (`revenue_recovery_trigger_model` is
/// `external_triggers`), accepted to be recorded right after the answer.
#[cfg(feature = "v2")]
#[derive(Debug, serde::Serialize, Clone, ToSchema)]
#[schema(title = "Schedule Only Recovery")]
pub struct RecoveryRequestAccepted {
    /// Unique identifier of the invoice in the merchant's billing system against which the
    /// transaction is being recorded.
    #[schema(
        value_type = String,
        min_length = 30,
        max_length = 30,
        example = "invoice_mbabizu24mvu3mela5njyh"
    )]
    pub merchant_reference_id: id_type::PaymentReferenceId,

    /// Unique identifier of the transaction at the payment connector.
    #[schema(example = "993672945374576J")]
    pub connector_transaction_id: String,
}

/// The answer to a reported transaction, which depends on whether the profile uses Fully Managed
/// Recovery or Schedule Only Recovery.
#[cfg(feature = "v2")]
#[derive(Debug, serde::Serialize, Clone, ToSchema)]
#[serde(untagged)]
pub enum RecoveryPaymentsCreateResponse {
    /// Under Fully Managed Recovery, the transaction is recorded before the answer.
    Recorded(RecoveryPaymentsResponse),
    /// Under Schedule Only Recovery, the transaction is recorded after the answer.
    Accepted(RecoveryRequestAccepted),
}

/// The next retry of an invoice under Schedule Only Recovery, where the merchant triggers the
/// retries, sent by webhook after each transaction the merchant reports.
#[cfg(feature = "v2")]
#[derive(Debug, serde::Serialize, Clone, ToSchema)]
pub struct RecoveryRetryWebhookDetails {
    /// Unique identifier of the invoice in Hyperswitch.
    #[schema(
        min_length = 30,
        max_length = 30,
        example = "pay_mbabizu24mvu3mela5njyhpit4",
        value_type = String,
    )]
    pub id: id_type::GlobalPaymentId,

    /// Unique identifier of the invoice in the merchant's billing system.
    #[schema(
        value_type = String,
        min_length = 30,
        max_length = 30,
        example = "invoice_mbabizu24mvu3mela5njyh"
    )]
    pub merchant_reference_id: id_type::PaymentReferenceId,

    /// When to trigger the next retry, or why none is scheduled.
    #[schema(value_type = RecoveryNextRetry)]
    #[serde(flatten)]
    pub next_retry: common_payments_types::RecoveryNextRetry,
}

#[cfg(feature = "v2")]
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize, PartialEq, ToSchema)]
pub struct PaymentAttemptFeatureMetadata {
    /// Revenue recovery metadata that might be required by hyperswitch.
    pub revenue_recovery: Option<PaymentAttemptRevenueRecoveryData>,
}

#[cfg(feature = "v2")]
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize, PartialEq, ToSchema)]
pub struct PaymentAttemptRevenueRecoveryData {
    /// Flag to find out whether an attempt was created by external or internal system.
    #[schema(value_type = Option<TriggeredBy>, example = "internal")]
    pub attempt_triggered_by: common_enums::TriggeredBy,
    // stripe specific field used to identify duplicate attempts.
    #[schema(value_type = Option<String>, example = "ch_123abc456def789ghi012klmn")]
    pub charge_id: Option<String>,
    /// Whether the customer was present for the transaction of this attempt, as reported. Absent
    /// when it was not reported, and on attempts recorded before this was kept.
    #[schema(value_type = Option<PresenceOfCustomerDuringPayment>, example = "absent")]
    pub customer_present: Option<common_enums::PresenceOfCustomerDuringPayment>,
    /// How the payment method of this attempt's transaction is set up for future use, as reported.
    /// Absent when it was not reported, and on attempts recorded before this was kept.
    #[schema(value_type = Option<FutureUsage>, example = "off_session")]
    pub setup_future_usage: Option<common_enums::FutureUsage>,
    /// Id of the recovery request that recorded this transaction, for a transaction the merchant
    /// reported on a profile whose retries it triggers.
    #[schema(value_type = Option<String>, example = "revenue_recovery_6JkQbHp7Wbq3cXUtvTqV")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery_request_id: Option<String>,
}

#[derive(
    Default,
    Debug,
    serde::Serialize,
    Clone,
    PartialEq,
    ToSchema,
    router_derive::PolymorphicSchema,
    SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct CaptureResponse {
    /// A unique identifier for this specific capture operation.
    #[smithy(value_type = "String")]
    pub capture_id: String,
    /// The status of the capture
    #[schema(value_type = CaptureStatus, example = "charged")]
    #[smithy(value_type = "CaptureStatus")]
    pub status: enums::CaptureStatus,
    /// The capture amount. Amount for the payment in lowest denomination of the currency. (i.e) in cents for USD denomination, in paisa for INR denomination etc.,
    #[schema(value_type = i64, example = 6540)]
    #[smithy(value_type = "i64")]
    pub amount: MinorUnit,
    /// The currency of the amount of the capture
    #[schema(value_type = Option<Currency>, example = "USD")]
    #[smithy(value_type = "Option<Currency>")]
    pub currency: Option<enums::Currency>,
    /// The name of the payment connector that processed this capture.
    #[smithy(value_type = "String")]
    pub connector: String,
    /// The ID of the payment attempt that was successfully authorized and subsequently captured by this operation.
    #[smithy(value_type = "String")]
    pub authorized_attempt_id: String,
    /// A unique identifier for this capture provided by the connector
    #[smithy(value_type = "Option<String>")]
    pub connector_capture_id: Option<String>,
    /// Sequence number of this capture, in the series of captures made for the parent attempt
    #[smithy(value_type = "i16")]
    pub capture_sequence: i16,
    /// A human-readable message from the connector explaining why this capture operation failed, if applicable.
    #[smithy(value_type = "Option<String>")]
    pub error_message: Option<String>,
    /// The error code returned by the connector if this capture operation failed. This code is connector-specific.
    #[smithy(value_type = "Option<String>")]
    pub error_code: Option<String>,
    /// A more detailed reason from the connector explaining the capture failure, if available.
    #[smithy(value_type = "Option<String>")]
    pub error_reason: Option<String>,
    /// The connector's own reference or transaction ID for this specific capture operation. Useful for reconciliation.
    #[smithy(value_type = "Option<String>")]
    pub reference_id: Option<String>,
}

#[derive(Default, Debug, serde::Deserialize, serde::Serialize, Clone, Copy, PartialEq, Eq)]
pub enum Amount {
    Value(NonZeroI64),
    #[default]
    Zero,
}

impl From<Amount> for MinorUnit {
    fn from(amount: Amount) -> Self {
        match amount {
            Amount::Value(val) => Self::new(val.get()),
            Amount::Zero => Self::new(0),
        }
    }
}

impl From<MinorUnit> for Amount {
    fn from(minor_unit: MinorUnit) -> Self {
        match minor_unit.get_amount_as_i64() {
            0 => Self::Zero,
            val => NonZeroI64::new(val).map_or(Self::Zero, Self::Value),
        }
    }
}
#[derive(Default, Debug, serde::Deserialize, serde::Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct PaymentsRedirectRequest {
    pub payment_id: id_type::PaymentId,
    pub merchant_id: id_type::MerchantId,
    pub connector: String,
    pub param: String,
}

#[derive(Default, Debug, serde::Deserialize, serde::Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct VerifyRequest {
    // The merchant_id is generated through api key
    // and is later passed in the struct
    pub merchant_id: Option<String>,
    pub customer_id: Option<id_type::CustomerId>,
    pub email: Option<Email>,
    pub name: Option<Secret<String>>,
    pub phone: Option<Secret<String>>,
    pub phone_country_code: Option<String>,
    pub payment_method: Option<api_enums::PaymentMethod>,
    pub payment_method_data: Option<PaymentMethodData>,
    pub payment_token: Option<String>,
    pub mandate_data: Option<MandateData>,
    pub setup_future_usage: Option<api_enums::FutureUsage>,
    pub off_session: Option<bool>,
    pub client_secret: Option<String>,
    pub merchant_connector_details: Option<admin::MerchantConnectorDetailsWrap>,
}

/// Passing this object during payments creates a mandate. The `mandate_type` sub-object is passed by the server.
// The fields on this struct are optional, as we want to allow the merchant to provide partial
// information about creating mandates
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
#[serde(deny_unknown_fields)]
#[schema(deprecated)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct MandateData {
    /// A way to update the mandate's payment method details
    #[smithy(value_type = "Option<String>")]
    pub update_mandate_id: Option<String>,
    /// A consent from the customer to store the payment method
    #[schema(value_type = Option<CustomerAcceptance>)]
    #[smithy(value_type = "Option<CustomerAcceptance>")]
    pub customer_acceptance: Option<common_payments_types::CustomerAcceptance>,
    /// A way to select the type of mandate used
    #[smithy(value_type = "Option<MandateType>")]
    pub mandate_type: Option<MandateType>,
}

#[derive(Clone, Eq, PartialEq, Copy, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct SingleUseMandate {
    pub amount: MinorUnit,
    pub currency: api_enums::Currency,
}

#[derive(
    Clone,
    Eq,
    PartialEq,
    Debug,
    Default,
    ToSchema,
    serde::Serialize,
    serde::Deserialize,
    SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
/// The maximum amount, currency and validity period allowed for payments under the mandate.
pub struct MandateAmountData {
    /// The maximum amount to be debited for the mandate transaction
    #[schema(value_type = i64, example = 6540)]
    #[smithy(value_type = "Option<i64>")]
    pub amount: MinorUnit,
    /// The currency for the transaction
    #[schema(value_type = Currency, example = "USD")]
    #[smithy(value_type = "Currency")]
    pub currency: api_enums::Currency,
    /// When the mandate starts, as an ISO 8601 date-time.
    #[schema(example = "2022-09-10T00:00:00Z")]
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    #[smithy(value_type = "Option<PrimitiveDateTime>")]
    pub start_date: Option<PrimitiveDateTime>,
    /// When the mandate ends, as an ISO 8601 date-time.
    #[schema(example = "2023-09-10T23:59:59Z")]
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    #[smithy(value_type = "Option<PrimitiveDateTime>")]
    pub end_date: Option<PrimitiveDateTime>,
    /// Additional details required by mandate
    #[schema(value_type = Option<Object>, example = r#"{
        "frequency": "DAILY"
    }"#)]
    #[smithy(value_type = "Option<Object>")]
    #[schema(value_type = Option<Object>)]
    pub metadata: Option<untrusted_input::SecretUntrustedJson>,
}

/// Whether the mandate can be used once (`single_use`) or many times (`multi_use`), and the amount and validity period it allows.
#[derive(
    Eq, PartialEq, Debug, serde::Deserialize, serde::Serialize, Clone, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum MandateType {
    /// If the mandate should only be valid for 1 off-session use
    #[schema(title = "Single use")]
    #[smithy(value_type = "MandateAmountData")]
    SingleUse(MandateAmountData),
    /// If the mandate should be valid for multiple debits
    #[schema(title = "Multi use")]
    #[smithy(value_type = "Option<MandateAmountData>")]
    MultiUse(Option<MandateAmountData>),
}

impl Default for MandateType {
    fn default() -> Self {
        Self::MultiUse(None)
    }
}

#[derive(
    Debug, serde::Deserialize, serde::Serialize, Clone, Eq, PartialEq, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
/// Details from the card network about a declined payment.
pub struct NetworkDetails {
    /// The advice code the card network returned with the decline.
    #[smithy(value_type = "Option<String>")]
    pub network_advice_code: Option<String>,
}

/// The card details for a card payment.
#[derive(
    Default,
    Eq,
    PartialEq,
    Clone,
    Debug,
    serde::Deserialize,
    serde::Serialize,
    ToSchema,
    SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct Card {
    /// The card number.
    #[schema(value_type = String, example = "4242424242424242")]
    #[smithy(value_type = "String")]
    pub card_number: CardNumber,

    /// The card's expiry month.
    #[schema(value_type = String, example = "12")]
    #[smithy(value_type = "String")]
    pub card_exp_month: Secret<String>,

    /// The card's expiry year, as two or four digits (for example `30` or `2030`)
    #[schema(value_type = String, example = "2030")]
    #[smithy(value_type = "String")]
    pub card_exp_year: Secret<String>,

    /// The cardholder's name.
    #[schema(value_type = String, example = "John Test")]
    #[smithy(value_type = "Option<String>")]
    pub card_holder_name: Option<Secret<String>>,

    /// The card's CVC.
    #[schema(value_type = String, example = "242")]
    #[smithy(value_type = "String")]
    pub card_cvc: Secret<String>,

    /// The name of the issuer of card
    #[schema(example = "chase")]
    #[smithy(value_type = "Option<String>")]
    pub card_issuer: Option<String>,

    /// The card network for the card
    #[schema(value_type = Option<CardNetwork>, example = "Visa")]
    #[smithy(value_type = "Option<CardNetwork>")]
    pub card_network: Option<api_enums::CardNetwork>,

    /// The card type, for example `CREDIT` or `DEBIT`.
    #[schema(example = "CREDIT")]
    #[smithy(value_type = "Option<String>")]
    pub card_type: Option<String>,

    /// The product the card is issued under, e.g. `CLASSIC` or `ELECTRON`
    #[schema(example = "CLASSIC")]
    #[smithy(value_type = "Option<String>")]
    pub card_subtype: Option<String>,

    /// The segment the card is issued to
    #[schema(value_type = Option<CardSegmentType>, example = "consumer")]
    #[smithy(value_type = "Option<CardSegmentType>")]
    pub card_segment_type: Option<api_enums::CardSegmentType>,

    /// How the card is funded. More granular than `card_type`, which collapses
    /// deferred debit and charge cards.
    #[schema(value_type = Option<FundingSource>, example = "CREDIT")]
    #[smithy(value_type = "Option<FundingSource>")]
    pub funding_source: Option<api_enums::FundingSource>,

    /// The name of the country where the card was issued, for example `INDIA`.
    #[schema(example = "INDIA")]
    #[smithy(value_type = "Option<String>")]
    pub card_issuing_country: Option<String>,

    /// The two-letter code (ISO 3166-1 alpha-2) of the country where the card was issued, for example `IN`.
    #[schema(example = "IN")]
    #[smithy(value_type = "Option<String>")]
    pub card_issuing_country_code: Option<String>,

    /// A code identifying the bank that issued the card, for example `JP_AMEX`.
    #[schema(example = "JP_AMEX")]
    #[smithy(value_type = "Option<String>")]
    pub bank_code: Option<String>,
    /// The card holder's nickname.
    #[schema(value_type = Option<String>, example = "John Test")]
    #[smithy(value_type = "Option<String>")]
    pub nick_name: Option<Secret<String>>,
}

/// Card details without a CVC.
#[derive(
    Default,
    Eq,
    PartialEq,
    Clone,
    Debug,
    serde::Deserialize,
    serde::Serialize,
    ToSchema,
    SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct CardWithNoCVC {
    /// The card number.
    #[schema(value_type = String, example = "4242424242424242")]
    #[smithy(value_type = "String")]
    pub card_number: CardNumber,

    /// The card's expiry month.
    #[schema(value_type = String, example = "12")]
    #[smithy(value_type = "String")]
    pub card_exp_month: Secret<String>,

    /// The card's expiry year, as two or four digits (for example `30` or `2030`)
    #[schema(value_type = String, example = "2030")]
    #[smithy(value_type = "String")]
    pub card_exp_year: Secret<String>,

    /// The cardholder's name.
    #[schema(value_type = String, example = "John Test")]
    #[smithy(value_type = "Option<String>")]
    pub card_holder_name: Option<Secret<String>>,

    /// The name of the issuer of card
    #[schema(example = "chase")]
    #[smithy(value_type = "Option<String>")]
    pub card_issuer: Option<String>,

    /// The card network for the card
    #[schema(value_type = Option<CardNetwork>, example = "Visa")]
    #[smithy(value_type = "Option<CardNetwork>")]
    pub card_network: Option<api_enums::CardNetwork>,

    /// The card type, for example `CREDIT` or `DEBIT`.
    #[schema(example = "CREDIT")]
    #[smithy(value_type = "Option<String>")]
    pub card_type: Option<String>,

    /// The product the card is issued under, e.g. `CLASSIC` or `ELECTRON`
    #[schema(example = "CLASSIC")]
    #[smithy(value_type = "Option<String>")]
    pub card_subtype: Option<String>,

    /// The segment the card is issued to
    #[schema(value_type = Option<CardSegmentType>, example = "consumer")]
    #[smithy(value_type = "Option<CardSegmentType>")]
    pub card_segment_type: Option<api_enums::CardSegmentType>,

    /// How the card is funded. More granular than `card_type`, which collapses
    /// deferred debit and charge cards.
    #[schema(value_type = Option<FundingSource>, example = "CREDIT")]
    #[smithy(value_type = "Option<FundingSource>")]
    pub funding_source: Option<api_enums::FundingSource>,

    /// The country where the card was issued, for example `INDIA`.
    #[schema(example = "INDIA")]
    #[smithy(value_type = "Option<String>")]
    pub card_issuing_country: Option<String>,

    /// The two-letter code of the country where the card was issued, for example `IN`.
    #[schema(example = "IN")]
    #[smithy(value_type = "Option<String>")]
    pub card_issuing_country_code: Option<String>,

    /// A code identifying the bank that issued the card, for example `JP_AMEX`.
    #[schema(example = "JP_AMEX")]
    #[smithy(value_type = "Option<String>")]
    pub bank_code: Option<String>,
    /// The card holder's nickname.
    #[schema(value_type = Option<String>, example = "John Test")]
    #[smithy(value_type = "Option<String>")]
    pub nick_name: Option<Secret<String>>,
}

impl From<Card> for CardWithNoCVC {
    fn from(card: Card) -> Self {
        let Card {
            card_number,
            card_exp_month,
            card_exp_year,
            card_holder_name,
            card_cvc: _,
            card_issuer,
            card_network,
            card_type,
            card_subtype,
            card_segment_type,
            funding_source,
            card_issuing_country,
            card_issuing_country_code,
            bank_code,
            nick_name,
        } = card;
        Self {
            card_number,
            card_exp_month,
            card_exp_year,
            card_holder_name,
            card_issuer,
            card_network,
            card_type,
            card_subtype,
            card_segment_type,
            funding_source,
            card_issuing_country,
            card_issuing_country_code,
            bank_code,
            nick_name,
        }
    }
}

#[cfg(feature = "v2")]
impl TryFrom<payment_methods::CardDetail> for Card {
    type Error = error_stack::Report<ValidationError>;

    fn try_from(value: payment_methods::CardDetail) -> Result<Self, Self::Error> {
        use common_utils::ext_traits::OptionExt;

        let payment_methods::CardDetail {
            card_number,
            card_exp_month,
            card_exp_year,
            card_holder_name,
            nick_name,
            card_network,
            card_issuer,
            card_subtype,
            card_segment_type,
            funding_source,
            card_cvc,
            ..
        } = value;

        let card_cvc = card_cvc.get_required_value("card_cvc")?;

        Ok(Self {
            card_number,
            card_exp_month,
            card_exp_year,
            card_holder_name,
            card_cvc,
            card_issuer,
            card_network,
            card_type: None,
            card_subtype,
            card_segment_type,
            funding_source,
            card_issuing_country: None,
            card_issuing_country_code: None,
            bank_code: None,
            nick_name,
        })
    }
}

#[derive(Default, Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema)]
pub struct ExtendedCardInfo {
    /// The card number.
    #[schema(value_type = String, example = "4242424242424242")]
    pub card_number: CardNumber,

    /// The card's expiry month.
    #[schema(value_type = String, example = "12")]
    pub card_exp_month: Secret<String>,

    /// The card's expiry year.
    #[schema(value_type = String, example = "30")]
    pub card_exp_year: Secret<String>,

    /// The cardholder's name.
    #[schema(value_type = String, example = "John Test")]
    pub card_holder_name: Option<Secret<String>>,

    /// The card's CVC.
    #[schema(value_type = String, example = "242")]
    pub card_cvc: Secret<String>,

    /// The name of the issuer of card
    #[schema(example = "chase")]
    pub card_issuer: Option<String>,

    /// The card network for the card
    #[schema(value_type = Option<CardNetwork>, example = "Visa")]
    pub card_network: Option<api_enums::CardNetwork>,

    #[schema(example = "CREDIT")]
    pub card_type: Option<String>,

    #[schema(example = "INDIA")]
    pub card_issuing_country: Option<String>,

    #[schema(example = "JP_AMEX")]
    pub bank_code: Option<String>,
}

impl From<Card> for ExtendedCardInfo {
    fn from(value: Card) -> Self {
        Self {
            card_number: value.card_number,
            card_exp_month: value.card_exp_month,
            card_exp_year: value.card_exp_year,
            card_holder_name: value.card_holder_name,
            card_cvc: value.card_cvc,
            card_issuer: value.card_issuer,
            card_network: value.card_network,
            card_type: value.card_type,
            card_issuing_country: value.card_issuing_country,
            bank_code: value.bank_code,
        }
    }
}

impl GetAddressFromPaymentMethodData for Card {
    fn get_billing_address(&self) -> Option<Address> {
        // Create billing address if first_name is some or if it is not ""
        self.card_holder_name
            .as_ref()
            .filter(|card_holder_name| !card_holder_name.is_empty_after_trim())
            .map(|card_holder_name| {
                // Split the `card_holder_name` into `first_name` and `last_name` based on the
                // first occurrence of ' '. For example
                // John Wheat Dough
                // first_name -> John
                // last_name -> Wheat Dough
                card_holder_name.peek().split_whitespace()
            })
            .map(|mut card_holder_name_iter| {
                let first_name = card_holder_name_iter
                    .next()
                    .map(ToOwned::to_owned)
                    .map(Secret::new);

                let last_name = card_holder_name_iter.collect::<Vec<_>>().join(" ");
                let last_name = if last_name.is_empty_after_trim() {
                    None
                } else {
                    Some(Secret::new(last_name))
                };

                AddressDetails {
                    first_name,
                    last_name,
                    ..Default::default()
                }
            })
            .map(|address_details| Address {
                address: Some(address_details),
                phone: None,
                email: None,
            })
    }
}

impl GetAddressFromPaymentMethodData for CardWithNoCVC {
    fn get_billing_address(&self) -> Option<Address> {
        self.card_holder_name
            .as_ref()
            .filter(|card_holder_name| !card_holder_name.is_empty_after_trim())
            .map(|card_holder_name| card_holder_name.peek().split_whitespace())
            .map(|mut card_holder_name_iter| {
                let first_name = card_holder_name_iter
                    .next()
                    .map(ToOwned::to_owned)
                    .map(Secret::new);

                let last_name = card_holder_name_iter.collect::<Vec<_>>().join(" ");
                let last_name = if last_name.is_empty_after_trim() {
                    None
                } else {
                    Some(Secret::new(last_name))
                };

                AddressDetails {
                    first_name,
                    last_name,
                    ..Default::default()
                }
            })
            .map(|address_details| Address {
                address: Some(address_details),
                phone: None,
                email: None,
            })
    }
}

/// The cardholder name and CVC to use with a saved card.
#[derive(
    Eq,
    PartialEq,
    Debug,
    serde::Deserialize,
    serde::Serialize,
    Clone,
    ToSchema,
    Default,
    SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct CardToken {
    /// The cardholder's name.
    #[schema(value_type = String, example = "John Test")]
    #[smithy(value_type = "Option<String>")]
    pub card_holder_name: Option<Secret<String>>,

    /// The card's CVC.
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub card_cvc: Option<Secret<String>>,

    /// Token referencing a CVC vaulted in the hyperswitch (self-hosted) vault. Used by the
    /// self-hosted default-vault repeat-customer flow, where the card is referenced by the
    /// top-level `payment_token` and the freshly-tokenized CVC arrives as this token; the server
    /// resolves it to the raw CVC. Not used by the external vault proxy flow.
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub card_cvc_token: Option<Secret<String>>,
}

/// Card token data carried by the external vault proxy `vault_card_token` variant. Its
/// `card_cvc` is a vault token detokenized on the wire by the external vault (e.g. VGS). Kept as a
/// distinct type from [`CardToken`] so the self-hosted `card_cvc_token` field does not leak into
/// the proxy contract.
#[derive(
    Eq,
    PartialEq,
    Debug,
    serde::Deserialize,
    serde::Serialize,
    Clone,
    ToSchema,
    Default,
    SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct VaultCardToken {
    /// The cardholder's name.
    #[schema(value_type = String, example = "John Test")]
    #[smithy(value_type = "Option<String>")]
    pub card_holder_name: Option<Secret<String>>,

    /// The CVC number for the card (a vault token for the external vault proxy flow)
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub card_cvc: Option<Secret<String>>,
}

/// Apple Pay / Google Pay held in an external vault, for external vault proxy payments.
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize, ToSchema, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ProxyWalletData {
    #[schema(title = "ProxyApplePayData")]
    ApplePay(Box<ProxyApplePayData>),
    #[schema(title = "ProxyGooglePayData")]
    GooglePay(Box<ProxyGooglePayData>),
}

/// Decrypted Apple Pay payment data as vault tokens.
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize, ToSchema, Eq, PartialEq)]
pub struct ProxyApplePayPredecryptData {
    /// Vault token for the device PAN (DPAN)
    #[schema(value_type = String, example = "token_9wcXDRVkfEtLEsSnYKgQ")]
    pub application_primary_account_number: Secret<String>,
    /// Vault token for the DPAN expiry month (the vault holds MM)
    #[schema(value_type = String, example = "token_9wcXDRVkfEtLEsSnYKgQ")]
    pub application_expiration_month: Secret<String>,
    /// Vault token for the DPAN expiry year (the vault holds YYYY)
    #[schema(value_type = String, example = "token_9wcXDRVkfEtLEsSnYKgQ")]
    pub application_expiration_year: Secret<String>,
    /// The cryptogram and ECI, as vault tokens
    pub payment_data: ProxyApplePayCryptogramData,
    /// Vault token for the device manufacturer identifier; omit it when the vault holds none
    #[schema(value_type = Option<String>, example = "token_9wcXDRVkfEtLEsSnYKgQ")]
    pub device_manufacturer_identifier: Option<Secret<String>>,
}

/// Apple Pay cryptogram data as vault tokens.
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize, ToSchema, Eq, PartialEq)]
pub struct ProxyApplePayCryptogramData {
    /// Vault token for the one-time cryptogram
    #[schema(value_type = String, example = "token_9wcXDRVkfEtLEsSnYKgQ")]
    pub online_payment_cryptogram: Secret<String>,
    /// Vault token for the ECI; omit it when the vault holds none
    #[schema(value_type = Option<String>, example = "token_9wcXDRVkfEtLEsSnYKgQ")]
    pub eci_indicator: Option<Secret<String>>,
}

/// Decrypted Google Pay payment data as vault tokens.
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize, ToSchema, Eq, PartialEq)]
pub struct ProxyGPayPredecryptData {
    /// Vault token for the device PAN (DPAN)
    #[schema(value_type = String, example = "token_9wcXDRVkfEtLEsSnYKgQ")]
    pub application_primary_account_number: Secret<String>,
    /// Vault token for the DPAN expiry month (the vault holds MM)
    #[schema(value_type = String, example = "token_9wcXDRVkfEtLEsSnYKgQ")]
    pub card_exp_month: Secret<String>,
    /// Vault token for the DPAN expiry year (the vault holds YYYY)
    #[schema(value_type = String, example = "token_9wcXDRVkfEtLEsSnYKgQ")]
    pub card_exp_year: Secret<String>,
    /// Vault token for the one-time cryptogram
    #[schema(value_type = String, example = "token_9wcXDRVkfEtLEsSnYKgQ")]
    pub cryptogram: Secret<String>,
    /// Vault token for the ECI; omit it when the vault holds none
    #[schema(value_type = Option<String>, example = "token_9wcXDRVkfEtLEsSnYKgQ")]
    pub eci_indicator: Option<Secret<String>>,
    /// Vault token for the authentication method (`PAN_ONLY` or `CRYPTOGRAM_3DS`)
    #[schema(value_type = Option<String>, example = "token_9wcXDRVkfEtLEsSnYKgQ")]
    pub auth_method: Option<Secret<String>>,
}

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize, ToSchema, Eq, PartialEq)]
pub struct ProxyApplePayData {
    /// The decrypted payment data of Apple Pay, as vault tokens
    pub payment_data: ProxyApplePayPredecryptData,
    /// The card shown in the Apple Pay sheet (display name, network, type)
    pub payment_method: ApplepayPaymentMethod,
    /// The Apple Pay transaction identifier, passed to processors that accept it
    pub transaction_identifier: Option<String>,
}

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize, ToSchema, Eq, PartialEq)]
pub struct ProxyGooglePayData {
    /// The type of payment method, e.g. CARD
    #[serde(rename = "type")]
    pub pm_type: String,
    /// User-facing description of the payment method, e.g. Visa 1111
    pub description: String,
    /// The card network and last four digits shown in the Google Pay sheet
    pub info: GooglePayPaymentMethodInfo,
    /// The decrypted tokenization data of Google Pay, as vault tokens
    pub tokenization_data: ProxyGPayPredecryptData,
}

impl ProxyWalletData {
    pub fn get_payment_method_type(&self) -> api_enums::PaymentMethodType {
        match self {
            Self::ApplePay(_) => api_enums::PaymentMethodType::ApplePay,
            Self::GooglePay(_) => api_enums::PaymentMethodType::GooglePay,
        }
    }

    /// Keyed by path under the wallet; optional tokens are `None` when omitted.
    pub fn get_vault_tokens(&self) -> Vec<(&'static str, Option<&Secret<String>>)> {
        match self {
            Self::ApplePay(apple_pay) => {
                let data = &apple_pay.payment_data;
                vec![
                    (
                        "apple_pay.payment_data.application_primary_account_number",
                        Some(&data.application_primary_account_number),
                    ),
                    (
                        "apple_pay.payment_data.application_expiration_month",
                        Some(&data.application_expiration_month),
                    ),
                    (
                        "apple_pay.payment_data.application_expiration_year",
                        Some(&data.application_expiration_year),
                    ),
                    (
                        "apple_pay.payment_data.payment_data.online_payment_cryptogram",
                        Some(&data.payment_data.online_payment_cryptogram),
                    ),
                    (
                        "apple_pay.payment_data.payment_data.eci_indicator",
                        data.payment_data.eci_indicator.as_ref(),
                    ),
                    (
                        "apple_pay.payment_data.device_manufacturer_identifier",
                        data.device_manufacturer_identifier.as_ref(),
                    ),
                ]
            }
            Self::GooglePay(google_pay) => {
                let data = &google_pay.tokenization_data;
                vec![
                    (
                        "google_pay.tokenization_data.application_primary_account_number",
                        Some(&data.application_primary_account_number),
                    ),
                    (
                        "google_pay.tokenization_data.card_exp_month",
                        Some(&data.card_exp_month),
                    ),
                    (
                        "google_pay.tokenization_data.card_exp_year",
                        Some(&data.card_exp_year),
                    ),
                    (
                        "google_pay.tokenization_data.cryptogram",
                        Some(&data.cryptogram),
                    ),
                    (
                        "google_pay.tokenization_data.eci_indicator",
                        data.eci_indicator.as_ref(),
                    ),
                    (
                        "google_pay.tokenization_data.auth_method",
                        data.auth_method.as_ref(),
                    ),
                ]
            }
        }
    }
}

/// Details for card payments that redirect the customer. Use the key for the method, for example `knet`.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum CardRedirectData {
    /// No details needed. The customer is redirected to KNET to pay.
    #[smithy(nested_value_type)]
    #[schema(title = "KNET")]
    Knet {},
    /// No details needed. The customer is redirected to Benefit to pay.
    #[smithy(nested_value_type)]
    #[schema(title = "Benefit")]
    Benefit {},
    /// No details needed. The customer is redirected to MoMo ATM to pay.
    #[smithy(nested_value_type)]
    #[schema(title = "MoMo ATM")]
    MomoAtm {},
    /// No details needed. The customer is redirected to pay by card.
    #[smithy(nested_value_type)]
    #[schema(title = "Card redirect")]
    CardRedirect {},
}

/// Details for a buy now, pay later payment. Use the key for the provider, for example `klarna_redirect`.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum PayLaterData {
    /// For KlarnaRedirect as PayLater Option
    #[smithy(nested_value_type)]
    #[schema(title = "Klarna redirect")]
    KlarnaRedirect {
        /// The customer's billing email address.
        #[schema(value_type = Option<String>)]
        #[smithy(value_type = "Option<String>")]
        billing_email: Option<Email>,
        /// The billing country, as a two-letter ISO country code.
        #[schema(value_type = Option<CountryAlpha2>, example = "US")]
        #[smithy(value_type = "Option<CountryAlpha2>")]
        billing_country: Option<api_enums::CountryAlpha2>,
    },
    /// For Klarna Sdk as PayLater Option
    #[smithy(nested_value_type)]
    #[schema(title = "Klarna SDK")]
    KlarnaSdk {
        /// The token for the sdk workflow
        #[smithy(value_type = "String")]
        token: String,
    },
    /// For Affirm redirect as PayLater Option
    #[smithy(nested_value_type)]
    #[schema(title = "Affirm redirect")]
    AffirmRedirect {},
    /// For AfterpayClearpay redirect as PayLater Option
    #[smithy(nested_value_type)]
    #[schema(title = "Afterpay Clearpay redirect")]
    AfterpayClearpayRedirect {
        /// The customer's billing email address.
        #[schema(value_type = Option<String>)]
        #[smithy(value_type = "Option<String>")]
        billing_email: Option<Email>,
        /// The customer's billing name.
        #[schema(value_type = Option<String>)]
        #[smithy(value_type = "Option<String>")]
        billing_name: Option<Secret<String>>,
    },
    /// For PayBright Redirect as PayLater Option
    #[smithy(nested_value_type)]
    #[schema(title = "PayBright redirect")]
    PayBrightRedirect {},
    /// For Flexiti Redirect as PayLater long term finance Option
    #[smithy(nested_value_type)]
    #[schema(title = "Flexiti redirect")]
    FlexitiRedirect {},
    /// For WalleyRedirect as PayLater Option
    #[smithy(nested_value_type)]
    #[schema(title = "Walley redirect")]
    WalleyRedirect {},
    /// For Alma Redirection as PayLater Option
    #[smithy(nested_value_type)]
    #[schema(title = "Alma redirect")]
    AlmaRedirect {},
    /// No details needed. The customer is redirected to Atome to pay.
    #[smithy(nested_value_type)]
    #[schema(title = "Atome redirect")]
    AtomeRedirect {},
    /// No details needed. The customer is redirected to Bread Pay to pay.
    #[smithy(nested_value_type)]
    #[schema(title = "Bread Pay redirect")]
    BreadpayRedirect {},
    /// No details needed. The customer is redirected to PayJustNow to pay.
    #[schema(title = "PayJustNow redirect")]
    PayjustnowRedirect {},
}

impl GetAddressFromPaymentMethodData for PayLaterData {
    fn get_billing_address(&self) -> Option<Address> {
        match self {
            Self::KlarnaRedirect {
                billing_email,
                billing_country,
            } => {
                let address_details = AddressDetails {
                    country: *billing_country,
                    ..AddressDetails::default()
                };

                Some(Address {
                    address: Some(address_details),
                    email: billing_email.clone(),
                    phone: None,
                })
            }
            Self::AfterpayClearpayRedirect {
                billing_email,
                billing_name,
            } => {
                let address_details = AddressDetails {
                    first_name: billing_name.clone(),
                    ..AddressDetails::default()
                };

                Some(Address {
                    address: Some(address_details),
                    email: billing_email.clone(),
                    phone: None,
                })
            }
            Self::PayBrightRedirect {}
            | Self::FlexitiRedirect {}
            | Self::WalleyRedirect {}
            | Self::AlmaRedirect {}
            | Self::KlarnaSdk { .. }
            | Self::AffirmRedirect {}
            | Self::AtomeRedirect {}
            | Self::BreadpayRedirect {}
            | Self::PayjustnowRedirect {} => None,
        }
    }
}

/// The bank account to debit. Use the key for the bank debit method, for example `sepa_bank_debit`.
#[derive(
    serde::Deserialize, serde::Serialize, Debug, Clone, ToSchema, Eq, PartialEq, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum BankDebitData {
    /// Payment Method data for Ach bank debit
    #[smithy(nested_value_type)]
    #[schema(title = "ACH bank debit")]
    AchBankDebit {
        /// Billing details for bank debit
        #[smithy(value_type = "Option<BankDebitBilling>")]
        billing_details: Option<BankDebitBilling>,
        /// Account number for ach bank debit payment
        #[schema(value_type = String, example = "000123456789")]
        #[smithy(value_type = "String")]
        account_number: Secret<String>,
        /// Routing number for ach bank debit payment
        #[schema(value_type = String, example = "110000000")]
        #[smithy(value_type = "String")]
        routing_number: Secret<String>,

        /// The account holder's name.
        #[schema(value_type = String, example = "John Doe")]
        #[smithy(value_type = "Option<String>")]
        bank_account_holder_name: Option<Secret<String>>,

        /// The account holder's bank.
        #[schema(value_type = String, example = "ACH")]
        #[smithy(value_type = "Option<BankNames>")]
        bank_name: Option<common_enums::BankNames>,

        /// The type of bank account, for example `checking` or `savings`.
        #[schema(value_type = String, example = "checking")]
        #[smithy(value_type = "Option<BankType>")]
        bank_type: Option<common_enums::BankType>,

        /// Who holds the account: `personal` or `business`.
        #[schema(value_type = String, example = "personal")]
        #[smithy(value_type = "Option<BankHolderType>")]
        bank_holder_type: Option<common_enums::BankHolderType>,
    },
    /// The SEPA bank account to debit.
    #[smithy(nested_value_type)]
    #[schema(title = "SEPA bank debit")]
    SepaBankDebit {
        /// Billing details for bank debit
        #[smithy(value_type = "Option<BankDebitBilling>")]
        billing_details: Option<BankDebitBilling>,
        /// International bank account number (iban) for SEPA
        #[schema(value_type = String, example = "DE89370400440532013000")]
        #[smithy(value_type = "String")]
        iban: Secret<String>,
        /// Owner name for bank debit
        #[schema(value_type = String, example = "A. Schneider")]
        #[smithy(value_type = "Option<String>")]
        bank_account_holder_name: Option<Secret<String>>,
    },
    /// The SEPA bank account to debit with a guaranteed debit.
    #[smithy(nested_value_type)]
    #[schema(title = "SEPA guaranteed bank debit")]
    SepaGuarenteedBankDebit {
        /// Billing details for bank debit
        #[smithy(value_type = "Option<BankDebitBilling>")]
        billing_details: Option<BankDebitBilling>,
        /// International bank account number (iban) for SEPA
        #[schema(value_type = String, example = "DE89370400440532013000")]
        #[smithy(value_type = "String")]
        iban: Secret<String>,
        /// Owner name for bank debit
        #[schema(value_type = String, example = "A. Schneider")]
        #[smithy(value_type = "Option<String>")]
        bank_account_holder_name: Option<Secret<String>>,
    },
    /// The Australian BECS bank account to debit.
    #[smithy(nested_value_type)]
    #[schema(title = "BECS bank debit")]
    BecsBankDebit {
        /// Billing details for bank debit
        #[smithy(value_type = "Option<BankDebitBilling>")]
        billing_details: Option<BankDebitBilling>,
        /// Account number for Becs payment method
        #[schema(value_type = String, example = "000123456")]
        #[smithy(value_type = "String")]
        account_number: Secret<String>,
        /// Bank-State-Branch (bsb) number
        #[schema(value_type = String, example = "000000")]
        #[smithy(value_type = "String")]
        bsb_number: Secret<String>,
        /// Owner name for bank debit
        #[schema(value_type = Option<String>, example = "A. Schneider")]
        #[smithy(value_type = "Option<String>")]
        bank_account_holder_name: Option<Secret<String>>,
    },
    /// The UK Bacs bank account to debit.
    #[smithy(nested_value_type)]
    #[schema(title = "Bacs bank debit")]
    BacsBankDebit {
        /// Billing details for bank debit
        #[smithy(value_type = "Option<BankDebitBilling>")]
        billing_details: Option<BankDebitBilling>,
        /// Account number for Bacs payment method
        #[schema(value_type = String, example = "00012345")]
        #[smithy(value_type = "String")]
        account_number: Secret<String>,
        /// Sort code for Bacs payment method
        #[schema(value_type = String, example = "108800")]
        #[smithy(value_type = "String")]
        sort_code: Secret<String>,
        /// holder name for bank debit
        #[schema(value_type = String, example = "A. Schneider")]
        #[smithy(value_type = "Option<String>")]
        bank_account_holder_name: Option<Secret<String>>,
    },
    /// The bank account to debit with an EFT debit order.
    #[smithy(nested_value_type)]
    #[schema(title = "EFT debit order")]
    EftDebitOrder {
        /// Billing details for bank debit
        #[smithy(value_type = "Option<BankDebitBilling>")]
        billing_details: Option<BankDebitBilling>,

        /// Account number for eft bank debit payment
        #[schema(value_type = String, example = "000123456789")]
        #[smithy(value_type = "String")]
        account_number: Secret<String>,

        /// Branch code for eft bank debit payment
        #[schema(value_type = Option<String>, example = "110000000")]
        #[smithy(value_type = "Option<String>")]
        branch_code: Option<Secret<String>>,

        /// The account holder's name.
        #[schema(value_type = Option<String>, example = "John Doe")]
        #[smithy(value_type = "Option<String>")]
        bank_account_holder_name: Option<Secret<String>>,

        /// The account holder's bank.
        #[schema(value_type = Option<BankNames>, example = "absa")]
        #[smithy(value_type = "Option<BankNames>")]
        bank_name: Option<common_enums::BankNames>,

        /// The type of bank account, for example `checking` or `savings`.
        #[schema(value_type = Option<BankType>, example = "savings")]
        #[smithy(value_type = "Option<BankType>")]
        bank_type: Option<common_enums::BankType>,
    },
}

impl GetAddressFromPaymentMethodData for BankDebitData {
    fn get_billing_address(&self) -> Option<Address> {
        fn get_billing_address_inner(
            bank_debit_billing: Option<&BankDebitBilling>,
            bank_account_holder_name: Option<&Secret<String>>,
        ) -> Option<Address> {
            // We will always have address here
            let mut address = bank_debit_billing
                .and_then(GetAddressFromPaymentMethodData::get_billing_address)?;

            // Prefer `account_holder_name` over `name`
            address.address.as_mut().map(|address| {
                address.first_name = bank_account_holder_name
                    .or(address.first_name.as_ref())
                    .cloned();
            });

            Some(address)
        }

        match self {
            Self::AchBankDebit {
                billing_details,
                bank_account_holder_name,
                ..
            }
            | Self::SepaBankDebit {
                billing_details,
                bank_account_holder_name,
                ..
            }
            | Self::SepaGuarenteedBankDebit {
                billing_details,
                bank_account_holder_name,
                ..
            }
            | Self::BecsBankDebit {
                billing_details,
                bank_account_holder_name,
                ..
            }
            | Self::BacsBankDebit {
                billing_details,
                bank_account_holder_name,
                ..
            }
            | Self::EftDebitOrder {
                billing_details,
                bank_account_holder_name,
                ..
            } => get_billing_address_inner(
                billing_details.as_ref(),
                bank_account_holder_name.as_ref(),
            ),
        }
    }
}

#[cfg(feature = "v1")]
/// Custom serializer and deserializer for PaymentMethodData
mod payment_method_data_serde {

    use super::*;

    /// Deserialize `reward` payment_method as string for backwards compatibility
    /// The api contract would be
    /// ```json
    /// {
    ///   "payment_method": "reward",
    ///   "payment_method_type": "evoucher",
    ///   "payment_method_data": "reward",
    /// }
    /// ```
    ///
    /// For other payment methods, use the provided deserializer
    /// ```json
    /// "payment_method_data": {
    ///   "card": {
    ///     "card_number": "4242424242424242",
    ///     "card_exp_month": "10",
    ///     "card_exp_year": "25",
    ///     "card_holder_name": "joseph Doe",
    ///     "card_cvc": "123"
    ///    }
    /// }
    /// ```
    pub fn deserialize<'de, D>(
        deserializer: D,
    ) -> Result<Option<PaymentMethodDataRequest>, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(serde::Deserialize, Debug)]
        #[serde(untagged)]
        enum __Inner {
            RewardString(String),
            OptionalPaymentMethod(serde_json::Value),
        }

        // This struct is an intermediate representation
        // This is required in order to catch deserialization errors when deserializing `payment_method_data`
        // The #[serde(flatten)] attribute applied on `payment_method_data` discards
        // any of the error when deserializing and deserializes to an option instead
        #[derive(serde::Deserialize, Debug)]
        struct __InnerPaymentMethodData {
            billing: Option<Address>,
            #[serde(flatten)]
            payment_method_data: Option<serde_json::Value>,
        }

        let deserialize_to_inner = __Inner::deserialize(deserializer)?;

        match deserialize_to_inner {
            __Inner::OptionalPaymentMethod(value) => {
                let parsed_value = serde_json::from_value::<__InnerPaymentMethodData>(value)
                    .map_err(|serde_json_error| de::Error::custom(serde_json_error.to_string()))?;

                let payment_method_data = if let Some(payment_method_data_value) =
                    parsed_value.payment_method_data
                {
                    // Even though no data is passed, the flatten serde_json::Value is deserialized as Some(Object {})
                    if let serde_json::Value::Object(ref inner_map) = payment_method_data_value {
                        if inner_map.is_empty() {
                            None
                        } else {
                            let payment_method_data = serde_json::from_value::<PaymentMethodData>(
                                payment_method_data_value,
                            )
                            .map_err(|serde_json_error| {
                                de::Error::custom(serde_json_error.to_string())
                            })?;
                            let address_details = parsed_value
                                .billing
                                .as_ref()
                                .and_then(|billing| billing.address.clone());
                            match (payment_method_data.clone(), address_details.as_ref()) {
                                (
                                    PaymentMethodData::Card(ref mut card),
                                    Some(billing_address_details),
                                ) => {
                                    if card.card_holder_name.is_none() {
                                        card.card_holder_name =
                                            billing_address_details.get_optional_full_name();
                                    }
                                    Some(PaymentMethodData::Card(card.clone()))
                                }
                                (
                                    PaymentMethodData::CardWithNoCVC(ref mut card),
                                    Some(billing_address_details),
                                ) => {
                                    if card.card_holder_name.is_none() {
                                        card.card_holder_name =
                                            billing_address_details.get_optional_full_name();
                                    }
                                    Some(PaymentMethodData::CardWithNoCVC(card.clone()))
                                }
                                _ => Some(payment_method_data),
                            }
                        }
                    } else {
                        Err(de::Error::custom("Expected a map for payment_method_data"))?
                    }
                } else {
                    None
                };

                Ok(Some(PaymentMethodDataRequest {
                    payment_method_data,
                    billing: parsed_value.billing,
                }))
            }
            __Inner::RewardString(inner_string) => {
                let payment_method_data = match inner_string.as_str() {
                    "reward" => PaymentMethodData::Reward,
                    _ => Err(de::Error::custom("Invalid Variant"))?,
                };

                Ok(Some(PaymentMethodDataRequest {
                    payment_method_data: Some(payment_method_data),
                    billing: None,
                }))
            }
        }
    }

    pub fn serialize<S>(
        payment_method_data_request: &Option<PaymentMethodDataRequest>,
        serializer: S,
    ) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        if let Some(payment_method_data_request) = payment_method_data_request {
            if let Some(payment_method_data) =
                payment_method_data_request.payment_method_data.as_ref()
            {
                match payment_method_data {
                    PaymentMethodData::Reward => serializer.serialize_str("reward"),
                    PaymentMethodData::CardRedirect(_)
                    | PaymentMethodData::BankDebit(_)
                    | PaymentMethodData::BankRedirect(_)
                    | PaymentMethodData::BankTransfer(_)
                    | PaymentMethodData::RealTimePayment(_)
                    | PaymentMethodData::MobilePayment(_)
                    | PaymentMethodData::CardToken(_)
                    | PaymentMethodData::Crypto(_)
                    | PaymentMethodData::GiftCard(_)
                    | PaymentMethodData::PayLater(_)
                    | PaymentMethodData::Upi(_)
                    | PaymentMethodData::Voucher(_)
                    | PaymentMethodData::Card(_)
                    | PaymentMethodData::CardWithNoCVC(_)
                    | PaymentMethodData::NetworkToken(_)
                    | PaymentMethodData::NetworkTransactionIdAndCardDetails(_)
                    | PaymentMethodData::NetworkTransactionIdAndNetworkTokenDetails(_)
                    | PaymentMethodData::NetworkTransactionIdAndDecryptedWalletTokenDetails(_)
                    | PaymentMethodData::ProxyCard(_)
                    | PaymentMethodData::VaultCardTokenData(_)
                    | PaymentMethodData::ProxyWallet(_)
                    | PaymentMethodData::MandatePayment
                    | PaymentMethodData::OpenBanking(_)
                    | PaymentMethodData::Wallet(_) => {
                        payment_method_data_request.serialize(serializer)
                    }
                }
            } else {
                payment_method_data_request.serialize(serializer)
            }
        } else {
            serializer.serialize_none()
        }
    }
}

/// The payment method information provided for making a payment
#[derive(
    Debug, Clone, serde::Deserialize, serde::Serialize, ToSchema, Eq, PartialEq, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct PaymentMethodDataRequest {
    /// This field is optional because, in case of saved cards we pass the payment_token
    /// There might be cases where we don't need to pass the payment_method_data and pass only payment method billing details
    /// We have flattened it because to maintain backwards compatibility with the old API contract
    #[serde(flatten)]
    #[smithy(value_type = "Option<PaymentMethodData>")]
    pub payment_method_data: Option<PaymentMethodData>,
    /// billing details for the payment method.
    /// This billing details will be passed to the processor as billing address.
    /// If not passed, then payment.billing will be considered
    pub billing: Option<Address>,
}

impl PaymentMethodDataRequest {
    pub fn get_card(&self) -> Option<Card> {
        match &self.payment_method_data {
            Some(PaymentMethodData::Card(card)) => Some(card.clone()),
            _ => None,
        }
    }
}

#[cfg(feature = "v2")]
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema)]
pub struct SplitPaymentMethodDataRequest {
    pub payment_method_data: PaymentMethodData,
    #[schema(value_type = PaymentMethod)]
    pub payment_method_type: api_enums::PaymentMethod,
    #[schema(value_type = PaymentMethodType)]
    pub payment_method_subtype: api_enums::PaymentMethodType,
}

/// The payment method information provided for making a payment
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize, ToSchema, Eq, PartialEq)]
pub struct RecordAttemptPaymentMethodDataRequest {
    /// Additional details for the payment method (e.g., card expiry date, card network).
    #[serde(flatten)]
    pub payment_method_data: AdditionalPaymentData,
    /// billing details for the payment method.
    pub billing: Option<Address>,
}

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize, ToSchema, Eq, PartialEq)]
pub struct ProxyPaymentMethodDataRequest {
    /// This field is optional because, in case of saved cards we pass the payment_token
    /// There might be cases where we don't need to pass the payment_method_data and pass only payment method billing details
    /// We have flattened it because to maintain backwards compatibility with the old API contract
    #[serde(flatten)]
    pub payment_method_data: Option<ProxyPaymentMethodData>,
    /// billing details for the payment method.
    /// This billing details will be passed to the processor as billing address.
    /// If not passed, then payment.billing will be considered
    pub billing: Option<Address>,
}

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize, ToSchema, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ProxyPaymentMethodData {
    #[schema(title = "Proxy card")]
    ProxyCard(Box<ProxyCardData>),
    VaultToken(VaultToken),
}

/// Card details where the card number is a token from your vault.
#[derive(Default, Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema)]
pub struct ProxyCardData {
    /// The token which refers to the card number
    #[schema(value_type = String, example = "token_card_number")]
    pub card_number: Secret<String>,

    /// The card's expiry month.
    #[schema(value_type = String, example = "12")]
    pub card_exp_month: Secret<String>,

    /// The card's expiry year.
    #[schema(value_type = String, example = "30")]
    pub card_exp_year: Secret<String>,

    /// The cardholder's name.
    #[schema(value_type = String, example = "John Test")]
    pub card_holder_name: Option<Secret<String>>,

    /// The card's CVC.
    #[schema(value_type = String, example = "242")]
    pub card_cvc: Secret<String>,

    /// The name of the issuer of card
    #[schema(example = "chase")]
    pub card_issuer: Option<String>,

    /// The card network for the card
    #[schema(value_type = Option<CardNetwork>, example = "Visa")]
    pub card_network: Option<api_enums::CardNetwork>,

    /// The card type, for example `CREDIT` or `DEBIT`.
    #[schema(example = "CREDIT")]
    pub card_type: Option<String>,

    /// The country where the card was issued, for example `INDIA`.
    #[schema(example = "INDIA")]
    pub card_issuing_country: Option<String>,

    /// A code identifying the bank that issued the card, for example `JP_AMEX`.
    #[schema(example = "JP_AMEX")]
    pub bank_code: Option<String>,
    /// The card holder's nickname.
    #[schema(value_type = Option<String>, example = "John Test")]
    pub nick_name: Option<Secret<String>>,

    /// The first six digit of the card number
    #[schema(value_type = String, example = "424242")]
    pub bin_number: Option<String>,

    /// The last four digit of the card number
    #[schema(value_type = String, example = "4242")]
    pub last_four: Option<String>,
}

#[derive(Default, Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema)]
pub struct VaultToken {
    /// The tokenized CVC number for the card
    #[schema(value_type = String, example = "242")]
    pub card_cvc: Secret<String>,

    /// The cardholder's name.
    #[schema(value_type = String, example = "John Test")]
    pub card_holder_name: Option<Secret<String>>,
}

/// The network token details for a network token payment.
#[derive(
    Default,
    Eq,
    PartialEq,
    Clone,
    Debug,
    serde::Deserialize,
    serde::Serialize,
    ToSchema,
    SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct NetworkTokenData {
    /// The network token number.
    #[schema(value_type = String, example = "4604000460040787")]
    #[smithy(value_type = "String")]
    pub network_token: NetworkToken,

    /// The token's expiry month.
    #[schema(value_type = String, example = "05")]
    #[smithy(value_type = "String")]
    pub token_exp_month: Secret<String>,

    /// The token's expiry year.
    #[schema(value_type = String, example = "30")]
    #[smithy(value_type = "String")]
    pub token_exp_year: Secret<String>,

    /// The cryptogram for the network token.
    #[schema(value_type = String)]
    #[smithy(value_type = "String")]
    pub token_cryptogram: Secret<String>,

    /// The card network for the card
    #[schema(value_type = Option<CardNetwork>, example = "Visa")]
    #[smithy(value_type = "Option<CardNetwork>")]
    pub card_network: Option<api_enums::CardNetwork>,

    /// The type of the card such as Credit, Debit
    #[schema(example = "CREDIT")]
    #[smithy(value_type = "Option<String>")]
    pub card_type: Option<String>,

    /// The country in which the card was issued
    #[schema(example = "INDIA")]
    #[smithy(value_type = "Option<String>")]
    pub card_issuing_country: Option<String>,

    /// The bank code of the bank that issued the card
    #[schema(example = "JP_AMEX")]
    #[smithy(value_type = "Option<String>")]
    pub bank_code: Option<String>,

    /// The cardholder's name.
    #[schema(value_type = String, example = "John Test")]
    #[smithy(value_type = "Option<String>")]
    pub card_holder_name: Option<Secret<String>>,

    /// The name of the issuer of card
    #[schema(example = "chase")]
    #[smithy(value_type = "Option<String>")]
    pub card_issuer: Option<String>,

    /// The card holder's nickname.
    #[schema(value_type = Option<String>, example = "John Test")]
    #[smithy(value_type = "Option<String>")]
    pub nick_name: Option<Secret<String>>,

    /// The ECI(Electronic Commerce Indicator) value for this authentication.
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub eci: Option<String>,

    /// The Payment Account Reference (PAR) for this card.
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub par: Option<Secret<String>>,
}

/// Details of the network token used for the payment.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct NetworkTokenResponse {
    /// The last four digit of the network token
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub last4: Option<String>,

    /// The type of the card such as Credit, Debit
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub card_type: Option<String>,

    /// The card network for the card
    #[schema(value_type = Option<CardNetwork>, example = "Visa")]
    #[smithy(value_type = "Option<CardNetwork>")]
    pub card_network: Option<api_enums::CardNetwork>,

    /// The first six digits of the token.
    #[smithy(value_type = "Option<String>")]
    pub token_isin: Option<String>,

    /// The name of the issuer of card
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub card_issuer: Option<String>,

    /// The country in which the card was issued
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub card_issuing_country: Option<String>,

    /// The expiry month of the network token
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub token_exp_month: Option<Secret<String>>,

    /// The expiry year of the network token
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub token_exp_year: Option<Secret<String>>,

    /// The cardholder's name.
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub card_holder_name: Option<Secret<String>>,

    /// The Payment Account Reference (PAR) for this card
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub par: Option<Secret<String>>,
}

/// The payment method details, under the key for the payment method, for example `card`.
#[derive(
    Debug, Clone, serde::Deserialize, serde::Serialize, ToSchema, Eq, PartialEq, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum PaymentMethodData {
    #[schema(title = "Card")]
    #[smithy(value_type = "Card")]
    Card(Card),
    #[schema(title = "Card without CVC")]
    #[serde(rename = "card_with_no_cvc")]
    #[smithy(value_type = "CardWithNoCVC")]
    CardWithNoCVC(CardWithNoCVC),
    #[schema(title = "Card redirect")]
    #[smithy(value_type = "CardRedirectData")]
    CardRedirect(CardRedirectData),
    #[schema(title = "Wallet")]
    Wallet(WalletData),
    #[schema(title = "Pay later")]
    #[smithy(value_type = "PayLaterData")]
    PayLater(PayLaterData),
    #[schema(title = "Bank redirect")]
    #[smithy(value_type = "BankRedirectData")]
    BankRedirect(BankRedirectData),
    #[schema(title = "Bank debit")]
    #[smithy(value_type = "BankDebitData")]
    BankDebit(BankDebitData),
    #[schema(title = "Bank transfer")]
    #[smithy(value_type = "BankTransferData")]
    BankTransfer(Box<BankTransferData>),
    #[schema(title = "Real-time payment")]
    #[smithy(value_type = "RealTimePaymentData")]
    RealTimePayment(Box<RealTimePaymentData>),
    #[schema(title = "Crypto")]
    #[smithy(value_type = "CryptoData")]
    Crypto(CryptoData),
    #[schema(title = "Mandate payment")]
    #[smithy(value_type = "smithy.api#Unit")]
    MandatePayment,
    #[schema(title = "Reward")]
    #[smithy(value_type = "smithy.api#Unit")]
    Reward,
    #[schema(title = "Upi")]
    #[smithy(value_type = "UpiData")]
    Upi(UpiData),
    #[schema(title = "Voucher")]
    #[smithy(value_type = "VoucherData")]
    Voucher(VoucherData),
    #[schema(title = "Gift card")]
    #[smithy(value_type = "GiftCardData")]
    GiftCard(Box<GiftCardData>),
    #[schema(title = "Card token")]
    #[smithy(value_type = "CardToken")]
    CardToken(CardToken),
    #[schema(title = "Open banking")]
    #[smithy(value_type = "OpenBankingData")]
    OpenBanking(OpenBankingData),
    #[schema(title = "Mobile payment")]
    #[smithy(value_type = "MobilePaymentData")]
    MobilePayment(MobilePaymentData),
    #[schema(title = "Network token")]
    NetworkToken(NetworkTokenData),
    /// Network transaction ID and Card Details for MIT payments when payment_method_data
    /// is not stored in the application
    #[smithy(value_type = "NetworkTransactionIdAndCardDetails")]
    #[schema(title = "Network transaction ID and card")]
    NetworkTransactionIdAndCardDetails(Box<NetworkTransactionIdAndCardDetails>),
    /// Network transaction ID and Network Token Details for MIT payments when payment_method_data
    /// is not stored in the application
    #[smithy(value_type = "NetworkTransactionIdAndNetworkTokenDetails")]
    #[schema(title = "Network transaction ID and network token")]
    NetworkTransactionIdAndNetworkTokenDetails(Box<NetworkTransactionIdAndNetworkTokenDetails>),
    /// Network transaction ID and Wallet Token details for MIT payments when payment_method_data
    /// is not stored in the application
    /// Applicable for wallet tokens such as Apple Pay and Google Pay.
    #[smithy(value_type = "NetworkTransactionIdAndDecryptedWalletTokenDetails")]
    #[schema(value_type = NetworkTransactionIdAndDecryptedWalletTokenDetails)]
    #[schema(title = "Network transaction ID and decrypted wallet token")]
    NetworkTransactionIdAndDecryptedWalletTokenDetails(
        Box<common_payments_types::NetworkTransactionIdAndDecryptedWalletTokenDetails>,
    ),
    /// Vault card data used for external vault proxy payments.
    /// When this variant is used, the payment will be routed through the external vault proxy flow.
    #[schema(title = "VaultCard")]
    #[serde(rename = "vault_card")]
    ProxyCard(Box<ProxyCardData>),
    /// Vault card token data used for external vault proxy payments with an already-saved card.
    /// The top-level `payment_token` resolves to a stored payment method whose external vault
    /// tokens are retrieved from the modular PM service; this variant carries the CVC / card
    /// holder name to combine with those tokens. Routed through the external vault proxy flow.
    #[schema(title = "VaultCardToken")]
    #[serde(rename = "vault_card_token")]
    VaultCardTokenData(VaultCardToken),
    /// Apple Pay / Google Pay held in an external vault, with a vault token in every PCI field.
    #[schema(title = "VaultWallet")]
    #[serde(rename = "vault_wallet")]
    ProxyWallet(Box<ProxyWalletData>),
}

pub trait GetAddressFromPaymentMethodData {
    fn get_billing_address(&self) -> Option<Address>;
}

impl GetAddressFromPaymentMethodData for PaymentMethodData {
    fn get_billing_address(&self) -> Option<Address> {
        match self {
            Self::Card(card_data) => card_data.get_billing_address(),
            Self::CardWithNoCVC(card_data) => card_data.get_billing_address(),
            Self::CardRedirect(_) => None,
            Self::Wallet(wallet_data) => wallet_data.get_billing_address(),
            Self::PayLater(pay_later) => pay_later.get_billing_address(),
            Self::BankRedirect(bank_redirect_data) => bank_redirect_data.get_billing_address(),
            Self::BankDebit(bank_debit_data) => bank_debit_data.get_billing_address(),
            Self::BankTransfer(bank_transfer_data) => bank_transfer_data.get_billing_address(),
            Self::Voucher(voucher_data) => voucher_data.get_billing_address(),
            Self::Crypto(_)
            | Self::Reward
            | Self::RealTimePayment(_)
            | Self::Upi(_)
            | Self::GiftCard(_)
            | Self::CardToken(_)
            | Self::OpenBanking(_)
            | Self::MandatePayment
            | Self::MobilePayment(_)
            | Self::NetworkToken(_)
            | Self::NetworkTransactionIdAndCardDetails(_)
            | Self::NetworkTransactionIdAndNetworkTokenDetails(_)
            | Self::NetworkTransactionIdAndDecryptedWalletTokenDetails(_)
            | Self::ProxyCard(_)
            | Self::VaultCardTokenData(_)
            | Self::ProxyWallet(_) => None,
        }
    }
}

impl PaymentMethodData {
    pub fn get_payment_method(&self) -> Option<api_enums::PaymentMethod> {
        match self {
            Self::Card(_) | Self::CardWithNoCVC(_) => Some(api_enums::PaymentMethod::Card),
            Self::CardRedirect(_) => Some(api_enums::PaymentMethod::CardRedirect),
            Self::Wallet(_) => Some(api_enums::PaymentMethod::Wallet),
            Self::PayLater(_) => Some(api_enums::PaymentMethod::PayLater),
            Self::BankRedirect(_) => Some(api_enums::PaymentMethod::BankRedirect),
            Self::BankDebit(_) => Some(api_enums::PaymentMethod::BankDebit),
            Self::BankTransfer(_) => Some(api_enums::PaymentMethod::BankTransfer),
            Self::RealTimePayment(_) => Some(api_enums::PaymentMethod::RealTimePayment),
            Self::Crypto(_) => Some(api_enums::PaymentMethod::Crypto),
            Self::Reward => Some(api_enums::PaymentMethod::Reward),
            Self::Upi(_) => Some(api_enums::PaymentMethod::Upi),
            Self::Voucher(_) => Some(api_enums::PaymentMethod::Voucher),
            Self::GiftCard(_) => Some(api_enums::PaymentMethod::GiftCard),
            Self::OpenBanking(_) => Some(api_enums::PaymentMethod::OpenBanking),
            Self::MobilePayment(_) => Some(api_enums::PaymentMethod::MobilePayment),
            Self::NetworkToken(_) => Some(api_enums::PaymentMethod::NetworkToken),
            Self::NetworkTransactionIdAndCardDetails(_)
            | Self::NetworkTransactionIdAndDecryptedWalletTokenDetails(_) => {
                Some(api_enums::PaymentMethod::Card)
            }
            Self::NetworkTransactionIdAndNetworkTokenDetails(_) => {
                Some(api_enums::PaymentMethod::NetworkToken)
            }
            Self::CardToken(_) | Self::MandatePayment => None,
            Self::ProxyCard(_) | Self::VaultCardTokenData(_) => {
                Some(api_enums::PaymentMethod::Card)
            }
            Self::ProxyWallet(_) => Some(api_enums::PaymentMethod::Wallet),
        }
    }
}

pub trait GetPaymentMethodType {
    fn get_payment_method_type(&self) -> api_enums::PaymentMethodType;
}

impl GetPaymentMethodType for CardRedirectData {
    fn get_payment_method_type(&self) -> api_enums::PaymentMethodType {
        match self {
            Self::Knet {} => api_enums::PaymentMethodType::Knet,
            Self::Benefit {} => api_enums::PaymentMethodType::Benefit,
            Self::MomoAtm {} => api_enums::PaymentMethodType::MomoAtm,
            Self::CardRedirect {} => api_enums::PaymentMethodType::CardRedirect,
        }
    }
}

impl GetPaymentMethodType for MobilePaymentData {
    fn get_payment_method_type(&self) -> api_enums::PaymentMethodType {
        match self {
            Self::DirectCarrierBilling { .. } => api_enums::PaymentMethodType::DirectCarrierBilling,
        }
    }
}

impl GetPaymentMethodType for WalletData {
    fn get_payment_method_type(&self) -> api_enums::PaymentMethodType {
        match self {
            Self::BluecodeRedirect {} => api_enums::PaymentMethodType::Bluecode,
            Self::AliPayQr(_) | Self::AliPayRedirect(_) => api_enums::PaymentMethodType::AliPay,
            Self::AliPayHkRedirect(_) => api_enums::PaymentMethodType::AliPayHk,
            Self::AmazonPay(_) | Self::AmazonPayRedirect(_) => {
                api_enums::PaymentMethodType::AmazonPay
            }
            Self::Skrill(_) => api_enums::PaymentMethodType::Skrill,
            Self::Neteller(_) => api_enums::PaymentMethodType::Neteller,
            Self::Paysera(_) => api_enums::PaymentMethodType::Paysera,
            Self::MomoRedirect(_) => api_enums::PaymentMethodType::Momo,
            Self::KakaoPayRedirect(_) => api_enums::PaymentMethodType::KakaoPay,
            Self::GoPayRedirect(_) => api_enums::PaymentMethodType::GoPay,
            Self::GcashRedirect(_) => api_enums::PaymentMethodType::Gcash,
            Self::ApplePay(_) | Self::ApplePayRedirect(_) | Self::ApplePayThirdPartySdk(_) => {
                api_enums::PaymentMethodType::ApplePay
            }
            Self::DanaRedirect {} => api_enums::PaymentMethodType::Dana,
            Self::GooglePay(_) | Self::GooglePayRedirect(_) | Self::GooglePayThirdPartySdk(_) => {
                api_enums::PaymentMethodType::GooglePay
            }
            Self::MbWayRedirect(_) => api_enums::PaymentMethodType::MbWay,
            Self::MobilePayRedirect(_) => api_enums::PaymentMethodType::MobilePay,
            Self::PaypalRedirect(_) | Self::PaypalSdk(_) => api_enums::PaymentMethodType::Paypal,
            Self::Paze(_) => api_enums::PaymentMethodType::Paze,
            Self::SamsungPay(_) => api_enums::PaymentMethodType::SamsungPay,
            Self::TwintRedirect {} => api_enums::PaymentMethodType::Twint,
            Self::VippsRedirect {} => api_enums::PaymentMethodType::Vipps,
            Self::WeroRedirect {} => api_enums::PaymentMethodType::Wero,
            Self::TouchNGoRedirect(_) => api_enums::PaymentMethodType::TouchNGo,
            Self::WeChatPayRedirect(_) | Self::WeChatPayQr(_) => {
                api_enums::PaymentMethodType::WeChatPay
            }
            Self::CashappQr(_) => api_enums::PaymentMethodType::Cashapp,
            Self::SwishQr(_) => api_enums::PaymentMethodType::Swish,
            Self::Mifinity(_) => api_enums::PaymentMethodType::Mifinity,
            Self::RevolutPay(_) => api_enums::PaymentMethodType::RevolutPay,
        }
    }
}

impl GetPaymentMethodType for PayLaterData {
    fn get_payment_method_type(&self) -> api_enums::PaymentMethodType {
        match self {
            Self::KlarnaRedirect { .. } => api_enums::PaymentMethodType::Klarna,
            Self::KlarnaSdk { .. } => api_enums::PaymentMethodType::Klarna,
            Self::AffirmRedirect {} => api_enums::PaymentMethodType::Affirm,
            Self::AfterpayClearpayRedirect { .. } => api_enums::PaymentMethodType::AfterpayClearpay,
            Self::PayBrightRedirect {} => api_enums::PaymentMethodType::PayBright,
            Self::FlexitiRedirect {} => api_enums::PaymentMethodType::Flexiti,
            Self::WalleyRedirect {} => api_enums::PaymentMethodType::Walley,
            Self::AlmaRedirect {} => api_enums::PaymentMethodType::Alma,
            Self::AtomeRedirect {} => api_enums::PaymentMethodType::Atome,
            Self::BreadpayRedirect {} => api_enums::PaymentMethodType::Breadpay,
            Self::PayjustnowRedirect {} => api_enums::PaymentMethodType::Payjustnow,
        }
    }
}

impl GetPaymentMethodType for OpenBankingData {
    fn get_payment_method_type(&self) -> api_enums::PaymentMethodType {
        match self {
            Self::OpenBankingPIS {} => api_enums::PaymentMethodType::OpenBankingPIS,
        }
    }
}

impl GetPaymentMethodType for BankRedirectData {
    fn get_payment_method_type(&self) -> api_enums::PaymentMethodType {
        match self {
            Self::BancontactCard { .. } => api_enums::PaymentMethodType::BancontactCard,
            Self::Bizum {} => api_enums::PaymentMethodType::Bizum,
            Self::Blik { .. } => api_enums::PaymentMethodType::Blik,
            Self::Eft { .. } => api_enums::PaymentMethodType::Eft,
            Self::Eps { .. } => api_enums::PaymentMethodType::Eps,
            Self::Giropay { .. } => api_enums::PaymentMethodType::Giropay,
            Self::Ideal { .. } => api_enums::PaymentMethodType::Ideal,
            Self::Interac { .. } => api_enums::PaymentMethodType::Interac,
            Self::OnlineBankingCzechRepublic { .. } => {
                api_enums::PaymentMethodType::OnlineBankingCzechRepublic
            }
            Self::OnlineBankingFinland { .. } => api_enums::PaymentMethodType::OnlineBankingFinland,
            Self::OnlineBankingPoland { .. } => api_enums::PaymentMethodType::OnlineBankingPoland,
            Self::OnlineBankingSlovakia { .. } => {
                api_enums::PaymentMethodType::OnlineBankingSlovakia
            }
            Self::OpenBankingUk { .. } => api_enums::PaymentMethodType::OpenBankingUk,
            Self::Przelewy24 { .. } => api_enums::PaymentMethodType::Przelewy24,
            Self::Sofort { .. } => api_enums::PaymentMethodType::Sofort,
            Self::Trustly { .. } => api_enums::PaymentMethodType::Trustly,
            Self::OnlineBankingFpx { .. } => api_enums::PaymentMethodType::OnlineBankingFpx,
            Self::OnlineBankingThailand { .. } => {
                api_enums::PaymentMethodType::OnlineBankingThailand
            }
            Self::LocalBankRedirect { .. } => api_enums::PaymentMethodType::LocalBankRedirect,
            Self::OpenBanking { .. } => api_enums::PaymentMethodType::OpenBanking,
        }
    }
}

impl GetPaymentMethodType for BankDebitData {
    fn get_payment_method_type(&self) -> api_enums::PaymentMethodType {
        match self {
            Self::AchBankDebit { .. } => api_enums::PaymentMethodType::Ach,
            Self::SepaBankDebit { .. } => api_enums::PaymentMethodType::Sepa,
            Self::BecsBankDebit { .. } => api_enums::PaymentMethodType::Becs,
            Self::BacsBankDebit { .. } => api_enums::PaymentMethodType::Bacs,
            Self::EftDebitOrder { .. } => api_enums::PaymentMethodType::EftDebitOrder,
            Self::SepaGuarenteedBankDebit { .. } => {
                api_enums::PaymentMethodType::SepaGuarenteedDebit
            }
        }
    }
}

impl GetPaymentMethodType for BankTransferData {
    fn get_payment_method_type(&self) -> api_enums::PaymentMethodType {
        match self {
            Self::AchBankTransfer { .. } => api_enums::PaymentMethodType::Ach,
            Self::SepaBankTransfer { .. } => api_enums::PaymentMethodType::SepaBankTransfer,
            Self::BacsBankTransfer { .. } => api_enums::PaymentMethodType::Bacs,
            Self::MultibancoBankTransfer { .. } => api_enums::PaymentMethodType::Multibanco,
            Self::PermataBankTransfer { .. } => api_enums::PaymentMethodType::PermataBankTransfer,
            Self::BcaBankTransfer { .. } => api_enums::PaymentMethodType::BcaBankTransfer,
            Self::BniVaBankTransfer { .. } => api_enums::PaymentMethodType::BniVa,
            Self::BriVaBankTransfer { .. } => api_enums::PaymentMethodType::BriVa,
            Self::CimbVaBankTransfer { .. } => api_enums::PaymentMethodType::CimbVa,
            Self::DanamonVaBankTransfer { .. } => api_enums::PaymentMethodType::DanamonVa,
            Self::MandiriVaBankTransfer { .. } => api_enums::PaymentMethodType::MandiriVa,
            Self::Pix { .. } => api_enums::PaymentMethodType::Pix,
            Self::PixEmv { .. } => api_enums::PaymentMethodType::PixEmv,
            Self::PixQr { .. } => api_enums::PaymentMethodType::PixQr,
            Self::PixAutomaticoQr {} => api_enums::PaymentMethodType::PixAutomaticoQr,
            Self::PixAutomaticoPush { .. } => api_enums::PaymentMethodType::PixAutomaticoPush,
            Self::Pse {} => api_enums::PaymentMethodType::Pse,
            Self::LocalBankTransfer { .. } => api_enums::PaymentMethodType::LocalBankTransfer,
            Self::InstantBankTransfer {} => api_enums::PaymentMethodType::InstantBankTransfer,
            Self::InstantBankTransferFinland {} => {
                api_enums::PaymentMethodType::InstantBankTransferFinland
            }
            Self::InstantBankTransferPoland {} => {
                api_enums::PaymentMethodType::InstantBankTransferPoland
            }
            Self::IndonesianBankTransfer { .. } => {
                api_enums::PaymentMethodType::IndonesianBankTransfer
            }
        }
    }
}

impl GetPaymentMethodType for CryptoData {
    fn get_payment_method_type(&self) -> api_enums::PaymentMethodType {
        api_enums::PaymentMethodType::CryptoCurrency
    }
}

impl GetPaymentMethodType for RealTimePaymentData {
    fn get_payment_method_type(&self) -> api_enums::PaymentMethodType {
        match self {
            Self::Fps {} => api_enums::PaymentMethodType::Fps,
            Self::DuitNow {} => api_enums::PaymentMethodType::DuitNow,
            Self::PromptPay {} => api_enums::PaymentMethodType::PromptPay,
            Self::VietQr {} => api_enums::PaymentMethodType::VietQr,
            Self::Qris {} => api_enums::PaymentMethodType::Qris,
        }
    }
}

impl GetPaymentMethodType for UpiData {
    fn get_payment_method_type(&self) -> api_enums::PaymentMethodType {
        match self {
            Self::UpiCollect(_) => api_enums::PaymentMethodType::UpiCollect,
            Self::UpiIntent(_) => api_enums::PaymentMethodType::UpiIntent,
            Self::UpiQr(_) => api_enums::PaymentMethodType::UpiQr,
        }
    }
}
impl GetPaymentMethodType for VoucherData {
    fn get_payment_method_type(&self) -> api_enums::PaymentMethodType {
        match self {
            Self::Boleto(_) => api_enums::PaymentMethodType::Boleto,
            Self::Efecty => api_enums::PaymentMethodType::Efecty,
            Self::PagoEfectivo => api_enums::PaymentMethodType::PagoEfectivo,
            Self::RedCompra => api_enums::PaymentMethodType::RedCompra,
            Self::RedPagos => api_enums::PaymentMethodType::RedPagos,
            Self::Alfamart(_) => api_enums::PaymentMethodType::Alfamart,
            Self::Indomaret(_) => api_enums::PaymentMethodType::Indomaret,
            Self::Oxxo => api_enums::PaymentMethodType::Oxxo,
            Self::SevenEleven(_) => api_enums::PaymentMethodType::SevenEleven,
            Self::Lawson(_) => api_enums::PaymentMethodType::Lawson,
            Self::MiniStop(_) => api_enums::PaymentMethodType::MiniStop,
            Self::FamilyMart(_) => api_enums::PaymentMethodType::FamilyMart,
            Self::Seicomart(_) => api_enums::PaymentMethodType::Seicomart,
            Self::PayEasy(_) => api_enums::PaymentMethodType::PayEasy,
        }
    }
}
impl GetPaymentMethodType for GiftCardData {
    fn get_payment_method_type(&self) -> api_enums::PaymentMethodType {
        match self {
            Self::Givex(_) => api_enums::PaymentMethodType::Givex,
            Self::PaySafeCard {} => api_enums::PaymentMethodType::PaySafeCard,
            Self::BhnCardNetwork(_) => api_enums::PaymentMethodType::BhnCardNetwork,
        }
    }
}

/// The gift card to pay with. Use the key for the gift card type, for example `givex`.
#[derive(
    serde::Deserialize, serde::Serialize, Debug, Clone, ToSchema, Eq, PartialEq, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum GiftCardData {
    #[smithy(value_type = "GiftCardDetails")]
    #[schema(title = "Givex")]
    Givex(GiftCardDetails),
    /// No details needed. The customer is redirected to Paysafecard to pay.
    #[smithy(nested_value_type)]
    #[schema(title = "Paysafecard")]
    PaySafeCard {},
    #[smithy(value_type = "BHNGiftCardDetails")]
    #[schema(title = "BHN card network")]
    BhnCardNetwork(BHNGiftCardDetails),
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum BalanceCheckPaymentMethodData {
    GiftCard(GiftCardData),
}

#[derive(Debug, serde::Deserialize, serde::Serialize, Clone, ToSchema)]
pub struct ApplyPaymentMethodDataRequest {
    pub payment_methods: Vec<BalanceCheckPaymentMethodData>,
}

#[derive(Debug, serde::Serialize, Clone, ToSchema)]
pub struct PMBalanceCheckSuccessResponse {
    pub balance: MinorUnit,
    pub applicable_amount: MinorUnit,
    #[schema(value_type = Currency)]
    pub currency: common_enums::Currency,
}

#[derive(Debug, serde::Serialize, Clone, ToSchema)]
pub struct PMBalanceCheckFailureResponse {
    pub error: String,
}

#[derive(Debug, serde::Serialize, Clone, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PMBalanceCheckEligibilityResponse {
    #[schema(title = "Success")]
    Success(PMBalanceCheckSuccessResponse),
    #[schema(title = "Failure")]
    Failure(PMBalanceCheckFailureResponse),
}

impl PMBalanceCheckEligibilityResponse {
    pub fn get_balance(&self) -> MinorUnit {
        match self {
            Self::Success(resp) => resp.balance,
            Self::Failure(_) => MinorUnit::zero(),
        }
    }
}

#[derive(Debug, serde::Serialize, Clone, ToSchema)]
pub struct EligibilityBalanceCheckResponseItem {
    pub payment_method_data: BalanceCheckPaymentMethodData,
    pub eligibility: PMBalanceCheckEligibilityResponse,
}

#[derive(Debug, serde::Serialize, Clone, ToSchema)]
pub struct CheckAndApplyPaymentMethodDataResponse {
    pub balances: Vec<EligibilityBalanceCheckResponseItem>,
    /// The amount left after subtracting applied payment method balance from order amount
    pub remaining_amount: MinorUnit,
    #[schema(value_type = Currency)]
    pub currency: common_enums::Currency,
    /// Whether the applied payment method balance is enough for the order amount or additional PM is required
    pub requires_additional_pm_data: bool,
    pub surcharge_details: Option<Vec<ApplyPaymentMethodDataSurchargeResponseItem>>,
}

#[derive(Debug, serde::Serialize, Clone, ToSchema)]
pub struct ApplyPaymentMethodDataSurchargeResponseItem {
    #[schema(value_type = PaymentMethod)]
    pub payment_method_type: api_enums::PaymentMethod,
    #[schema(value_type = PaymentMethodType)]
    pub payment_method_subtype: api_enums::PaymentMethodType,
    #[schema(value_type = Option<SurchargeDetailsResponse>)]
    pub surcharge_details: Option<payment_methods::SurchargeDetailsResponse>,
}

/// The BHN gift card details.
#[derive(
    serde::Deserialize, serde::Serialize, Debug, Clone, ToSchema, Eq, PartialEq, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct BHNGiftCardDetails {
    /// The gift card or account number
    #[schema(value_type = String)]
    #[smithy(value_type = "String")]
    pub account_number: Secret<String>,
    /// The security PIN for gift cards requiring it
    #[schema(value_type = String)]
    #[smithy(value_type = "Option<String>")]
    pub pin: Option<Secret<String>>,
    /// The CVV2 code for Open Loop/VPLN products
    #[schema(value_type = String)]
    #[smithy(value_type = "Option<String>")]
    pub cvv2: Option<Secret<String>>,
    /// The expiration date in MMYYYY format for Open Loop/VPLN products
    #[schema(value_type = String)]
    #[smithy(value_type = "Option<String>")]
    pub expiration_date: Option<String>,
}

/// The gift card number and CVC.
#[derive(
    serde::Deserialize, serde::Serialize, Debug, Clone, ToSchema, Eq, PartialEq, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct GiftCardDetails {
    /// The gift card number.
    #[schema(value_type = String)]
    #[smithy(value_type = "String")]
    pub number: Secret<String>,
    /// The card verification code.
    #[schema(value_type = String)]
    #[smithy(value_type = "String")]
    pub cvc: Secret<String>,
}

#[derive(Default, Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub struct AdditionalCardInfo {
    /// The name of issuer of the card
    pub card_issuer: Option<String>,

    /// Card network of the card
    #[schema(value_type = Option<CardNetwork>, example = "Visa")]
    pub card_network: Option<api_enums::CardNetwork>,

    /// Card type, can be either `credit` or `debit`
    pub card_type: Option<String>,

    /// The product the card is issued under, e.g. `CLASSIC` or `ELECTRON`.
    /// Free form, as the value comes straight from the BIN record.
    pub card_subtype: Option<String>,

    /// The segment the card is issued to, as recorded against its BIN
    #[schema(value_type = Option<CardSegmentType>, example = "consumer")]
    pub card_segment_type: Option<api_enums::CardSegmentType>,

    /// How the card is funded, as recorded against its BIN. More granular than
    /// `card_type`, which collapses deferred debit and charge cards.
    #[schema(value_type = Option<FundingSource>, example = "CREDIT")]
    pub funding_source: Option<api_enums::FundingSource>,

    pub card_issuing_country: Option<String>,
    pub card_issuing_country_code: Option<String>,
    pub bank_code: Option<String>,

    /// Last 4 digits of the card number
    pub last4: Option<String>,

    /// The ISIN of the card
    pub card_isin: Option<String>,

    /// Extended bin of card, contains the first 8 digits of card number
    pub card_extended_bin: Option<String>,

    #[schema(value_type = Option<String>, example = "01")]
    pub card_exp_month: Option<Secret<String>>,

    #[schema(value_type = Option<String>, example = "2030")]
    pub card_exp_year: Option<Secret<String>>,

    #[schema(value_type = Option<String>, example = "John Doe")]
    pub card_holder_name: Option<Secret<String>>,

    /// Additional payment checks done on the cvv and billing address by the processors.
    /// This is a free form field and the structure varies from processor to processor
    pub payment_checks: Option<serde_json::Value>,

    /// Details about the threeds environment.
    /// This is a free form field and the structure varies from processor to processor
    pub authentication_data: Option<serde_json::Value>,

    /// Indicates if the card issuer is regulated under government-imposed interchange fee caps.
    /// In the United States, this includes debit cards that fall under the Durbin Amendment,
    /// which imposes capped interchange fees.
    pub is_regulated: Option<bool>,

    /// The global signature network under which the card is issued.
    /// This represents the primary global card brand, even if the transaction uses a local network
    #[schema(value_type = Option<CardNetwork>, example = "Visa")]
    pub signature_network: Option<api_enums::CardNetwork>,
    /// Unique authorisation code generated for the payment.
    pub auth_code: Option<String>,
}

#[derive(Default, Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub struct AdditionalNetworkTokenInfo {
    /// The name of issuer of the card
    pub card_issuer: Option<String>,

    /// Card network of the card
    pub card_network: Option<api_enums::CardNetwork>,

    /// Card type, can be either `credit` or `debit`
    pub card_type: Option<String>,

    /// The issuing country of the card
    pub card_issuing_country: Option<String>,

    /// The bank code of the card
    pub bank_code: Option<String>,

    /// Last 4 digits of the card number
    pub last4: Option<String>,

    /// The first six digits of the token.
    pub token_isin: Option<String>,

    /// The expiry month of the token
    pub token_exp_month: Option<Secret<String>>,

    /// The expiry year of the token
    pub token_exp_year: Option<Secret<String>>,

    /// The cardholder's name.
    pub card_holder_name: Option<Secret<String>>,

    /// Payment Account Reference (PAR) for the card
    pub par: Option<Secret<String>>,
}

#[derive(Debug, Clone, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AdditionalPaymentData {
    Card(Box<AdditionalCardInfo>),
    BankRedirect {
        bank_name: Option<common_enums::BankNames>,
        #[serde(flatten)]
        details: Option<BankRedirectDetails>,
        interac: Option<InteracPaymentMethod>,
    },
    Wallet {
        apple_pay: Option<Box<ApplepayPaymentMethod>>,
        google_pay: Option<Box<WalletAdditionalDataForCard>>,
        samsung_pay: Option<Box<WalletAdditionalDataForCard>>,
        paypal: Option<Box<PaypalWalletAdditionalData>>,
    },
    PayLater {
        klarna_sdk: Option<KlarnaSdkPaymentMethod>,
    },
    BankTransfer {
        #[serde(flatten)]
        details: Option<BankTransferAdditionalData>,
    },
    Crypto {
        #[serde(flatten)]
        details: Option<CryptoData>,
    },
    BankDebit {
        #[serde(flatten)]
        details: Option<BankDebitAdditionalData>,
    },
    MandatePayment {},
    Reward {},
    RealTimePayment {
        #[serde(flatten)]
        details: Option<RealTimePaymentData>,
    },
    Upi {
        #[serde(flatten)]
        details: Option<UpiAdditionalData>,
    },
    GiftCard {
        #[serde(flatten)]
        details: Option<GiftCardAdditionalData>,
    },
    Voucher {
        #[serde(flatten)]
        details: Option<VoucherData>,
    },
    CardRedirect {
        #[serde(flatten)]
        details: Option<CardRedirectData>,
    },
    CardToken {
        #[serde(flatten)]
        details: Option<CardTokenAdditionalData>,
    },
    OpenBanking {
        #[serde(flatten)]
        details: Option<OpenBankingData>,
    },
    MobilePayment {
        #[serde(flatten)]
        details: Option<MobilePaymentData>,
    },
    NetworkToken(Box<AdditionalNetworkTokenInfo>),
}

impl AdditionalPaymentData {
    pub fn get_additional_card_info(&self) -> Option<AdditionalCardInfo> {
        match self {
            Self::Card(additional_card_info) => Some(*additional_card_info.clone()),
            _ => None,
        }
    }

    /// Wallet providers report the network as a free-form string in their own spelling.
    pub fn get_wallet_card_network(&self) -> Option<&str> {
        match self {
            Self::Wallet {
                apple_pay,
                google_pay,
                samsung_pay,
                paypal: _,
            } => apple_pay
                .as_ref()
                .map(|apple_pay| apple_pay.network.as_str())
                .or_else(|| {
                    google_pay
                        .as_ref()
                        .and_then(|google_pay| google_pay.card_network.as_deref())
                })
                .or_else(|| {
                    samsung_pay
                        .as_ref()
                        .and_then(|samsung_pay| samsung_pay.card_network.as_deref())
                }),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct KlarnaSdkPaymentMethod {
    pub payment_type: Option<String>,
}

/// Details of the Interac payment.
#[derive(Debug, Clone, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema)]
pub struct InteracPaymentMethod {
    /// The customer's details returned by Interac.
    #[schema(value_type = Option<Object>)]
    pub customer_info: Option<common_types::payments::InteracCustomerInfoDetails>,
}

/// Details for paying through the customer's bank. Use the key for the bank redirect method, for example `ideal`.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum BankRedirectData {
    /// Pay with a Bancontact card.
    #[smithy(nested_value_type)]
    #[schema(title = "Bancontact card")]
    BancontactCard {
        /// The card number.
        #[schema(value_type = String, example = "4242424242424242")]
        #[smithy(value_type = "Option<String>")]
        card_number: Option<CardNumber>,
        /// The card's expiry month.
        #[schema(value_type = String, example = "12")]
        #[smithy(value_type = "Option<String>")]
        card_exp_month: Option<Secret<String>>,

        /// The card's expiry year.
        #[schema(value_type = String, example = "30")]
        #[smithy(value_type = "Option<String>")]
        card_exp_year: Option<Secret<String>>,

        /// The cardholder's name.
        #[schema(value_type = String, example = "John Test")]
        #[smithy(value_type = "Option<String>")]
        card_holder_name: Option<Secret<String>>,

        /// The billing details for the bank redirect.
        #[smithy(value_type = "Option<BankRedirectBilling>")]
        billing_details: Option<BankRedirectBilling>,
    },
    /// No details needed. The customer is redirected to Bizum to pay.
    #[smithy(nested_value_type)]
    #[schema(title = "Bizum")]
    Bizum {},
    /// Pay with a BLIK code.
    #[smithy(nested_value_type)]
    #[schema(title = "BLIK")]
    Blik {
        /// The BLIK code the customer got from their banking app.
        #[smithy(value_type = "Option<String>")]
        blik_code: Option<String>,
    },
    /// Pay through the customer's bank with EPS.
    #[smithy(nested_value_type)]
    #[schema(title = "EPS")]
    Eps {
        /// The billing details for bank redirection
        #[smithy(value_type = "Option<BankRedirectBilling>")]
        billing_details: Option<BankRedirectBilling>,

        /// The hyperswitch bank code for eps
        #[schema(value_type = BankNames, example = "triodos_bank")]
        #[smithy(value_type = "Option<BankNames>")]
        bank_name: Option<common_enums::BankNames>,

        /// The country for bank payment
        #[schema(value_type = CountryAlpha2, example = "US")]
        #[smithy(value_type = "Option<CountryAlpha2>")]
        country: Option<api_enums::CountryAlpha2>,
    },
    /// Pay through the customer's bank with Giropay.
    #[smithy(nested_value_type)]
    #[schema(title = "Giropay")]
    Giropay {
        /// The billing details for bank redirection
        #[smithy(value_type = "Option<BankRedirectBilling>")]
        billing_details: Option<BankRedirectBilling>,

        #[schema(value_type = Option<String>)]
        #[smithy(value_type = "Option<String>")]
        /// The BIC of the customer's bank account.
        bank_account_bic: Option<Secret<String>>,

        /// The IBAN of the customer's bank account.
        #[schema(value_type = Option<String>)]
        #[smithy(value_type = "Option<String>")]
        bank_account_iban: Option<Secret<String>>,

        /// The country for bank payment
        #[schema(value_type = CountryAlpha2, example = "US")]
        #[smithy(value_type = "Option<CountryAlpha2>")]
        country: Option<api_enums::CountryAlpha2>,
    },
    /// Pay through the customer's bank with iDEAL.
    #[smithy(nested_value_type)]
    #[schema(title = "iDEAL")]
    Ideal {
        /// The billing details for bank redirection
        #[smithy(value_type = "Option<BankRedirectBilling>")]
        billing_details: Option<BankRedirectBilling>,

        /// The hyperswitch bank code for ideal
        #[schema(value_type = BankNames, example = "abn_amro")]
        #[smithy(value_type = "Option<BankNames>")]
        bank_name: Option<common_enums::BankNames>,

        /// The country for bank payment
        #[schema(value_type = CountryAlpha2, example = "US")]
        #[smithy(value_type = "Option<CountryAlpha2>")]
        country: Option<api_enums::CountryAlpha2>,
    },
    /// Pay with Interac.
    #[smithy(nested_value_type)]
    #[schema(title = "Interac")]
    Interac {
        /// The country for bank payment
        #[schema(value_type = Option<CountryAlpha2>, example = "US")]
        #[smithy(value_type = "Option<CountryAlpha2>")]
        country: Option<api_enums::CountryAlpha2>,

        /// The customer's email address.
        #[schema(value_type = Option<String>, example = "john.doe@example.com")]
        #[smithy(value_type = "Option<String>")]
        email: Option<Email>,
    },
    /// Pay through the customer's bank in the Czech Republic.
    #[smithy(nested_value_type)]
    #[schema(title = "Online banking Czech Republic")]
    OnlineBankingCzechRepublic {
        /// The customer's bank.
        #[schema(value_type = BankNames)]
        #[smithy(value_type = "BankNames")]
        issuer: common_enums::BankNames,
    },
    /// Pay through the customer's bank in Finland.
    #[smithy(nested_value_type)]
    #[schema(title = "Online banking Finland")]
    OnlineBankingFinland {
        /// The customer's email address.
        #[schema(value_type = Option<String>)]
        #[smithy(value_type = "Option<String>")]
        email: Option<Email>,
    },
    /// Pay through the customer's bank in Poland.
    #[smithy(nested_value_type)]
    #[schema(title = "Online banking Poland")]
    OnlineBankingPoland {
        /// The customer's bank.
        #[schema(value_type = BankNames)]
        #[smithy(value_type = "BankNames")]
        issuer: common_enums::BankNames,
    },
    /// Pay through the customer's bank in Slovakia.
    #[smithy(nested_value_type)]
    #[schema(title = "Online banking Slovakia")]
    OnlineBankingSlovakia {
        /// The customer's bank.
        #[schema(value_type = BankNames)]
        #[smithy(value_type = "BankNames")]
        issuer: common_enums::BankNames,
    },
    /// Pay through the customer's bank with UK open banking.
    #[smithy(nested_value_type)]
    #[schema(title = "Open banking UK")]
    OpenBankingUk {
        /// The customer's bank.
        #[schema(value_type = BankNames)]
        #[smithy(value_type = "Option<BankNames>")]
        issuer: Option<common_enums::BankNames>,
        /// The country for bank payment
        #[schema(value_type = CountryAlpha2, example = "US")]
        #[smithy(value_type = "Option<CountryAlpha2>")]
        country: Option<api_enums::CountryAlpha2>,
    },
    /// Pay with Przelewy24.
    #[smithy(nested_value_type)]
    #[schema(title = "Przelewy24")]
    Przelewy24 {
        /// The customer's bank.
        #[schema(value_type = Option<BankNames>)]
        #[smithy(value_type = "Option<BankNames>")]
        bank_name: Option<common_enums::BankNames>,

        /// The billing details for the bank redirect.
        #[smithy(value_type = "Option<BankRedirectBilling>")]
        billing_details: Option<BankRedirectBilling>,
    },
    /// Pay through the customer's bank with Sofort.
    #[smithy(nested_value_type)]
    #[schema(title = "Sofort")]
    Sofort {
        /// The billing details for bank redirection
        #[smithy(value_type = "Option<BankRedirectBilling>")]
        billing_details: Option<BankRedirectBilling>,

        /// The country for bank payment
        #[schema(value_type = CountryAlpha2, example = "US")]
        #[smithy(value_type = "Option<CountryAlpha2>")]
        country: Option<api_enums::CountryAlpha2>,

        /// The customer's preferred language, for example `en`.
        #[schema(example = "en")]
        #[smithy(value_type = "Option<String>")]
        preferred_language: Option<String>,
    },
    /// Pay through the customer's bank with Trustly.
    #[smithy(nested_value_type)]
    #[schema(title = "Trustly")]
    Trustly {
        /// The country for bank payment
        #[schema(value_type = Option<CountryAlpha2>, example = "US")]
        #[smithy(value_type = "Option<CountryAlpha2>")]
        country: Option<api_enums::CountryAlpha2>,
    },
    /// Pay through the customer's bank with FPX.
    #[smithy(nested_value_type)]
    #[schema(title = "Online banking FPX")]
    OnlineBankingFpx {
        /// The customer's bank.
        #[schema(value_type = BankNames)]
        #[smithy(value_type = "BankNames")]
        issuer: common_enums::BankNames,
    },
    /// Pay through the customer's bank in Thailand.
    #[smithy(nested_value_type)]
    #[schema(title = "Online banking Thailand")]
    OnlineBankingThailand {
        /// The customer's bank.
        #[schema(value_type = BankNames)]
        #[smithy(value_type = "BankNames")]
        issuer: common_enums::BankNames,
    },
    /// No details needed. The customer is redirected to their bank to pay.
    #[smithy(nested_value_type)]
    #[schema(title = "Local bank redirect")]
    LocalBankRedirect {},
    /// Pay through the customer's bank with EFT.
    #[smithy(nested_value_type)]
    #[schema(title = "EFT")]
    Eft {
        /// The EFT provider to use, for example `ozow`.
        #[schema(example = "ozow")]
        #[smithy(value_type = "String")]
        provider: String,
    },
    /// No details needed. The customer is redirected to their bank to pay.
    #[schema(title = "Open banking")]
    OpenBanking {},
}

impl GetAddressFromPaymentMethodData for BankRedirectData {
    fn get_billing_address(&self) -> Option<Address> {
        let get_billing_address_inner = |bank_redirect_billing: Option<&BankRedirectBilling>,
                                         billing_country: Option<&common_enums::CountryAlpha2>,
                                         billing_email: Option<&Email>|
         -> Option<Address> {
            let address = bank_redirect_billing
                .and_then(GetAddressFromPaymentMethodData::get_billing_address);

            let address = match (address, billing_country) {
                (Some(mut address), Some(billing_country)) => {
                    address
                        .address
                        .as_mut()
                        .map(|address| address.country = Some(*billing_country));

                    Some(address)
                }
                (Some(address), None) => Some(address),
                (None, Some(billing_country)) => Some(Address {
                    address: Some(AddressDetails {
                        country: Some(*billing_country),
                        ..AddressDetails::default()
                    }),
                    phone: None,
                    email: None,
                }),
                (None, None) => None,
            };

            match (address, billing_email) {
                (Some(mut address), Some(email)) => {
                    address.email = Some(email.clone());
                    Some(address)
                }
                (Some(address), None) => Some(address),
                (None, Some(billing_email)) => Some(Address {
                    address: None,
                    phone: None,
                    email: Some(billing_email.clone()),
                }),
                (None, None) => None,
            }
        };

        match self {
            Self::BancontactCard {
                billing_details,
                card_holder_name,
                ..
            } => {
                let address = get_billing_address_inner(billing_details.as_ref(), None, None);

                if let Some(mut address) = address {
                    address.address.as_mut().map(|address| {
                        address.first_name = card_holder_name
                            .as_ref()
                            .or(address.first_name.as_ref())
                            .cloned();
                    });

                    Some(address)
                } else {
                    Some(Address {
                        address: Some(AddressDetails {
                            first_name: card_holder_name.clone(),
                            ..AddressDetails::default()
                        }),
                        phone: None,
                        email: None,
                    })
                }
            }
            Self::Eps {
                billing_details,
                country,
                ..
            }
            | Self::Giropay {
                billing_details,
                country,
                ..
            }
            | Self::Ideal {
                billing_details,
                country,
                ..
            }
            | Self::Sofort {
                billing_details,
                country,
                ..
            } => get_billing_address_inner(billing_details.as_ref(), country.as_ref(), None),
            Self::Interac { country, email } => {
                get_billing_address_inner(None, country.as_ref(), email.as_ref())
            }
            Self::OnlineBankingFinland { email } => {
                get_billing_address_inner(None, None, email.as_ref())
            }
            Self::OpenBankingUk { country, .. } => {
                get_billing_address_inner(None, country.as_ref(), None)
            }
            Self::Przelewy24 {
                billing_details, ..
            } => get_billing_address_inner(billing_details.as_ref(), None, None),
            Self::Trustly { country } => get_billing_address_inner(None, country.as_ref(), None),
            Self::OnlineBankingFpx { .. }
            | Self::LocalBankRedirect {}
            | Self::OnlineBankingThailand { .. }
            | Self::Bizum {}
            | Self::OnlineBankingPoland { .. }
            | Self::OnlineBankingSlovakia { .. }
            | Self::OnlineBankingCzechRepublic { .. }
            | Self::Blik { .. }
            | Self::Eft { .. }
            | Self::OpenBanking { .. } => None,
        }
    }
}

/// Customer details for an Alfamart voucher payment.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct AlfamartVoucherData {
    /// The billing first name for Alfamart
    #[schema(value_type = Option<String>, example = "Jane")]
    #[smithy(value_type = "Option<String>")]
    pub first_name: Option<Secret<String>>,
    /// The billing second name for Alfamart
    #[schema(value_type = Option<String>, example = "Doe")]
    #[smithy(value_type = "Option<String>")]
    pub last_name: Option<Secret<String>>,
    /// The customer's email address.
    #[schema(value_type = Option<String>, example = "example@me.com")]
    #[smithy(value_type = "Option<String>")]
    pub email: Option<Email>,
}

/// Customer details for an Indomaret voucher payment.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct IndomaretVoucherData {
    /// The billing first name for Alfamart
    #[schema(value_type = Option<String>, example = "Jane")]
    #[smithy(value_type = "Option<String>")]
    pub first_name: Option<Secret<String>>,
    /// The billing second name for Alfamart
    #[schema(value_type = Option<String>, example = "Doe")]
    #[smithy(value_type = "Option<String>")]
    pub last_name: Option<Secret<String>>,
    /// The customer's email address.
    #[schema(value_type = Option<String>, example = "example@me.com")]
    #[smithy(value_type = "Option<String>")]
    pub email: Option<Email>,
}

/// Customer details for a Japanese convenience store voucher payment.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct JCSVoucherData {
    /// The billing first name for Japanese convenience stores
    #[schema(value_type = Option<String>, example = "Jane")]
    #[smithy(value_type = "Option<String>")]
    pub first_name: Option<Secret<String>>,
    /// The billing second name Japanese convenience stores
    #[schema(value_type = Option<String>, example = "Doe")]
    #[smithy(value_type = "Option<String>")]
    pub last_name: Option<Secret<String>>,
    /// The Email ID for Japanese convenience stores
    #[schema(value_type = Option<String>, example = "example@me.com")]
    #[smithy(value_type = "Option<String>")]
    pub email: Option<Email>,
    /// The telephone number for Japanese convenience stores
    #[schema(value_type = Option<String>, example = "9123456789")]
    #[smithy(value_type = "Option<String>")]
    pub phone_number: Option<String>,
}

/// Billing details for an ACH bank transfer.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct AchBillingDetails {
    /// The customer's email address.
    #[schema(value_type = Option<String>, example = "example@me.com")]
    #[smithy(value_type = "Option<String>")]
    pub email: Option<Email>,
}

#[derive(
    Debug, Clone, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct DokuBillingDetails {
    /// The billing first name for Doku
    #[schema(value_type = Option<String>, example = "Jane")]
    #[smithy(value_type = "Option<String>")]
    pub first_name: Option<Secret<String>>,
    /// The billing second name for Doku
    #[schema(value_type = Option<String>, example = "Doe")]
    #[smithy(value_type = "Option<String>")]
    pub last_name: Option<Secret<String>>,
    /// The customer's email address.
    #[schema(value_type = Option<String>, example = "example@me.com")]
    #[smithy(value_type = "Option<String>")]
    pub email: Option<Email>,
}

#[derive(
    Debug, Clone, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct MultibancoBillingDetails {
    /// The customer's email address.
    #[schema(value_type = Option<String>, example = "example@me.com")]
    #[smithy(value_type = "Option<String>")]
    pub email: Option<Email>,
}

#[derive(
    Debug, Clone, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct SepaAndBacsBillingDetails {
    /// The Email ID for SEPA and BACS billing
    #[schema(value_type = Option<String>, example = "example@me.com")]
    #[smithy(value_type = "Option<String>")]
    pub email: Option<Email>,
    /// The billing name for SEPA and BACS billing
    #[schema(value_type = Option<String>, example = "Jane Doe")]
    #[smithy(value_type = "Option<String>")]
    pub name: Option<Secret<String>>,
}

/// Details for a cryptocurrency payment.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct CryptoData {
    /// The cryptocurrency the customer pays with.
    #[smithy(value_type = "Option<String>")]
    pub pay_currency: Option<String>,
    /// The blockchain network to pay on.
    #[smithy(value_type = "Option<String>")]
    pub network: Option<String>,
}

/// Details for a UPI payment. Use the key for the UPI flow, for example `upi_collect`.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum UpiData {
    #[smithy(value_type = "UpiCollectData")]
    #[schema(title = "UPI collect")]
    UpiCollect(UpiCollectData),
    #[smithy(value_type = "UpiIntentData")]
    #[schema(title = "UPI intent")]
    UpiIntent(UpiIntentData),
    #[schema(title = "UPI QR")]
    UpiQr(UpiQrData),
}

#[derive(
    Debug, Clone, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
/// The source type for UPI payments. This indicates what payment source is being used for the UPI transaction.
pub enum UpiSource {
    /// UPI payment using a credit card
    UpiCc,
    /// UPI payment using a credit line
    UpiCl,
    /// UPI payment using a bank account (savings)
    UpiAccount,
    /// UPI payment using a combination of credit card and credit line
    UpiCcCl,
    /// UPI payment using a prepaid payment instrument
    UpiPpi,
    /// UPI payment using a voucher
    UpiVoucher,
}

/// The UPI ID to send a collect request to.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct UpiCollectData {
    /// The Virtual Payment Address (VPA) for UPI collect payment
    #[schema(value_type = Option<String>, example = "successtest@iata")]
    #[smithy(value_type = "Option<String>")]
    pub vpa_id: Option<Secret<String, pii::UpiVpaMaskingStrategy>>,
    /// The UPI source type (Credit Card, Credit Line, Account, or Credit Card + Credit Line)
    #[schema(value_type = Option<UpiSource>)]
    #[smithy(value_type = "Option<UpiSource>")]
    pub upi_source: Option<UpiSource>,
}

/// Details for a UPI QR payment.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct UpiQrData {
    /// The UPI source type (Credit Card, Credit Line, Account, or Credit Card + Credit Line)
    #[schema(value_type = Option<UpiSource>)]
    #[smithy(value_type = "Option<UpiSource>")]
    pub upi_source: Option<UpiSource>,
}

/// Details for a UPI intent payment, where the customer pays in a UPI app.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct UpiIntentData {
    /// The UPI source type (Credit Card, Credit Line, Account, or Credit Card + Credit Line)
    #[schema(value_type = Option<UpiSource>)]
    #[smithy(value_type = "Option<UpiSource>")]
    pub upi_source: Option<UpiSource>,
    /// App name for UPI intent payment
    pub app_name: Option<String>,
}

#[derive(Debug, Clone, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema)]
pub struct SofortBilling {
    /// The country associated with the billing
    #[schema(value_type = CountryAlpha2, example = "US")]
    pub billing_country: String,
}

/// Billing details for a bank redirect payment.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct BankRedirectBilling {
    /// The name for which billing is issued
    #[schema(value_type = String, example = "John Doe")]
    #[smithy(value_type = "Option<String>")]
    pub billing_name: Option<Secret<String>>,
    /// The billing email for bank redirect
    #[schema(value_type = String, example = "example@example.com")]
    #[smithy(value_type = "Option<String>")]
    pub email: Option<Email>,
}

impl GetAddressFromPaymentMethodData for BankRedirectBilling {
    fn get_billing_address(&self) -> Option<Address> {
        let address_details = self
            .billing_name
            .as_ref()
            .map(|billing_name| AddressDetails {
                first_name: Some(billing_name.clone()),
                ..AddressDetails::default()
            });

        if address_details.is_some() || self.email.is_some() {
            Some(Address {
                address: address_details,
                phone: None,
                email: self.email.clone(),
            })
        } else {
            None
        }
    }
}

/// Details for paying by bank transfer. Use the key for the bank transfer method, for example `ach_bank_transfer`.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum BankTransferData {
    /// Pay by ACH bank transfer.
    #[smithy(nested_value_type)]
    #[schema(title = "ACH bank transfer")]
    AchBankTransfer {
        /// The billing details for ACH Bank Transfer
        #[smithy(value_type = "Option<AchBillingDetails>")]
        billing_details: Option<AchBillingDetails>,
    },
    /// Pay by SEPA bank transfer.
    #[smithy(nested_value_type)]
    #[schema(title = "SEPA bank transfer")]
    SepaBankTransfer {
        /// The billing details for SEPA
        #[smithy(value_type = "Option<SepaAndBacsBillingDetails>")]
        billing_details: Option<SepaAndBacsBillingDetails>,

        /// The two-letter ISO country code for SEPA and BACS
        #[schema(value_type = CountryAlpha2, example = "US")]
        #[smithy(value_type = "Option<CountryAlpha2>")]
        country: Option<api_enums::CountryAlpha2>,
    },
    /// Pay by Bacs bank transfer.
    #[smithy(nested_value_type)]
    #[schema(title = "Bacs bank transfer")]
    BacsBankTransfer {
        /// The billing details for SEPA
        #[smithy(value_type = "Option<SepaAndBacsBillingDetails>")]
        billing_details: Option<SepaAndBacsBillingDetails>,
    },
    /// Pay by Multibanco transfer.
    #[smithy(nested_value_type)]
    #[schema(title = "Multibanco bank transfer")]
    MultibancoBankTransfer {
        /// The billing details for Multibanco
        #[smithy(value_type = "Option<MultibancoBillingDetails>")]
        billing_details: Option<MultibancoBillingDetails>,
    },
    /// Pay by Permata bank transfer.
    #[smithy(nested_value_type)]
    #[schema(title = "Permata bank transfer")]
    PermataBankTransfer {
        /// The billing details for Permata Bank Transfer
        #[smithy(value_type = "Option<DokuBillingDetails>")]
        billing_details: Option<DokuBillingDetails>,
    },
    /// Pay by BCA bank transfer.
    #[smithy(nested_value_type)]
    #[schema(title = "BCA bank transfer")]
    BcaBankTransfer {
        /// The billing details for BCA Bank Transfer
        #[smithy(value_type = "Option<DokuBillingDetails>")]
        billing_details: Option<DokuBillingDetails>,
    },
    /// Pay by BNI virtual account transfer.
    #[smithy(nested_value_type)]
    #[schema(title = "BNI VA bank transfer")]
    BniVaBankTransfer {
        /// The billing details for BniVa Bank Transfer
        #[smithy(value_type = "Option<DokuBillingDetails>")]
        billing_details: Option<DokuBillingDetails>,
    },
    /// Pay by BRI virtual account transfer.
    #[smithy(nested_value_type)]
    #[schema(title = "BRI VA bank transfer")]
    BriVaBankTransfer {
        /// The billing details for BniVa Bank Transfer
        #[smithy(value_type = "Option<DokuBillingDetails>")]
        billing_details: Option<DokuBillingDetails>,
    },
    /// Pay by CIMB virtual account transfer.
    #[smithy(nested_value_type)]
    #[schema(title = "CIMB VA bank transfer")]
    CimbVaBankTransfer {
        /// The billing details for BniVa Bank Transfer
        #[smithy(value_type = "Option<DokuBillingDetails>")]
        billing_details: Option<DokuBillingDetails>,
    },
    /// Pay by Danamon virtual account transfer.
    #[smithy(nested_value_type)]
    #[schema(title = "Danamon VA bank transfer")]
    DanamonVaBankTransfer {
        /// The billing details for BniVa Bank Transfer
        #[smithy(value_type = "Option<DokuBillingDetails>")]
        billing_details: Option<DokuBillingDetails>,
    },
    /// Pay by Mandiri virtual account transfer.
    #[smithy(nested_value_type)]
    #[schema(title = "Mandiri VA bank transfer")]
    MandiriVaBankTransfer {
        /// The billing details for BniVa Bank Transfer
        #[smithy(value_type = "Option<DokuBillingDetails>")]
        billing_details: Option<DokuBillingDetails>,
    },
    /// Pay by Pix.
    #[smithy(nested_value_type)]
    #[schema(title = "Pix")]
    Pix {
        /// The Pix key for the transfer.
        #[schema(value_type = Option<String>, example = "a1f4102e-a446-4a57-bcce-6fa48899c1d1")]
        #[smithy(value_type = "Option<String>")]
        pix_key: Option<Secret<String>>,
        /// CPF is a Brazilian tax identification number
        #[schema(value_type = Option<String>, example = "10599054689")]
        #[smithy(value_type = "Option<String>")]
        cpf: Option<Secret<String>>,
        /// CNPJ is a Brazilian company tax identification number
        #[schema(value_type = Option<String>, example = "74469027417312")]
        #[smithy(value_type = "Option<String>")]
        cnpj: Option<Secret<String>>,
        /// The masked number of the bank account that sends the transfer.
        #[schema(value_type = Option<String>, example = "8b******-****-****-****-*******08bc5")]
        #[smithy(value_type = "Option<String>")]
        source_bank_account_id: Option<MaskedBankAccount>,
        /// Partially masked destination bank account number. Deprecated.
        #[schema(value_type = Option<String>, example = "********-****-460b-****-f23b4e71c97b", deprecated)]
        #[smithy(value_type = "Option<String>")]
        destination_bank_account_id: Option<MaskedBankAccount>,
        /// The expiration date and time for the Pix QR code in ISO 8601 format
        #[schema(value_type = Option<String>, example = "2025-09-10T10:11:12Z")]
        #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
        #[smithy(value_type = "Option<String>")]
        expiry_date: Option<PrimitiveDateTime>,
    },
    /// No details needed. Pay by Pix with an EMV code.
    #[smithy(nested_value_type)]
    #[schema(title = "Pix EMV")]
    PixEmv {},
    /// No details needed. Pay by Pix with a QR code.
    #[smithy(nested_value_type)]
    #[schema(title = "Pix QR")]
    PixQr {},
    /// No details needed. Set up Pix Automático with a QR code.
    #[smithy(nested_value_type)]
    #[schema(title = "Pix Automático QR")]
    PixAutomaticoQr {},
    /// Set up Pix Automático from the customer's bank account.
    #[smithy(nested_value_type)]
    #[schema(title = "Pix Automático push")]
    PixAutomaticoPush {
        /// Account number for Pix Automatico Push payment method
        #[schema(value_type = Option<String>, example = "550689")]
        #[smithy(value_type = "Option<String>")]
        account_number: Option<Secret<String>>,
        /// Branch code for Pix Automatico Push payment method
        #[schema(value_type = Option<String>, example = "2569")]
        #[smithy(value_type = "Option<String>")]
        branch_code: Option<Secret<String>>,
        /// Bank identifier for Pix Automatico Push payment method
        #[schema(value_type = Option<String>, example = "91193552")]
        #[smithy(value_type = "Option<String>")]
        bank_identifier: Option<Secret<String>>,
    },
    /// No details needed. Pay by PSE.
    #[smithy(nested_value_type)]
    #[schema(title = "PSE")]
    Pse {},
    /// Pay by local bank transfer.
    #[smithy(nested_value_type)]
    #[schema(title = "Local bank transfer")]
    LocalBankTransfer {
        /// The code of the customer's bank.
        #[smithy(value_type = "Option<String>")]
        bank_code: Option<String>,
    },
    /// No details needed. Pay by instant bank transfer.
    #[smithy(nested_value_type)]
    #[schema(title = "Instant bank transfer")]
    InstantBankTransfer {},
    /// No details needed. Pay by instant bank transfer in Finland.
    #[smithy(nested_value_type)]
    #[schema(title = "Instant bank transfer Finland")]
    InstantBankTransferFinland {},
    /// No details needed. Pay by instant bank transfer in Poland.
    #[smithy(nested_value_type)]
    #[schema(title = "Instant bank transfer Poland")]
    InstantBankTransferPoland {},
    /// Pay by Indonesian bank transfer.
    #[smithy(nested_value_type)]
    #[schema(title = "Indonesian bank transfer")]
    IndonesianBankTransfer {
        /// The customer's bank.
        #[schema(value_type = Option<BankNames>, example = "bri")]
        #[smithy(value_type = "Option<BankNames>")]
        bank_name: Option<common_enums::BankNames>,
    },
}

#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct DocumentDetails {
    /// Specifies the type of document - Cpf or Cnpj
    #[schema(value_type = Option<DocumentKind>, example = "cnpj")]
    pub document_type: DocumentKind,
    /// Cpf or Cnpj number
    #[schema(value_type = String, example = "20201210000155")]
    pub document_number: Secret<String>,
}

impl DocumentDetails {
    pub fn get_cpf_cnpj_split(&self) -> (Option<Secret<String>>, Option<Secret<String>>) {
        match self.document_type {
            DocumentKind::Cpf => (Some(self.document_number.clone()), None),
            DocumentKind::Cnpj => (None, Some(self.document_number.clone())),
            DocumentKind::Psn | DocumentKind::Other => (None, None),
        }
    }
}

/// Details for a real-time payment. Use the key for the method, for example `fps`.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum RealTimePaymentData {
    /// No details needed. The customer pays with FPS.
    #[smithy(nested_value_type)]
    #[schema(title = "FPS")]
    Fps {},
    /// No details needed. The customer pays with DuitNow.
    #[smithy(nested_value_type)]
    #[schema(title = "DuitNow")]
    DuitNow {},
    /// No details needed. The customer pays with PromptPay.
    #[smithy(nested_value_type)]
    #[schema(title = "PromptPay")]
    PromptPay {},
    /// No details needed. The customer pays with VietQR.
    #[smithy(nested_value_type)]
    #[schema(title = "VietQR")]
    VietQr {},
    /// No details needed. The customer pays with QRIS.
    #[smithy(nested_value_type)]
    #[schema(title = "QRIS")]
    Qris {},
}

impl GetAddressFromPaymentMethodData for BankTransferData {
    fn get_billing_address(&self) -> Option<Address> {
        match self {
            Self::AchBankTransfer { billing_details } => {
                billing_details.as_ref().map(|details| Address {
                    address: None,
                    phone: None,
                    email: details.email.clone(),
                })
            }
            Self::SepaBankTransfer {
                billing_details,
                country,
            } => billing_details.as_ref().map(|details| Address {
                address: Some(AddressDetails {
                    country: *country,
                    first_name: details.name.clone(),
                    ..AddressDetails::default()
                }),
                phone: None,
                email: details.email.clone(),
            }),
            Self::BacsBankTransfer { billing_details } => {
                billing_details.as_ref().map(|details| Address {
                    address: Some(AddressDetails {
                        first_name: details.name.clone(),
                        ..AddressDetails::default()
                    }),
                    phone: None,
                    email: details.email.clone(),
                })
            }
            Self::MultibancoBankTransfer { billing_details } => {
                billing_details.as_ref().map(|details| Address {
                    address: None,
                    phone: None,
                    email: details.email.clone(),
                })
            }
            Self::PermataBankTransfer { billing_details }
            | Self::BcaBankTransfer { billing_details }
            | Self::BniVaBankTransfer { billing_details }
            | Self::BriVaBankTransfer { billing_details }
            | Self::CimbVaBankTransfer { billing_details }
            | Self::DanamonVaBankTransfer { billing_details }
            | Self::MandiriVaBankTransfer { billing_details } => {
                billing_details.as_ref().map(|details| Address {
                    address: Some(AddressDetails {
                        first_name: details.first_name.clone(),
                        last_name: details.last_name.clone(),
                        ..AddressDetails::default()
                    }),
                    phone: None,
                    email: details.email.clone(),
                })
            }
            Self::LocalBankTransfer { .. }
            | Self::Pix { .. }
            | Self::PixEmv {}
            | Self::PixQr {}
            | Self::PixAutomaticoPush { .. }
            | Self::PixAutomaticoQr {}
            | Self::Pse {}
            | Self::InstantBankTransfer {}
            | Self::InstantBankTransferFinland {}
            | Self::IndonesianBankTransfer { .. }
            | Self::InstantBankTransferPoland {} => None,
        }
    }
}

/// Billing details for a bank debit.
#[derive(
    serde::Deserialize, serde::Serialize, Debug, Clone, ToSchema, Eq, PartialEq, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct BankDebitBilling {
    /// The billing name for bank debits
    #[schema(value_type = Option<String>, example = "John Doe")]
    #[smithy(value_type = "Option<String>")]
    pub name: Option<Secret<String>>,
    /// The billing email for bank debits
    #[schema(value_type = Option<String>, example = "example@example.com")]
    #[smithy(value_type = "Option<String>")]
    pub email: Option<Email>,
    /// The billing address for bank debits
    #[smithy(value_type = "Option<AddressDetails>")]
    pub address: Option<AddressDetails>,
}

impl GetAddressFromPaymentMethodData for BankDebitBilling {
    fn get_billing_address(&self) -> Option<Address> {
        let address = if let Some(mut address) = self.address.clone() {
            address.first_name = self.name.clone().or(address.first_name);
            Address {
                address: Some(address),
                email: self.email.clone(),
                phone: None,
            }
        } else {
            Address {
                address: Some(AddressDetails {
                    first_name: self.name.clone(),
                    ..AddressDetails::default()
                }),
                email: self.email.clone(),
                phone: None,
            }
        };

        Some(address)
    }
}

/// The wallet payment data. Use the key for the wallet, for example `apple_pay`.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
#[allow(clippy::large_enum_variant)]
pub enum WalletData {
    /// The wallet data for Ali Pay HK redirect
    #[schema(title = "AlipayHK redirect")]
    #[smithy(value_type = "AliPayHkRedirection")]
    AliPayHkRedirect(AliPayHkRedirection),
    /// The wallet data for Ali Pay QrCode
    #[schema(title = "Alipay QR")]
    #[smithy(value_type = "AliPayQr")]
    AliPayQr(Box<AliPayQr>),
    /// The wallet data for Ali Pay redirect
    #[schema(title = "Alipay redirect")]
    #[smithy(value_type = "AliPayRedirection")]
    AliPayRedirect(AliPayRedirection),
    /// The wallet data for Amazon Pay
    #[schema(title = "Amazon Pay")]
    #[smithy(value_type = "AmazonPayWalletData")]
    AmazonPay(AmazonPayWalletData),
    /// The wallet data for Amazon Pay redirect
    #[schema(title = "Amazon Pay redirect")]
    #[smithy(value_type = "AmazonPayRedirectData")]
    AmazonPayRedirect(AmazonPayRedirectData),
    /// The wallet data for Apple pay
    #[schema(title = "Apple Pay")]
    #[smithy(value_type = "ApplePayWalletData")]
    ApplePay(ApplePayWalletData),
    /// Wallet data for apple pay redirect flow
    #[schema(title = "Apple Pay redirect")]
    #[smithy(value_type = "ApplePayRedirectData")]
    ApplePayRedirect(Box<ApplePayRedirectData>),
    /// Wallet data for apple pay third party sdk flow
    #[schema(title = "Apple Pay third-party SDK")]
    #[smithy(value_type = "ApplePayThirdPartySdkData")]
    ApplePayThirdPartySdk(Box<ApplePayThirdPartySdkData>),
    /// The wallet data for Bluecode QR Code Redirect
    #[schema(title = "Bluecode redirect")]
    #[smithy(nested_value_type)]
    BluecodeRedirect {},
    /// The wallet data for Cashapp Qr
    #[schema(title = "Cash App QR")]
    #[smithy(value_type = "CashappQr")]
    CashappQr(Box<CashappQr>),
    /// Wallet data for DANA redirect flow
    #[schema(title = "DANA redirect")]
    #[smithy(nested_value_type)]
    DanaRedirect {},
    /// The wallet data for Gcash redirect
    #[schema(title = "GCash redirect")]
    #[smithy(value_type = "GcashRedirection")]
    GcashRedirect(GcashRedirection),
    /// The wallet data for GoPay redirect
    #[schema(title = "GoPay redirect")]
    #[smithy(value_type = "GoPayRedirection")]
    GoPayRedirect(GoPayRedirection),
    /// The wallet data for Google pay
    #[schema(title = "Google Pay")]
    #[smithy(value_type = "GooglePayWalletData")]
    GooglePay(GooglePayWalletData),
    /// Wallet data for google pay redirect flow
    #[schema(title = "Google Pay redirect")]
    #[smithy(value_type = "GooglePayRedirectData")]
    GooglePayRedirect(Box<GooglePayRedirectData>),
    /// Wallet data for Google pay third party sdk flow
    #[schema(title = "Google Pay third-party SDK")]
    #[smithy(value_type = "GooglePayThirdPartySdkData")]
    GooglePayThirdPartySdk(Box<GooglePayThirdPartySdkData>),
    /// The wallet data for KakaoPay redirect
    #[schema(title = "KakaoPay redirect")]
    #[smithy(value_type = "KakaoPayRedirection")]
    KakaoPayRedirect(KakaoPayRedirection),
    /// Wallet data for MbWay redirect flow
    #[schema(title = "MB WAY redirect")]
    #[smithy(value_type = "MbWayRedirection")]
    MbWayRedirect(Box<MbWayRedirection>),
    // The wallet data for Mifinity Ewallet
    #[schema(title = "Mifinity")]
    #[smithy(value_type = "MifinityData")]
    Mifinity(MifinityData),
    /// The wallet data for MobilePay redirect
    #[schema(title = "MobilePay redirect")]
    #[smithy(value_type = "MobilePayRedirection")]
    MobilePayRedirect(Box<MobilePayRedirection>),
    /// The wallet data for Momo redirect
    #[schema(title = "MoMo redirect")]
    #[smithy(value_type = "MomoRedirection")]
    MomoRedirect(MomoRedirection),
    /// This is for paypal redirection
    #[schema(title = "PayPal redirect")]
    #[smithy(value_type = "PaypalRedirection")]
    PaypalRedirect(PaypalRedirection),
    /// The wallet data for Paypal
    #[schema(title = "PayPal SDK")]
    #[smithy(value_type = "PayPalWalletData")]
    PaypalSdk(PayPalWalletData),
    /// The wallet data for Paysera
    #[schema(title = "Paysera")]
    #[smithy(value_type = "PayseraData")]
    Paysera(PayseraData),
    /// The wallet data for Paze
    #[schema(title = "Paze")]
    #[smithy(value_type = "PazeWalletData")]
    Paze(PazeWalletData),
    // The wallet data for RevolutPay
    #[schema(title = "Revolut Pay")]
    #[smithy(value_type = "RevolutPayData")]
    RevolutPay(RevolutPayData),
    /// The wallet data for Samsung Pay
    #[schema(title = "Samsung Pay")]
    #[smithy(value_type = "SamsungPayWalletData")]
    SamsungPay(Box<SamsungPayWalletData>),
    /// The wallet data for Skrill
    #[schema(title = "Skrill")]
    #[smithy(value_type = "SkrillData")]
    Skrill(SkrillData),
    /// The wallet data for Neteller
    #[schema(title = "Neteller")]
    #[smithy(value_type = "NetellerData")]
    Neteller(NetellerData),
    // The wallet data for Swish
    #[schema(title = "Swish QR")]
    #[smithy(value_type = "SwishQrData")]
    SwishQr(SwishQrData),
    /// The wallet data for Touch n Go Redirection
    #[schema(title = "Touch 'n Go redirect")]
    #[smithy(value_type = "TouchNGoRedirection")]
    TouchNGoRedirect(Box<TouchNGoRedirection>),
    /// Wallet data for Twint Redirection
    #[schema(title = "TWINT redirect")]
    #[smithy(nested_value_type)]
    TwintRedirect {},
    /// Wallet data for Vipps Redirection
    #[schema(title = "Vipps redirect")]
    #[smithy(nested_value_type)]
    VippsRedirect {},
    /// No details needed. The customer is redirected to Wero to pay.
    #[schema(title = "Wero redirect")]
    #[smithy(nested_value_type)]
    WeroRedirect {},
    /// The wallet data for WeChat Pay Display QrCode
    #[schema(title = "WeChat Pay QR")]
    #[smithy(value_type = "WeChatPayQr")]
    WeChatPayQr(Box<WeChatPayQr>),
    /// The wallet data for WeChat Pay Redirection
    #[schema(title = "WeChat Pay redirect")]
    #[smithy(value_type = "WeChatPayRedirection")]
    WeChatPayRedirect(Box<WeChatPayRedirection>),
}

impl WalletData {
    pub fn is_decrypted_flow(&self) -> bool {
        match self {
            Self::ApplePay(apple_pay) => match apple_pay.payment_data {
                common_types::payments::ApplePayPaymentData::Decrypted(_) => true,
                common_types::payments::ApplePayPaymentData::Encrypted(_) => false,
            },
            Self::GooglePay(google_pay) => match google_pay.tokenization_data {
                common_types::payments::GpayTokenizationData::Decrypted(_) => true,
                common_types::payments::GpayTokenizationData::Encrypted(_) => false,
            },
            _ => false,
        }
    }
}

impl GetAddressFromPaymentMethodData for WalletData {
    fn get_billing_address(&self) -> Option<Address> {
        match self {
            Self::MbWayRedirect(mb_way_redirect) => {
                let phone = PhoneDetails {
                    // Portuguese country code, this payment method is applicable only in portugal
                    country_code: Some("+351".into()),
                    number: mb_way_redirect.telephone_number.clone(),
                };

                Some(Address {
                    phone: Some(phone),
                    address: None,
                    email: None,
                })
            }
            Self::MobilePayRedirect(_) => None,
            Self::PaypalRedirect(paypal_redirect) => {
                paypal_redirect.email.clone().map(|email| Address {
                    email: Some(email),
                    address: None,
                    phone: None,
                })
            }
            Self::Mifinity(_)
            | Self::AliPayQr(_)
            | Self::AliPayRedirect(_)
            | Self::AliPayHkRedirect(_)
            | Self::MomoRedirect(_)
            | Self::KakaoPayRedirect(_)
            | Self::GoPayRedirect(_)
            | Self::GcashRedirect(_)
            | Self::AmazonPay(_)
            | Self::AmazonPayRedirect(_)
            | Self::Skrill(_)
            | Self::Neteller(_)
            | Self::Paysera(_)
            | Self::ApplePay(_)
            | Self::ApplePayRedirect(_)
            | Self::ApplePayThirdPartySdk(_)
            | Self::DanaRedirect {}
            | Self::GooglePay(_)
            | Self::GooglePayRedirect(_)
            | Self::GooglePayThirdPartySdk(_)
            | Self::PaypalSdk(_)
            | Self::Paze(_)
            | Self::SamsungPay(_)
            | Self::TwintRedirect {}
            | Self::VippsRedirect {}
            | Self::WeroRedirect {}
            | Self::TouchNGoRedirect(_)
            | Self::WeChatPayRedirect(_)
            | Self::WeChatPayQr(_)
            | Self::CashappQr(_)
            | Self::SwishQr(_)
            | Self::RevolutPay(_)
            | Self::BluecodeRedirect {} => None,
        }
    }
}

/// The response from the Paze wallet.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct PazeWalletData {
    /// The complete response from Paze.
    #[schema(value_type = String)]
    #[smithy(value_type = "String")]
    pub complete_response: Secret<String>,
}

/// The payment data Samsung Pay returns after the customer approves the payment.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct SamsungPayWalletData {
    #[smithy(value_type = "SamsungPayWalletCredentials")]
    pub payment_credential: SamsungPayWalletCredentials,
}

/// The payment credential Samsung Pay returns, from its web or app SDK.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case", untagged)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum SamsungPayWalletCredentials {
    #[smithy(value_type = "SamsungPayWebWalletData")]
    SamsungPayWalletDataForWeb(SamsungPayWebWalletData),
    #[smithy(value_type = "SamsungPayAppWalletData")]
    SamsungPayWalletDataForApp(SamsungPayAppWalletData),
}

impl From<SamsungPayCardBrand> for common_enums::SamsungPayCardBrand {
    fn from(samsung_pay_card_brand: SamsungPayCardBrand) -> Self {
        match samsung_pay_card_brand {
            SamsungPayCardBrand::Visa => Self::Visa,
            SamsungPayCardBrand::MasterCard => Self::MasterCard,
            SamsungPayCardBrand::Amex => Self::Amex,
            SamsungPayCardBrand::Discover => Self::Discover,
            SamsungPayCardBrand::Unknown => Self::Unknown,
        }
    }
}

#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
#[schema(title = "App")]
pub struct SamsungPayAppWalletData {
    /// Samsung Pay token data
    #[serde(rename = "3_d_s")]
    #[smithy(value_type = "SamsungPayTokenData")]
    pub token_data: SamsungPayTokenData,
    /// Brand of the payment card
    #[smithy(value_type = "SamsungPayCardBrand")]
    pub payment_card_brand: SamsungPayCardBrand,
    /// The payment currency.
    #[smithy(value_type = "String")]
    pub payment_currency_type: String,
    /// Last 4 digits of the device specific card number
    #[smithy(value_type = "Option<String>")]
    pub payment_last4_dpan: Option<String>,
    /// Last 4 digits of the card number
    #[smithy(value_type = "String")]
    pub payment_last4_fpan: String,
    /// Merchant reference id that was passed in the session call request
    #[smithy(value_type = "Option<String>")]
    pub merchant_ref: Option<String>,
    /// Specifies authentication method used
    #[smithy(value_type = "Option<String>")]
    pub method: Option<String>,
    /// Value if credential is enabled for recurring payment
    #[smithy(value_type = "Option<bool>")]
    pub recurring_payment: Option<bool>,
}

#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
#[schema(title = "Web")]
pub struct SamsungPayWebWalletData {
    /// Specifies authentication method used
    #[smithy(value_type = "Option<String>")]
    pub method: Option<String>,
    /// Value if credential is enabled for recurring payment
    #[smithy(value_type = "Option<bool>")]
    pub recurring_payment: Option<bool>,
    /// Brand of the payment card
    #[smithy(value_type = "SamsungPayCardBrand")]
    pub card_brand: SamsungPayCardBrand,
    /// Last 4 digits of the card number
    #[serde(rename = "card_last4digits")]
    #[smithy(value_type = "String")]
    pub card_last_four_digits: String,
    /// Samsung Pay token data
    #[serde(rename = "3_d_s")]
    #[smithy(value_type = "SamsungPayTokenData")]
    pub token_data: SamsungPayTokenData,
}

/// The encrypted payment token from Samsung Pay.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct SamsungPayTokenData {
    /// The 3DS type Samsung Pay used.
    #[serde(rename = "type")]
    #[smithy(value_type = "Option<String>")]
    pub three_ds_type: Option<String>,
    /// 3DS version used by Samsung Pay
    #[smithy(value_type = "String")]
    pub version: String,
    /// Samsung Pay encrypted payment credential data
    #[schema(value_type = String)]
    #[smithy(value_type = "String")]
    pub data: Secret<String>,
}

/// The card network, as Samsung Pay reports it.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "lowercase")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum SamsungPayCardBrand {
    #[serde(alias = "VI")]
    Visa,
    #[serde(alias = "MC")]
    MasterCard,
    #[serde(alias = "AX")]
    Amex,
    #[serde(alias = "DC")]
    Discover,
    #[serde(other)]
    Unknown,
}

/// Details for an open banking payment.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum OpenBankingData {
    /// No details needed. The customer pays through open banking.
    #[serde(rename = "open_banking_pis")]
    #[smithy(nested_value_type)]
    OpenBankingPIS {},
}

/// Details for a mobile payment, such as carrier billing.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum MobilePaymentData {
    /// Charge the payment to the customer's phone bill.
    #[smithy(nested_value_type)]
    DirectCarrierBilling {
        /// The customer's phone number.
        #[schema(value_type = String, example = "1234567890")]
        #[smithy(value_type = "String")]
        msisdn: String,
        /// A unique ID for the customer.
        #[schema(value_type = Option<String>, example = "02iacdYXGI9CnyJdoN8c7")]
        #[smithy(value_type = "Option<String>")]
        client_uid: Option<String>,
    },
}

/// The payment data Google Pay returns after the customer approves the payment.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct GooglePayWalletData {
    /// The payment method type, as Google Pay reports it.
    #[serde(rename = "type")]
    #[smithy(value_type = "String")]
    pub pm_type: String,
    /// User-facing message to describe the payment method that funds this transaction.
    #[smithy(value_type = "String")]
    pub description: String,
    /// The information of the payment method
    #[smithy(value_type = "GooglePayPaymentMethodInfo")]
    pub info: GooglePayPaymentMethodInfo,
    /// The tokenization data of Google pay
    #[schema(value_type = GpayTokenizationData)]
    #[smithy(value_type = "Object")]
    pub tokenization_data: common_types::payments::GpayTokenizationData,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, ToSchema)]
pub struct AmazonPaySessionTokenData {
    #[serde(rename = "amazon_pay")]
    pub data: AmazonPayMerchantCredentials,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, ToSchema)]
pub struct AmazonPayMerchantCredentials {
    /// Amazon Pay merchant account identifier
    pub merchant_id: String,
    /// Your Amazon Pay store ID.
    pub store_id: String,
}

/// No details needed. The customer is redirected to complete the Apple Pay payment.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct ApplePayRedirectData {}

/// No details needed. The customer is redirected to Amazon Pay to pay.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct AmazonPayRedirectData {}

/// No details needed for a Skrill payment.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct SkrillData {}

/// No details needed for a Neteller payment.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct NetellerData {}

/// No details needed for a Paysera payment.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct PayseraData {}

/// No details needed. The customer is redirected to complete the Google Pay payment.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct GooglePayRedirectData {}

/// The token from a third-party Google Pay SDK.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct GooglePayThirdPartySdkData {
    /// The token from the third-party SDK.
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub token: Option<Secret<String>>,
}

/// The token from a third-party Apple Pay SDK.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct ApplePayThirdPartySdkData {
    /// The token from the third-party SDK.
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub token: Option<Secret<String>>,
}

/// No details needed. The customer is redirected to WeChat Pay to pay.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct WeChatPayRedirection {}

#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct WeChatPay {}

/// No details needed. The customer pays by scanning a WeChat Pay QR code.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct WeChatPayQr {}

/// No details needed. The customer pays by scanning a Cash App QR code.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct CashappQr {}

#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
/// The customer's PayPal account details.
pub struct PaypalRedirection {
    /// The customer's PayPal email address.
    #[schema(max_length = 255, value_type = Option<String>, example = "johntest@test.com")]
    #[smithy(value_type = "Option<String>")]
    pub email: Option<Email>,
    /// The PayPal payer ID.
    #[schema(value_type = Option<String>, example = "7DY7FRMPQ8CT6")]
    #[smithy(value_type = "Option<String>")]
    pub payer_id: Option<Secret<String>>,
}

impl From<payment_methods::PaymentMethodDataWalletInfo> for PaypalRedirection {
    fn from(info: payment_methods::PaymentMethodDataWalletInfo) -> Self {
        Self {
            email: info.email,
            payer_id: info.provider_details.and_then(|details| match details {
                payment_methods::WalletProviderDetails::PayPal(info) => info.payer_id,
            }),
        }
    }
}

/// No details needed. The customer pays by scanning an Alipay QR code.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct AliPayQr {}

/// No details needed. The customer is redirected to Alipay to pay.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct AliPayRedirection {}

/// No details needed. The customer is redirected to AlipayHK to pay.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct AliPayHkRedirection {}

#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct BluecodeQrRedirect {}

/// No details needed. The customer is redirected to MoMo to pay.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct MomoRedirection {}

/// No details needed. The customer is redirected to KakaoPay to pay.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct KakaoPayRedirection {}

/// No details needed. The customer is redirected to GoPay to pay.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct GoPayRedirection {}

/// No details needed. The customer is redirected to GCash to pay.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct GcashRedirection {}

/// No details needed. The customer is redirected to MobilePay to pay.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct MobilePayRedirection {}

/// The customer's phone number for MB WAY.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct MbWayRedirection {
    /// Telephone number of the shopper. Should be Portuguese phone number.
    #[schema(value_type = String)]
    #[smithy(value_type = "Option<String>")]
    pub telephone_number: Option<Secret<String>>,
}

/// Details of the card the customer chose in Google Pay.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct GooglePayPaymentMethodInfo {
    /// The card network, as Google Pay reports it.
    #[smithy(value_type = "String")]
    pub card_network: String,
    /// The last four digits of the card.
    #[smithy(value_type = "String")]
    pub card_details: String,
    //assurance_details of the card
    #[smithy(value_type = "Option<GooglePayAssuranceDetails>")]
    pub assurance_details: Option<GooglePayAssuranceDetails>,
    /// Card funding source for the selected payment method
    #[smithy(value_type = "Option<GooglePayCardFundingSource>")]
    pub card_funding_source: Option<GooglePayCardFundingSource>,
}

/// Google Pay's checks on the card and the cardholder.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct GooglePayAssuranceDetails {
    /// Whether Google Pay validated that the cardholder has the card.
    #[smithy(value_type = "bool")]
    pub card_holder_authenticated: bool,
    /// Whether the account was checked through identification and verification (ID&V).
    #[smithy(value_type = "bool")]
    pub account_verified: bool,
}

/// The token from the PayPal SDK.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct PayPalWalletData {
    /// Token generated for the Apple pay
    #[smithy(value_type = "String")]
    pub token: String,
}

/// No details needed. The customer is redirected to Touch 'n Go to pay.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct TouchNGoRedirection {}

/// No details needed. The customer pays by scanning a Swish QR code.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct SwishQrData {}

/// No details needed for a Revolut Pay payment.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct RevolutPayData {}

/// Customer details for a MiFinity payment.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct MifinityData {
    /// The customer's date of birth.
    #[schema(value_type = Date)]
    #[smithy(value_type = "String")]
    pub date_of_birth: Secret<Date>,
    /// The customer's preferred language.
    #[smithy(value_type = "Option<String>")]
    pub language_preference: Option<String>,
}

/// The Amazon Pay checkout session to pay with.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct AmazonPayWalletData {
    /// The Amazon Pay checkout session ID.
    #[smithy(value_type = "String")]
    pub checkout_session_id: String,
}

/// The payment data Apple Pay returns after the customer approves the payment.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct ApplePayWalletData {
    /// The payment data of Apple pay
    #[schema(value_type = ApplePayPaymentData)]
    #[smithy(value_type = "Object")]
    pub payment_data: common_types::payments::ApplePayPaymentData,
    /// The payment method of Apple pay
    #[smithy(value_type = "ApplepayPaymentMethod")]
    pub payment_method: ApplepayPaymentMethod,
    /// The unique identifier for the transaction
    #[smithy(value_type = "String")]
    pub transaction_identifier: String,
}

/// Details of the card the customer chose in Apple Pay.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct ApplepayPaymentMethod {
    /// The name to be displayed on Apple Pay button
    #[smithy(value_type = "String")]
    pub display_name: String,
    /// The network of the Apple pay payment method
    #[smithy(value_type = "String")]
    pub network: String,
    /// The type of the payment method
    #[serde(rename = "type")]
    #[smithy(value_type = "String")]
    pub pm_type: String,
    /// The card's expiry month.
    #[schema(value_type = Option<String>, example = "12")]
    pub card_exp_month: Option<Secret<String>>,
    /// The card's expiry year.
    #[schema(value_type = Option<String>, example = "003925")]
    pub card_exp_year: Option<Secret<String>>,
    /// Bin of the DPAN (device PAN) obtained from decrypting the Apple Pay payment data
    pub device_pan_bin: Option<String>,
    /// First eight digits of the DPAN, populated when the extended card BIN setting is enabled
    #[schema(value_type = Option<String>, example = "42424242")]
    pub device_pan_extended_bin: Option<String>,
    /// Bin of the underlying card, provided by the connector when it resolves the DPAN
    pub card_bin: Option<String>,
    // The card's type (eg. Credit, Debit), as returned by the connector
    #[schema(value_type = Option<CardType>)]
    pub card_type: Option<api_enums::CardType>,
    /// Unique authorisation code generated for the payment
    pub auth_code: Option<String>,
    /// The card's product/subtype, as returned by the connector
    pub card_subtype: Option<String>,
    /// The card's segment (e.g. consumer, commercial), as returned by the connector
    #[schema(value_type = Option<CardSegmentType>)]
    pub card_segment_type: Option<api_enums::CardSegmentType>,
    /// The card's funding source (e.g. credit, debit), as returned by the connector
    #[schema(value_type = Option<FundingSource>)]
    pub funding_source: Option<api_enums::FundingSource>,
    /// The name of the card issuer, as returned by the connector
    pub issuer_name: Option<String>,
    /// The country of the card issuer, as returned by the connector
    #[schema(value_type = Option<CountryAlpha2>, example = "US")]
    pub issuer_country: Option<api_enums::CountryAlpha2>,
    /// Additional payment checks done by the processor.
    pub payment_checks: Option<serde_json::Value>,
}

/// Details of the card used for the payment.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct CardResponse {
    /// The last four digits of the card number.
    #[smithy(value_type = "Option<String>")]
    pub last4: Option<String>,
    /// The card type, for example `CREDIT` or `DEBIT`.
    #[smithy(value_type = "Option<String>")]
    pub card_type: Option<String>,
    /// The product the card is issued under, e.g. `CLASSIC` or `ELECTRON`.
    #[smithy(value_type = "Option<String>")]
    pub card_subtype: Option<String>,
    /// The segment the card is issued to, as recorded against its BIN
    #[schema(value_type = Option<CardSegmentType>, example = "consumer")]
    #[smithy(value_type = "Option<CardSegmentType>")]
    pub card_segment_type: Option<api_enums::CardSegmentType>,
    /// How the card is funded, as recorded against its BIN. More granular than
    /// `card_type`, which collapses deferred debit and charge cards.
    #[schema(value_type = Option<FundingSource>, example = "CREDIT")]
    #[smithy(value_type = "Option<FundingSource>")]
    pub funding_source: Option<api_enums::FundingSource>,
    /// The card network, for example `Visa`.
    #[schema(value_type = Option<CardNetwork>, example = "Visa")]
    #[smithy(value_type = "Option<CardNetwork>")]
    pub card_network: Option<api_enums::CardNetwork>,
    /// The bank that issued the card.
    #[smithy(value_type = "Option<String>")]
    pub card_issuer: Option<String>,
    /// The country where the card was issued.
    #[smithy(value_type = "Option<String>")]
    pub card_issuing_country: Option<String>,
    /// The first six digits of the card number.
    #[smithy(value_type = "Option<String>")]
    pub card_isin: Option<String>,
    /// The first eight digits of the card number.
    #[smithy(value_type = "Option<String>")]
    pub card_extended_bin: Option<String>,
    /// The card's expiry month.
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub card_exp_month: Option<Secret<String>>,
    /// The card's expiry year.
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub card_exp_year: Option<Secret<String>>,
    /// The cardholder's name.
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub card_holder_name: Option<Secret<String>>,
    /// The processor's checks on the CVC and billing address. The format depends on the processor.
    #[smithy(value_type = "Option<Object>")]
    pub payment_checks: Option<serde_json::Value>,
    /// Details of the 3DS authentication. The format depends on the processor.
    #[smithy(value_type = "Option<Object>")]
    pub authentication_data: Option<serde_json::Value>,
    /// The authorization code for the payment.
    #[smithy(value_type = "Option<String>")]
    pub auth_code: Option<String>,
}

#[derive(Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub struct RewardData {
    /// The merchant ID with which we have to call the connector
    #[schema(value_type = String)]
    pub merchant_id: id_type::MerchantId,
}

/// Details for a Boleto voucher payment.
#[derive(
    Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct BoletoVoucherData {
    /// The shopper's social security number (CPF or CNPJ)
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub social_security_number: Option<Secret<String>>,

    /// The shopper's bank account number associated with the boleto
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub bank_number: Option<Secret<String>>,

    /// The type of identification document used (e.g., CPF or CNPJ)
    #[schema(value_type = Option<DocumentKind>, example = "cpf")]
    #[smithy(value_type = "Option<DocumentKind>")]
    pub document_type: Option<DocumentKind>,

    /// The fine percentage charged if payment is overdue
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub fine_percentage: Option<String>,

    /// The number of days after the due date when the fine is applied
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub fine_quantity_days: Option<String>,

    /// The interest percentage charged on late payments
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub interest_percentage: Option<String>,

    /// The number of days after which the boleto is written off (canceled)
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub write_off_quantity_days: Option<String>,

    /// Custom messages or instructions to display on the boleto
    #[schema(value_type = Option<Vec<String>>)]
    #[smithy(value_type = "Option<Vec<String>>")]
    pub messages: Option<Vec<String>>,

    /// The Boleto's due date, as `YYYY-MM-DD`.
    // #[serde(with = "common_utils::custom_serde::date_yyyy_mm_dd::option")]
    #[schema(value_type = Option<String>, format = "date", example = "2025-08-22")]
    #[smithy(value_type = "Option<String>")]
    // The date upon which the boleto is due and is of format: "YYYY-MM-DD"
    pub due_date: Option<String>,
}

/// Details for a voucher payment. Use the key for the voucher, for example `boleto`.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum VoucherData {
    #[smithy(value_type = "BoletoVoucherData")]
    #[schema(title = "Boleto")]
    Boleto(Box<BoletoVoucherData>),
    #[smithy(value_type = "smithy.api#Unit")]
    #[schema(title = "Efecty")]
    Efecty,
    #[smithy(value_type = "smithy.api#Unit")]
    #[schema(title = "PagoEfectivo")]
    PagoEfectivo,
    #[smithy(value_type = "smithy.api#Unit")]
    #[schema(title = "RedCompra")]
    RedCompra,
    #[smithy(value_type = "smithy.api#Unit")]
    #[schema(title = "RedPagos")]
    RedPagos,
    #[smithy(value_type = "AlfamartVoucherData")]
    #[schema(title = "Alfamart")]
    Alfamart(Box<AlfamartVoucherData>),
    #[smithy(value_type = "IndomaretVoucherData")]
    #[schema(title = "Indomaret")]
    Indomaret(Box<IndomaretVoucherData>),
    #[smithy(value_type = "smithy.api#Unit")]
    #[schema(title = "OXXO")]
    Oxxo,
    #[smithy(value_type = "JCSVoucherData")]
    #[schema(title = "7-Eleven")]
    SevenEleven(Box<JCSVoucherData>),
    #[smithy(value_type = "JCSVoucherData")]
    #[schema(title = "Lawson")]
    Lawson(Box<JCSVoucherData>),
    #[smithy(value_type = "JCSVoucherData")]
    #[schema(title = "Ministop")]
    MiniStop(Box<JCSVoucherData>),
    #[smithy(value_type = "JCSVoucherData")]
    #[schema(title = "FamilyMart")]
    FamilyMart(Box<JCSVoucherData>),
    #[smithy(value_type = "JCSVoucherData")]
    #[schema(title = "Seicomart")]
    Seicomart(Box<JCSVoucherData>),
    #[smithy(value_type = "JCSVoucherData")]
    #[schema(title = "Pay-easy")]
    PayEasy(Box<JCSVoucherData>),
}

impl GetAddressFromPaymentMethodData for VoucherData {
    fn get_billing_address(&self) -> Option<Address> {
        match self {
            Self::Alfamart(voucher_data) => Some(Address {
                address: Some(AddressDetails {
                    first_name: voucher_data.first_name.clone(),
                    last_name: voucher_data.last_name.clone(),
                    ..AddressDetails::default()
                }),
                phone: None,
                email: voucher_data.email.clone(),
            }),
            Self::Indomaret(voucher_data) => Some(Address {
                address: Some(AddressDetails {
                    first_name: voucher_data.first_name.clone(),
                    last_name: voucher_data.last_name.clone(),
                    ..AddressDetails::default()
                }),
                phone: None,
                email: voucher_data.email.clone(),
            }),
            Self::Lawson(voucher_data)
            | Self::MiniStop(voucher_data)
            | Self::FamilyMart(voucher_data)
            | Self::Seicomart(voucher_data)
            | Self::PayEasy(voucher_data)
            | Self::SevenEleven(voucher_data) => Some(Address {
                address: Some(AddressDetails {
                    first_name: voucher_data.first_name.clone(),
                    last_name: voucher_data.last_name.clone(),
                    ..AddressDetails::default()
                }),
                phone: Some(PhoneDetails {
                    number: voucher_data.phone_number.clone().map(Secret::new),
                    country_code: None,
                }),
                email: voucher_data.email.clone(),
            }),
            Self::Boleto(_)
            | Self::Efecty
            | Self::PagoEfectivo
            | Self::RedCompra
            | Self::RedPagos
            | Self::Oxxo => None,
        }
    }
}

/// Use custom serializer to provide backwards compatible response for `reward` payment_method_data
pub fn serialize_payment_method_data_response<S>(
    payment_method_data_response: &Option<PaymentMethodDataResponseWithBilling>,
    serializer: S,
) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    if let Some(payment_method_data_response) = payment_method_data_response {
        if let Some(payment_method_data) = payment_method_data_response.payment_method_data.as_ref()
        {
            match payment_method_data {
                PaymentMethodDataResponse::Reward {} => serializer.serialize_str("reward"),
                PaymentMethodDataResponse::BankDebit(_)
                | PaymentMethodDataResponse::BankRedirect(_)
                | PaymentMethodDataResponse::Card(_)
                | PaymentMethodDataResponse::CardRedirect(_)
                | PaymentMethodDataResponse::CardToken(_)
                | PaymentMethodDataResponse::Crypto(_)
                | PaymentMethodDataResponse::MandatePayment {}
                | PaymentMethodDataResponse::GiftCard(_)
                | PaymentMethodDataResponse::PayLater(_)
                | PaymentMethodDataResponse::RealTimePayment(_)
                | PaymentMethodDataResponse::MobilePayment(_)
                | PaymentMethodDataResponse::Upi(_)
                | PaymentMethodDataResponse::Wallet(_)
                | PaymentMethodDataResponse::BankTransfer(_)
                | PaymentMethodDataResponse::OpenBanking(_)
                | PaymentMethodDataResponse::Voucher(_)
                | PaymentMethodDataResponse::NetworkToken(_) => {
                    payment_method_data_response.serialize(serializer)
                }
            }
        } else {
            // Can serialize directly because there is no `payment_method_data`
            payment_method_data_response.serialize(serializer)
        }
    } else {
        serializer.serialize_none()
    }
}

#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum PaymentMethodDataResponse {
    #[smithy(value_type = "CardResponse")]
    #[schema(title = "Card")]
    Card(Box<CardResponse>),
    #[smithy(value_type = "BankTransferResponse")]
    #[schema(title = "Bank transfer")]
    BankTransfer(Box<BankTransferResponse>),
    #[smithy(value_type = "WalletResponse")]
    #[schema(title = "Wallet")]
    Wallet(Box<WalletResponse>),
    #[smithy(value_type = "PaylaterResponse")]
    #[schema(title = "Pay later")]
    PayLater(Box<PaylaterResponse>),
    #[smithy(value_type = "BankRedirectResponse")]
    #[schema(title = "Bank redirect")]
    BankRedirect(Box<BankRedirectResponse>),
    #[smithy(value_type = "CryptoResponse")]
    #[schema(title = "Crypto")]
    Crypto(Box<CryptoResponse>),
    #[smithy(value_type = "BankDebitResponse")]
    #[schema(title = "Bank debit")]
    BankDebit(Box<BankDebitResponse>),
    /// The payment used a mandate. No further details are returned.
    #[smithy(nested_value_type)]
    #[schema(title = "Mandate payment")]
    MandatePayment {},
    /// The payment used rewards. No further details are returned.
    #[smithy(nested_value_type)]
    #[schema(title = "Reward")]
    Reward {},
    #[smithy(value_type = "RealTimePaymentDataResponse")]
    #[schema(title = "Real-time payment")]
    RealTimePayment(Box<RealTimePaymentDataResponse>),
    #[smithy(value_type = "UpiResponse")]
    #[schema(title = "UPI")]
    Upi(Box<UpiResponse>),
    #[smithy(value_type = "VoucherResponse")]
    #[schema(title = "Voucher")]
    Voucher(Box<VoucherResponse>),
    #[smithy(value_type = "GiftCardResponse")]
    #[schema(title = "Gift card")]
    GiftCard(Box<GiftCardResponse>),
    #[smithy(value_type = "CardRedirectResponse")]
    #[schema(title = "Card redirect")]
    CardRedirect(Box<CardRedirectResponse>),
    #[smithy(value_type = "CardTokenResponse")]
    #[schema(title = "Card token")]
    CardToken(Box<CardTokenResponse>),
    #[smithy(value_type = "OpenBankingResponse")]
    #[schema(title = "Open banking")]
    OpenBanking(Box<OpenBankingResponse>),
    #[smithy(value_type = "MobilePaymentResponse")]
    #[schema(title = "Mobile payment")]
    MobilePayment(Box<MobilePaymentResponse>),
    #[schema(title = "Network token")]
    NetworkToken(Box<NetworkTokenResponse>),
}

/// Details of the bank account that was debited.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct BankDebitResponse {
    #[serde(flatten)]
    #[schema(value_type = Option<BankDebitAdditionalData>)]
    #[smithy(value_type = "Option<BankDebitAdditionalData>")]
    details: Option<BankDebitAdditionalData>,
}

/// Details of the bank redirect payment.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case", tag = "type")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct BankRedirectResponse {
    /// Name of the bank
    #[schema(value_type = Option<BankNames>)]
    #[smithy(value_type = "Option<BankNames>")]
    pub bank_name: Option<common_enums::BankNames>,
    #[serde(flatten)]
    #[schema(value_type = Option<BankRedirectDetails>)]
    #[smithy(value_type = "Option<BankRedirectDetails>")]
    pub details: Option<BankRedirectDetails>,
    /// customer info for interac payment method
    #[schema(value_type = Option<InteracPaymentMethod>)]
    pub interac: Option<InteracPaymentMethod>,
}

/// Details of the bank transfer payment.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct BankTransferResponse {
    #[serde(flatten)]
    #[schema(value_type = Option<BankTransferAdditionalData>)]
    #[smithy(value_type = "Option<BankTransferAdditionalData>")]
    details: Option<BankTransferAdditionalData>,
}

/// Details of the card redirect payment.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct CardRedirectResponse {
    #[serde(flatten)]
    #[smithy(value_type = "Option<CardRedirectData>")]
    details: Option<CardRedirectData>,
}

/// Details of the card token used for the payment.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct CardTokenResponse {
    #[serde(flatten)]
    #[schema(value_type = Option<CardTokenAdditionalData>)]
    #[smithy(value_type = "Option<CardTokenAdditionalData>")]
    details: Option<CardTokenAdditionalData>,
}

/// Details of the cryptocurrency payment.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct CryptoResponse {
    #[serde(flatten)]
    #[smithy(value_type = "Option<CryptoData>")]
    details: Option<CryptoData>,
}

/// Details of the gift card used for the payment.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct GiftCardResponse {
    #[serde(flatten)]
    #[schema(value_type = Option<GiftCardAdditionalData>)]
    #[smithy(value_type = "Option<GiftCardAdditionalData>")]
    details: Option<GiftCardAdditionalData>,
}

/// Details of the open banking payment.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct OpenBankingResponse {
    #[serde(flatten)]
    #[smithy(value_type = "Option<OpenBankingData>")]
    details: Option<OpenBankingData>,
}

/// Details of the mobile payment.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct MobilePaymentResponse {
    #[serde(flatten)]
    #[smithy(value_type = "Option<MobilePaymentData>")]
    details: Option<MobilePaymentData>,
}

/// Details of the real-time payment.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct RealTimePaymentDataResponse {
    #[serde(flatten)]
    #[smithy(value_type = "Option<RealTimePaymentData>")]
    details: Option<RealTimePaymentData>,
}

/// Details of the UPI payment.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct UpiResponse {
    #[serde(flatten)]
    #[schema(value_type = Option<UpiAdditionalData>)]
    #[smithy(value_type = "Option<UpiAdditionalData>")]
    details: Option<UpiAdditionalData>,
}

/// Details of the voucher payment.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct VoucherResponse {
    #[serde(flatten)]
    #[smithy(value_type = "Option<VoucherData>")]
    details: Option<VoucherData>,
}

/// Details of the pay later payment.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct PaylaterResponse {
    #[smithy(value_type = "Option<KlarnaSdkPaymentMethodResponse>")]
    klarna_sdk: Option<KlarnaSdkPaymentMethodResponse>,
}

/// Details of the wallet payment.
#[derive(
    Eq, PartialEq, Clone, Debug, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct WalletResponse {
    #[serde(flatten)]
    #[smithy(value_type = "Option<WalletResponseData>")]
    details: Option<WalletResponseData>,
}

/// Hyperswitch supports SDK integration with Apple Pay and Google Pay wallets. For other wallets, we integrate with their respective connectors, redirecting the customer to the connector for wallet payments. As a result, we don’t receive any payment method data in the confirm call for payments made through other wallets.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum WalletResponseData {
    #[schema(value_type = WalletAdditionalDataForCard)]
    #[smithy(value_type = "Option<WalletAdditionalDataForCard>")]
    #[schema(title = "Apple Pay")]
    ApplePay(Box<WalletAdditionalDataForCard>),
    #[schema(value_type = WalletAdditionalDataForCard)]
    #[smithy(value_type = "Option<WalletAdditionalDataForCard>")]
    #[schema(title = "Google Pay")]
    GooglePay(Box<WalletAdditionalDataForCard>),
    #[schema(value_type = WalletAdditionalDataForCard)]
    #[smithy(value_type = "Option<WalletAdditionalDataForCard>")]
    #[schema(title = "Samsung Pay")]
    SamsungPay(Box<WalletAdditionalDataForCard>),
    #[schema(value_type = PaypalWalletAdditionalData)]
    #[smithy(value_type = "Option<PaypalWalletAdditionalData>")]
    #[schema(title = "PayPal")]
    Paypal(Box<PaypalWalletAdditionalData>),
}

/// Details of the Klarna SDK payment.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct KlarnaSdkPaymentMethodResponse {
    /// The Klarna payment type used.
    #[smithy(value_type = "Option<String>")]
    pub payment_type: Option<String>,
}

#[derive(
    Debug, Clone, Eq, PartialEq, serde::Deserialize, ToSchema, serde::Serialize, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
/// The payment method details used for the payment, with the billing address.
pub struct PaymentMethodDataResponseWithBilling {
    // The struct is flattened in order to provide backwards compatibility
    #[serde(flatten)]
    #[smithy(value_type = "Option<PaymentMethodDataResponse>")]
    pub payment_method_data: Option<PaymentMethodDataResponse>,
    pub billing: Option<Address>,
}

impl PaymentMethodDataResponseWithBilling {
    pub fn get_card_network(&self) -> Option<common_enums::CardNetwork> {
        match self {
            Self {
                payment_method_data: Some(PaymentMethodDataResponse::Card(card)),
                ..
            } => card.card_network.clone(),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Eq, PartialEq, serde::Deserialize, ToSchema, serde::Serialize)]
pub struct CustomRecoveryPaymentMethodData {
    /// Primary payment method token at payment processor end, i.e. the connector token or connector mandate id.
    #[schema(value_type = String, example = "token_1234")]
    pub primary_processor_payment_method_token: Secret<String>,

    /// Card details associated with the primary payment method token.
    pub payment_method_metadata: AdditionalCardInfo,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, ToSchema)]
#[cfg(feature = "v1")]
pub enum PaymentIdType {
    /// The identifier for payment intent
    PaymentIntentId(id_type::PaymentId),
    /// The identifier for connector transaction
    ConnectorTransactionId(String),
    /// The identifier for payment attempt
    PaymentAttemptId(String),
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, ToSchema)]
#[cfg(feature = "v2")]
pub enum PaymentIdType {
    /// The identifier for payment intent
    PaymentIntentId(id_type::GlobalPaymentId),
    /// The identifier for connector transaction
    ConnectorTransactionId(String),
    /// The identifier for payment attempt
    PaymentAttemptId(String),
}

#[cfg(feature = "v1")]
impl fmt::Display for PaymentIdType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PaymentIntentId(payment_id) => {
                write!(
                    f,
                    "payment_intent_id = \"{}\"",
                    payment_id.get_string_repr()
                )
            }
            Self::ConnectorTransactionId(connector_transaction_id) => write!(
                f,
                "connector_transaction_id = \"{connector_transaction_id}\""
            ),
            Self::PaymentAttemptId(payment_attempt_id) => {
                write!(f, "payment_attempt_id = \"{payment_attempt_id}\"")
            }
        }
    }
}

#[cfg(feature = "v1")]
impl Default for PaymentIdType {
    fn default() -> Self {
        Self::PaymentIntentId(Default::default())
    }
}

/// A postal address, with an optional phone number and email.
#[derive(
    Default,
    Clone,
    Debug,
    Eq,
    PartialEq,
    ToSchema,
    serde::Deserialize,
    serde::Serialize,
    SmithyModel,
)]
// #[serde(deny_unknown_fields)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct Address {
    /// Provide the address details
    #[smithy(value_type = "Option<AddressDetails>")]
    pub address: Option<AddressDetails>,

    #[smithy(value_type = "Option<PhoneDetails>")]
    pub phone: Option<PhoneDetails>,

    /// The email address of the contact at this address.
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub email: Option<Email>,
}

impl hyperswitch_masking::SerializableSecret for Address {}

impl Address {
    /// Unify the address, giving priority to `self` when details are present in both
    pub fn unify_address(self, other: Option<&Self>) -> Self {
        let other_address_details = other.and_then(|address| address.address.as_ref());
        Self {
            address: self
                .address
                .map(|address| address.unify_address_details(other_address_details))
                .or(other_address_details.cloned()),
            email: self.email.or(other.and_then(|other| other.email.clone())),
            phone: self.phone.or(other.and_then(|other| other.phone.clone())),
        }
    }
}

// used by customers also, could be moved outside
/// The street address: address lines, city, state, postal code and country, and the name of the person at the address.
#[derive(
    Clone,
    Default,
    Debug,
    Eq,
    serde::Deserialize,
    serde::Serialize,
    PartialEq,
    ToSchema,
    SmithyModel,
)]
// #[serde(deny_unknown_fields)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct AddressDetails {
    /// The city, district, suburb, town, or village of the address.
    #[schema(max_length = 50, example = "New York")]
    #[smithy(value_type = "Option<String>")]
    pub city: Option<String>,

    /// The two-letter ISO 3166-1 alpha-2 country code (e.g., US, GB).
    #[schema(value_type = Option<CountryAlpha2>, example = "US")]
    #[smithy(value_type = "Option<CountryAlpha2>")]
    pub country: Option<api_enums::CountryAlpha2>,

    /// The first line of the street address or P.O. Box.
    #[schema(value_type = Option<String>, max_length = 200, example = "123, King Street")]
    #[smithy(value_type = "Option<String>")]
    pub line1: Option<Secret<String>>,

    /// The second line of the street address or P.O. Box (e.g., apartment, suite, unit, or building).
    #[schema(value_type = Option<String>, max_length = 50, example = "Powelson Avenue")]
    #[smithy(value_type = "Option<String>")]
    pub line2: Option<Secret<String>>,

    /// The third line of the street address, if applicable.
    #[schema(value_type = Option<String>, max_length = 50, example = "Bridgewater")]
    #[smithy(value_type = "Option<String>")]
    pub line3: Option<Secret<String>>,

    /// The ZIP or postal code of the address.
    #[schema(value_type = Option<String>, max_length = 50, example = "08807")]
    #[smithy(value_type = "Option<String>")]
    pub zip: Option<Secret<String>>,

    /// The state, province or region of the address, for example `New York`.
    #[schema(value_type = Option<String>, example = "New York")]
    #[smithy(value_type = "Option<String>")]
    pub state: Option<Secret<String>>,

    /// The first name of the person at this address.
    #[schema(value_type = Option<String>, max_length = 255, example = "John")]
    #[smithy(value_type = "Option<String>")]
    pub first_name: Option<Secret<String>>,

    /// The last name of the person at this address.
    #[schema(value_type = Option<String>, max_length = 255, example = "Doe")]
    #[smithy(value_type = "Option<String>")]
    pub last_name: Option<Secret<String>>,

    /// The zip/postal code of the origin
    #[schema(value_type = Option<String>, max_length = 50, example = "08807")]
    #[smithy(value_type = "Option<String>")]
    pub origin_zip: Option<Secret<String>>,
}

impl AddressDetails {
    /// The address with surrounding whitespace removed from the first and last names.
    pub fn with_trimmed_names(self) -> Self {
        Self {
            first_name: self.first_name.and_then(SecretStringExt::trim_to_non_empty),
            last_name: self.last_name.and_then(SecretStringExt::trim_to_non_empty),
            ..self
        }
    }

    pub fn get_optional_full_name(&self) -> Option<Secret<String>> {
        match (self.first_name.as_ref(), self.last_name.as_ref()) {
            (Some(first_name), Some(last_name)) => Some(Secret::new(format!(
                "{} {}",
                first_name.peek(),
                last_name.peek()
            ))),
            (Some(name), None) | (None, Some(name)) => Some(name.to_owned()),
            _ => None,
        }
    }

    pub fn unify_address_details(self, other: Option<&Self>) -> Self {
        if let Some(other) = other {
            let (first_name, last_name) = if self
                .first_name
                .as_ref()
                .is_some_and(|first_name| !first_name.is_empty_after_trim())
            {
                (self.first_name, self.last_name)
            } else {
                (other.first_name.clone(), other.last_name.clone())
            };

            Self {
                first_name,
                last_name,
                city: self.city.or(other.city.clone()),
                country: self.country.or(other.country),
                line1: self.line1.or(other.line1.clone()),
                line2: self.line2.or(other.line2.clone()),
                line3: self.line3.or(other.line3.clone()),
                zip: self.zip.or(other.zip.clone()),
                state: self.state.or(other.state.clone()),
                origin_zip: self.origin_zip.or(other.origin_zip.clone()),
            }
        } else {
            self
        }
    }
}

pub struct AddressDetailsWithPhone {
    pub address: Option<AddressDetails>,
    pub phone_number: Option<Secret<String>>,
    pub email: Option<Email>,
}

pub struct EncryptableAddressDetails {
    pub line1: crypto::OptionalEncryptableSecretString,
    pub line2: crypto::OptionalEncryptableSecretString,
    pub line3: crypto::OptionalEncryptableSecretString,
    pub state: crypto::OptionalEncryptableSecretString,
    pub zip: crypto::OptionalEncryptableSecretString,
    pub first_name: crypto::OptionalEncryptableSecretString,
    pub last_name: crypto::OptionalEncryptableSecretString,
    pub phone_number: crypto::OptionalEncryptableSecretString,
    pub email: crypto::OptionalEncryptableEmail,
}

#[cfg(feature = "v1")]
#[derive(
    Debug,
    Clone,
    Default,
    Eq,
    PartialEq,
    serde::Deserialize,
    serde::Serialize,
    ToSchema,
    SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct PaymentsCaptureRequest {
    /// The unique identifier for the payment being captured. This is taken from the path parameter.
    #[serde(skip_deserializing)]
    pub payment_id: id_type::PaymentId,
    /// The unique identifier for the merchant. This is usually inferred from the API key.
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub merchant_id: Option<id_type::MerchantId>,
    /// The amount to capture, in the lowest denomination of the currency. If omitted, the entire `amount_capturable` of the payment will be captured. Must be less than or equal to the current `amount_capturable`.
    #[schema(value_type = Option<i64>, example = 6540)]
    #[smithy(value_type = "Option<i64>")]
    pub amount_to_capture: Option<MinorUnit>,
    /// Decider to refund the uncaptured amount. (Currently not fully supported or behavior may vary by connector).
    #[smithy(value_type = "Option<bool>")]
    pub refund_uncaptured_amount: Option<bool>,
    /// A dynamic suffix that appears on your customer's credit card statement. This is concatenated with the (shortened) descriptor prefix set on your account to form the complete statement descriptor. The combined length should not exceed connector-specific limits (typically 22 characters). Use `billing_descriptor` instead.
    #[schema(deprecated)]
    #[smithy(value_type = "Option<String>")]
    pub statement_descriptor_suffix: Option<String>,
    /// An optional prefix for the statement descriptor that appears on your customer's credit card statement. This can override the default prefix set on your merchant account. The combined length of prefix and suffix should not exceed connector-specific limits (typically 22 characters).
    #[smithy(value_type = "Option<String>")]
    pub statement_descriptor_prefix: Option<String>,
    /// Merchant connector details used to make payments.
    #[schema(value_type = Option<MerchantConnectorDetailsWrap>, deprecated)]
    #[smithy(value_type = "Option<MerchantConnectorDetailsWrap>")]
    pub merchant_connector_details: Option<admin::MerchantConnectorDetailsWrap>,
    /// If true, returns stringified connector raw response body
    pub all_keys_required: Option<bool>,
    /// Collects payment method data to be passed through to the Connector
    #[smithy(value_type = "Option<PaymentMethodData>")]
    pub payment_method_data: Option<PaymentMethodData>,
    /// Feature metadata persisted for this operation.
    #[cfg_attr(feature = "v1", smithy(value_type = "Option<CaptureFeatureMetadata>"))]
    pub feature_metadata: Option<CaptureFeatureMetadata>,
}

#[cfg(feature = "v2")]
#[derive(Debug, Clone, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema)]
pub struct PaymentsCaptureRequest {
    /// The Amount to be captured/ debited from the user's payment method. If not passed the full amount will be captured.
    #[schema(value_type = Option<i64>, example = 6540)]
    pub amount_to_capture: Option<MinorUnit>,
    /// If true, returns stringified connector raw response body
    pub return_raw_connector_response: Option<bool>,
    /// Feature metadata persisted for this operation.
    #[cfg_attr(feature = "v1", smithy(value_type = "Option<CaptureFeatureMetadata>"))]
    pub feature_metadata: Option<CaptureFeatureMetadata>,
}

#[cfg(feature = "v2")]
#[derive(Debug, Clone, serde::Serialize, ToSchema)]
pub struct PaymentsCaptureResponse {
    /// The unique identifier for the payment
    pub id: id_type::GlobalPaymentId,

    /// Status of the payment
    #[schema(value_type = IntentStatus, example = "succeeded")]
    pub status: common_enums::IntentStatus,

    /// Amount details related to the payment
    pub amount: PaymentAmountDetailsResponse,
}

#[cfg(feature = "v2")]
#[derive(Default, Debug, serde::Deserialize, serde::Serialize, Clone, ToSchema)]
pub struct PaymentsCancelRequest {
    /// The reason for the payment cancel
    #[schema(value_type = Option<String>)]
    pub cancellation_reason: Option<untrusted_input::UntrustedText>,
    /// If true, returns stringified connector raw response body
    pub return_raw_connector_response: Option<bool>,
}

#[cfg(feature = "v2")]
#[derive(Debug, Clone, serde::Serialize, ToSchema)]
pub struct PaymentsCancelResponse {
    /// The unique identifier for the payment
    pub id: id_type::GlobalPaymentId,

    /// Status of the payment
    #[schema(value_type = IntentStatus, example = "cancelled")]
    pub status: common_enums::IntentStatus,

    /// Cancellation reason for the payment cancellation
    #[schema(example = "Requested by merchant")]
    pub cancellation_reason: Option<String>,

    /// Amount details related to the payment
    pub amount: PaymentAmountDetailsResponse,

    /// The unique identifier for the customer associated with the payment
    pub customer_id: Option<id_type::GlobalCustomerId>,

    /// The connector used for the payment
    #[schema(example = "stripe")]
    pub connector: Option<api_enums::Connector>,

    #[schema(example = "2022-09-10T10:11:12Z")]
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub created: PrimitiveDateTime,

    /// The payment method type for this payment attempt
    #[schema(value_type = Option<PaymentMethod>, example = "wallet")]
    pub payment_method_type: Option<api_enums::PaymentMethod>,

    #[schema(value_type = Option<PaymentMethodType>, example = "apple_pay")]
    pub payment_method_subtype: Option<api_enums::PaymentMethodType>,

    /// List of payment attempts associated with payment intent
    pub attempts: Option<Vec<PaymentAttemptResponse>>,

    /// The url to which user must be redirected to after completion of the purchase
    #[schema(value_type = Option<String>)]
    pub return_url: Option<common_utils::types::Url>,

    /// Error details for the payment
    pub error: Option<ErrorDetails>,
}

#[derive(Default, Clone, Debug, Eq, PartialEq, serde::Serialize)]
pub struct UrlDetails {
    pub url: String,
    pub method: String,
}
#[derive(Default, Clone, Debug, Eq, PartialEq, serde::Serialize)]
pub struct AuthenticationForStartResponse {
    pub authentication: UrlDetails,
}
#[derive(Clone, Debug, PartialEq, serde::Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum NextActionType {
    RedirectToUrl,
    DisplayQrCode,
    InvokeSdkClient,
    TriggerApi,
    DisplayBankTransferInformation,
    DisplayWaitScreen,
    CollectOtp,
    RedirectInsidePopup,
    InvokeUpiIntentSdk,
    InvokeUpiQrFlow,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[serde(tag = "type", rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
/// The step your app needs to take next to complete the payment, such as redirecting the customer, showing a QR code or invoking an SDK. Present only when the payment needs further action.
pub enum NextActionData {
    /// Contains the url for redirection flow
    #[cfg(feature = "v1")]
    #[schema(title = "Redirect to URL")]
    RedirectToUrl {
        /// The URL to redirect the customer to.
        #[smithy(value_type = "String")]
        #[schema(value_type = String)]
        redirect_to_url: Secret<String>,
    },
    #[cfg(feature = "v1")]
    #[schema(title = "Redirect inside popup")]
    RedirectInsidePopup {
        /// The URL to open in a popup or iframe. Used when iframe redirection is enabled for the payment.
        #[smithy(value_type = "String")]
        #[schema(value_type = String)]
        popup_url: Secret<String>,
        /// The Hyperswitch URL the processor sends the customer back to when they finish in the popup.
        #[smithy(value_type = "String")]
        #[schema(value_type = String)]
        redirect_response_url: Secret<String>,
    },
    /// Contains the url for redirection flow
    #[cfg(feature = "v2")]
    #[schema(title = "Redirect to URL")]
    RedirectToUrl {
        #[schema(value_type = String, example = "https://example.com/redirect")]
        redirect_to_url: Url,
    },
    /// Informs the next steps for bank transfer and also contains the charges details (ex: amount received, amount charged etc)
    #[schema(title = "Display bank transfer information")]
    DisplayBankTransferInformation {
        #[smithy(value_type = "BankTransferNextStepsData")]
        bank_transfer_steps_and_charges_details: BankTransferNextStepsData,
    },
    /// Contains third party sdk session token response
    #[schema(title = "Third-party SDK session token")]
    ThirdPartySdkSessionToken {
        #[smithy(value_type = "Option<Object>")]
        session_token: Option<SessionToken>,
    },
    /// Contains url for Qr code image, this qr code has to be shown in sdk
    #[schema(title = "QR code information")]
    QrCodeInformation {
        #[schema(value_type = String)]
        #[smithy(value_type = "String")]
        /// Hyperswitch generated image data source url
        image_data_url: Option<Url>,
        /// When the QR code expires, as a Unix timestamp. The unit depends on the processor.
        #[smithy(value_type = "Option<i64>")]
        display_to_timestamp: Option<i64>,
        #[schema(value_type = String)]
        #[smithy(value_type = "String")]
        /// The url for Qr code given by the connector
        qr_code_url: Option<Url>,
        /// Text to show with the QR code.
        #[smithy(value_type = "Option<String>")]
        display_text: Option<String>,
        /// The border color to use for the QR code.
        #[smithy(value_type = "Option<String>")]
        border_color: Option<String>,
        /// The raw QR code data (EMV copy and paste) used for Brazilian payment methods like Pix
        #[smithy(value_type = "Option<String>")]
        #[schema(value_type = Option<String>)]
        raw_qr_data: Option<String>,
    },
    /// Contains url to fetch Qr code data
    #[schema(title = "Fetch QR code information")]
    FetchQrCodeInformation {
        /// The URL to fetch the QR code data from.
        #[schema(value_type = String)]
        #[smithy(value_type = "String")]
        qr_code_fetch_url: Url,
    },
    #[schema(title = "Invoke UPI intent SDK")]
    InvokeUpiIntentSdk {
        /// The UPI intent URI to open in the customer's UPI app.
        #[schema(value_type = String)]
        sdk_uri: Url,
        /// When to start showing this screen, as a Unix timestamp in nanoseconds.
        #[smithy(value_type = "i128")]
        display_from_timestamp: i128,
        /// When to stop showing this screen, as a Unix timestamp in nanoseconds.
        #[smithy(value_type = "Option<i128>")]
        display_to_timestamp: Option<i128>,
        #[smithy(value_type = "Option<PollConfig>")]
        poll_config: Option<PollConfig>,
    },
    #[schema(title = "Invoke UPI QR flow")]
    InvokeUpiQrFlow {
        /// The URL of the UPI QR code.
        #[schema(value_type = String)]
        qr_code_url: Url,
        /// When to start showing this screen, as a Unix timestamp in nanoseconds.
        #[smithy(value_type = "i128")]
        display_from_timestamp: i128,
        /// When to stop showing this screen, as a Unix timestamp in nanoseconds.
        #[smithy(value_type = "Option<i128>")]
        display_to_timestamp: Option<i128>,
        #[smithy(value_type = "Option<PollConfig>")]
        poll_config: Option<PollConfig>,
    },
    /// Contains the download url and the reference number for transaction
    #[schema(title = "Display voucher information")]
    DisplayVoucherInformation {
        /// The voucher's download URL and reference number.
        #[schema(value_type = String)]
        #[smithy(value_type = "VoucherNextStepData")]
        voucher_details: VoucherNextStepData,
    },
    /// Contains duration for displaying a wait screen, wait screen with timer is displayed by sdk
    #[schema(title = "Wait screen information")]
    WaitScreenInformation {
        /// When to start showing this screen, as a Unix timestamp in nanoseconds.
        #[smithy(value_type = "i128")]
        display_from_timestamp: i128,
        /// When to stop showing this screen, as a Unix timestamp in nanoseconds.
        #[smithy(value_type = "Option<i128>")]
        display_to_timestamp: Option<i128>,
        #[smithy(value_type = "Option<PollConfig>")]
        poll_config: Option<PollConfig>,
    },
    /// Contains the information regarding three_ds_method_data submission, three_ds authentication, and authorization flows
    #[schema(title = "3DS invoke")]
    ThreeDsInvoke {
        #[schema(value_type = PaymentsThreeDsData)]
        #[smithy(value_type = "ThreeDsData")]
        three_ds_data: ThreeDsData,
    },
    #[schema(title = "Invoke SDK client")]
    InvokeSdkClient {
        #[smithy(value_type = "SdkNextActionData")]
        next_action_data: SdkNextActionData,
    },
    /// Contains consent to collect otp for mobile payment
    #[schema(title = "Collect OTP")]
    CollectOtp {
        #[smithy(value_type = "MobilePaymentConsent")]
        consent_data_required: MobilePaymentConsent,
    },
    /// Contains data required to invoke hidden iframe
    #[schema(title = "Invoke hidden iframe")]
    InvokeHiddenIframe {
        #[smithy(value_type = "IframeData")]
        iframe_data: IframeData,
    },
    /// The data required to trigger the DDC (Device Data Collection) flow by rendering the provided URL in a hidden iframe.
    #[schema(title = "Invoke DDC")]
    InvokeDdc {
        #[smithy(value_type = "DDCData")]
        ddc_data: DDCData,
    },
}

#[derive(
    Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[serde(tag = "method_key")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
/// The data needed to run the 3DS method in a hidden iframe.
pub enum IframeData {
    #[serde(rename = "threeDSMethodData")]
    #[smithy(nested_value_type)]
    ThreedsInvokeAndCompleteAutorize {
        /// The issuer's 3DS method URL, to load in a hidden iframe before authentication.
        #[smithy(value_type = "String")]
        three_ds_method_url: String,
        /// Whether ThreeDS method data submission is required
        #[smithy(value_type = "bool")]
        three_ds_method_data_submission: bool,
        /// The data to submit to the 3DS method URL.
        #[smithy(value_type = "Option<String>")]
        three_ds_method_data: Option<String>,
        /// The 3DS directory server ID.
        #[smithy(value_type = "String")]
        directory_server_id: String,
        /// The 3DS protocol version, for example `2.2.0`.
        #[smithy(value_type = "Option<String>")]
        message_version: Option<String>,
    },
}

#[derive(
    Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
/// The URL to load in a hidden iframe for device data collection (DDC), and how long to wait.
pub struct DDCData {
    /// The URL to load in a hidden iframe.
    #[schema(value_type = String)]
    pub iframe_url: Url,
    /// How long to wait for device data collection, in milliseconds.
    pub timeout_ms: Option<i32>,
}

#[derive(
    Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
#[schema(as = PaymentsThreeDsData)]
/// The URLs and details your app needs to run 3DS authentication and then complete authorization.
pub struct ThreeDsData {
    /// ThreeDS authentication url - to initiate authentication
    #[smithy(value_type = "String")]
    #[schema(value_type = String)]
    pub three_ds_authentication_url: Secret<String>,
    /// ThreeDS authorize url - to complete the payment authorization after authentication
    #[smithy(value_type = "String")]
    #[schema(value_type = String)]
    pub three_ds_authorize_url: Secret<String>,
    /// ThreeDS method details
    #[smithy(value_type = "ThreeDsMethodData")]
    pub three_ds_method_details: ThreeDsMethodData,
    /// Poll config for a connector
    #[smithy(value_type = "PollConfigResponse")]
    pub poll_config: PollConfigResponse,
    /// The 3DS protocol version used, for example `2.2.0`.
    #[smithy(value_type = "Option<String>")]
    pub message_version: Option<String>,
    /// The 3DS directory server ID.
    #[smithy(value_type = "Option<String>")]
    pub directory_server_id: Option<String>,
    /// The card network for the card
    #[schema(value_type = Option<CardNetwork>, example = "Visa")]
    #[smithy(value_type = "Option<CardNetwork>")]
    pub card_network: Option<api_enums::CardNetwork>,
    /// The preferred 3DS connector.
    #[smithy(value_type = "Option<String>")]
    pub three_ds_connector: Option<String>,
}

/// How to run the 3DS method step.
#[derive(
    Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[serde(untagged)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum ThreeDsMethodData {
    AcsThreeDsMethodData {
        /// Whether ThreeDS method data submission is required
        #[smithy(value_type = "bool")]
        three_ds_method_data_submission: bool,
        /// The data to submit to the 3DS method URL.
        #[smithy(value_type = "Option<String>")]
        three_ds_method_data: Option<String>,
        /// The issuer's 3DS method URL, to load in a hidden iframe before authentication.
        #[smithy(value_type = "Option<String>")]
        three_ds_method_url: Option<String>,
        /// Three DS Method Key
        #[smithy(value_type = "Option<ThreeDsMethodKey>")]
        three_ds_method_key: Option<ThreeDsMethodKey>,
        /// Indicates whether to wait for Post message after 3DS method data submission
        #[smithy(value_type = "bool")]
        consume_post_message_for_three_ds_method_completion: bool,
    },
}

/// The form field name to send the 3DS method data under: `threeDSMethodData` or `JWT`.
#[derive(
    Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum ThreeDsMethodKey {
    #[serde(rename = "threeDSMethodData")]
    ThreeDsMethodData,
    #[serde(rename = "JWT")]
    JWT,
}

/// How to poll for the payment status.
#[derive(
    Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct PollConfigResponse {
    /// The ID to check the authentication status with, using `GET /poll/status/{poll_id}`.
    #[smithy(value_type = "String")]
    pub poll_id: String,
    /// How long to wait between status checks, in seconds.
    #[smithy(value_type = "i8")]
    pub delay_in_secs: i8,
    /// The frequency of the poll.
    #[smithy(value_type = "i8")]
    pub frequency: i8,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
#[serde(untagged)]
// the enum order shouldn't be changed as this is being used during serialization and deserialization
pub enum QrCodeInformation {
    QrCodeUrl {
        image_data_url: Url,
        qr_code_url: Option<Url>,
        display_to_timestamp: Option<i64>,
        expiry_type: Option<common_enums::enums::ExpiryType>,
        raw_qr_data: Option<String>,
    },
    QrDataUrl {
        image_data_url: Url,
        display_to_timestamp: Option<i64>,
    },
    QrCodeImageUrl {
        qr_code_url: Url,
        display_to_timestamp: Option<i64>,
    },
    QrColorDataUrl {
        color_image_data_url: Url,
        display_to_timestamp: Option<i64>,
        display_text: Option<String>,
        border_color: Option<String>,
    },
}

#[derive(
    Clone, Debug, serde::Serialize, serde::Deserialize, Eq, PartialEq, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
/// The call the SDK should make next, and the related order ID.
pub struct SdkNextActionData {
    #[smithy(value_type = "NextActionCall")]
    pub next_action: NextActionCall,
    /// The order ID for the next call.
    #[smithy(value_type = "Option<String>")]
    pub order_id: Option<String>,
}

#[derive(
    Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct FetchQrCodeInformation {
    #[smithy(value_type = "String")]
    pub qr_code_fetch_url: Url,
}

#[derive(
    Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
/// Instructions for completing the bank transfer, and the receiver's account details.
pub struct BankTransferNextStepsData {
    /// The instructions for performing a bank transfer
    #[serde(flatten)]
    #[smithy(value_type = "BankTransferInstructions")]
    pub bank_transfer_instructions: BankTransferInstructions,
    /// The details received by the receiver
    #[smithy(value_type = "Option<ReceiverDetails>")]
    pub receiver: Option<ReceiverDetails>,
}

#[derive(
    Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct VoucherNextStepData {
    /// Voucher entry date
    #[smithy(value_type = "Option<String>")]
    pub entry_date: Option<String>,
    /// Voucher expiry date and time
    #[smithy(value_type = "Option<i64>")]
    pub expires_at: Option<i64>,
    /// Voucher expiry date and time
    #[smithy(value_type = "Option<String>")]
    pub expiry_date: Option<PrimitiveDateTime>,
    /// Reference number required for the transaction
    #[smithy(value_type = "String")]
    pub reference: String,
    /// Url to download the payment instruction
    #[smithy(value_type = "Option<String>")]
    pub download_url: Option<Url>,
    /// Url to payment instruction page
    #[smithy(value_type = "Option<String>")]
    pub instructions_url: Option<Url>,
    /// Human-readable numeric version of the barcode.
    #[smithy(value_type = "Option<String>")]
    pub digitable_line: Option<Secret<String>>,
    /// Machine-readable numeric code used to generate the barcode representation.
    #[smithy(value_type = "Option<String>")]
    pub barcode: Option<Secret<String>>,
    /// The url for Pix Qr code given by the connector associated with the voucher
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub qr_code_url: Option<Url>,
    /// The raw QR code data (EMV copy and paste) used for Brazilian payment methods like Pix
    #[smithy(value_type = "Option<String>")]
    #[schema(value_type = Option<String>)]
    pub raw_qr_data: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema)]
pub struct MobilePaymentNextStepData {
    /// is consent details required to be shown by sdk
    pub consent_data_required: MobilePaymentConsent,
}

#[derive(
    Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
/// Whether the customer's consent is needed before collecting the OTP.
pub enum MobilePaymentConsent {
    ConsentRequired,
    ConsentNotRequired,
    ConsentOptional,
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct QrCodeNextStepsInstruction {
    pub image_data_url: Url,
    pub display_to_timestamp: Option<i64>,
    pub qr_code_url: Option<Url>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct WaitScreenInstructions {
    pub display_from_timestamp: i128,
    pub display_to_timestamp: Option<i128>,
    pub poll_config: Option<PollConfig>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct SdkUpiUriInformation {
    pub sdk_uri: String,
}

impl NextActionData {
    pub fn from_upi_intent(sdk_uri: Url, wait_info: WaitScreenInstructions) -> Self {
        Self::InvokeUpiIntentSdk {
            sdk_uri,
            display_from_timestamp: wait_info.display_from_timestamp,
            display_to_timestamp: wait_info.display_to_timestamp,
            poll_config: wait_info.poll_config,
        }
    }

    pub fn from_upi_qr(qr_code_url: Url, wait_info: WaitScreenInstructions) -> Self {
        Self::InvokeUpiQrFlow {
            qr_code_url,
            display_from_timestamp: wait_info.display_from_timestamp,
            display_to_timestamp: wait_info.display_to_timestamp,
            poll_config: wait_info.poll_config,
        }
    }

    pub fn from_wait_screen(wait_info: WaitScreenInstructions) -> Self {
        Self::WaitScreenInformation {
            display_from_timestamp: wait_info.display_from_timestamp,
            display_to_timestamp: wait_info.display_to_timestamp,
            poll_config: wait_info.poll_config,
        }
    }
}

#[derive(
    Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
/// How to poll for the payment status: wait `delay_in_secs` seconds between checks, and check up to `frequency` times.
pub struct PollConfig {
    /// How long to wait between status checks, in seconds.
    #[smithy(value_type = "u16")]
    pub delay_in_secs: u16,
    /// The frequency of the poll.
    #[smithy(value_type = "u64")]
    pub frequency: u64,
}

#[derive(
    Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum BankTransferInstructions {
    /// The instructions for Doku bank transactions
    #[smithy(value_type = "DokuBankTransferInstructions")]
    #[schema(title = "DOKU bank transfer instructions")]
    DokuBankTransferInstructions(Box<DokuBankTransferInstructions>),
    /// The credit transfer for ACH transactions
    #[smithy(value_type = "AchTransfer")]
    #[schema(title = "ACH credit transfer")]
    AchCreditTransfer(Box<AchTransfer>),
    /// The instructions for SEPA bank transactions
    #[smithy(value_type = "SepaBankTransferInstructions")]
    #[schema(title = "SEPA bank instructions")]
    SepaBankInstructions(Box<SepaBankTransferInstructions>),
    /// The instructions for BACS bank transactions
    #[smithy(value_type = "BacsBankTransferInstructions")]
    #[schema(title = "Bacs bank instructions")]
    BacsBankInstructions(Box<BacsBankTransferInstructions>),
    /// The instructions for Multibanco bank transactions
    #[smithy(value_type = "MultibancoTransferInstructions")]
    #[schema(title = "Multibanco")]
    Multibanco(Box<MultibancoTransferInstructions>),
}

/// The bank account details the customer sends the SEPA transfer to.
#[derive(
    Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct SepaBankTransferInstructions {
    /// The name on the account to send the transfer to.
    #[schema(value_type = String, example = "Jane Doe")]
    #[smithy(value_type = "String")]
    pub account_holder_name: Secret<String>,
    /// The BIC of the receiving bank.
    #[schema(value_type = String, example = "9123456789")]
    #[smithy(value_type = "String")]
    pub bic: Secret<String>,
    /// The country of the receiving bank.
    #[smithy(value_type = "String")]
    pub country: String,
    /// The IBAN to send the transfer to.
    #[schema(value_type = String, example = "123456789")]
    #[smithy(value_type = "String")]
    pub iban: Secret<String>,
    /// The reference the customer includes with the transfer.
    #[schema(value_type = String, example = "U2PVVSEV4V9Y")]
    #[smithy(value_type = "String")]
    pub reference: Secret<String>,
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct PaymentsConnectorThreeDsInvokeData {
    pub directory_server_id: String,
    pub three_ds_method_url: String,
    pub three_ds_method_data: String,
    pub message_version: Option<String>,
    pub three_ds_method_data_submission: bool,
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct PaymentConnectorInvokeDDCMetadata {
    pub iframe_url: String,
    pub timeout_ms: Option<i32>,
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct PaymentConnectorInvokeDDCData {
    pub iframe_url: Url,
    pub timeout_ms: Option<i32>,
}

/// The UK bank account details the customer sends the Bacs transfer to.
#[derive(
    Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct BacsBankTransferInstructions {
    /// The name on the account to send the transfer to.
    #[schema(value_type = String, example = "Jane Doe")]
    #[smithy(value_type = "String")]
    pub account_holder_name: Secret<String>,
    /// The account number to send the transfer to.
    #[schema(value_type = String, example = "10244123908")]
    #[smithy(value_type = "String")]
    pub account_number: Secret<String>,
    /// The sort code of the receiving bank.
    #[schema(value_type = String, example = "012")]
    #[smithy(value_type = "String")]
    pub sort_code: Secret<String>,
}

/// The reference and entity the customer uses to pay by Multibanco.
#[derive(
    Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct MultibancoTransferInstructions {
    /// The payment reference the customer enters.
    #[schema(value_type = String, example = "122385736258")]
    #[smithy(value_type = "String")]
    pub reference: Secret<String>,
    /// The entity number the customer enters.
    #[schema(value_type = String, example = "12345")]
    #[smithy(value_type = "String")]
    pub entity: String,
}

/// Instructions for completing a DOKU bank transfer.
#[derive(
    Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct DokuBankTransferInstructions {
    /// When the transfer instructions expire, as a Unix timestamp in milliseconds.
    #[schema(value_type = String, example = "1707091200000")]
    #[smithy(value_type = "String")]
    pub expires_at: Option<i64>,
    /// The reference the customer includes with the transfer.
    #[schema(value_type = String, example = "122385736258")]
    #[smithy(value_type = "String")]
    pub reference: Secret<String>,
    /// A page with the transfer instructions.
    #[schema(value_type = String)]
    #[smithy(value_type = "String")]
    pub instructions_url: Option<Url>,
}

/// The bank account details the customer sends the ACH transfer to.
#[derive(
    Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct AchTransfer {
    /// The account number to send the transfer to.
    #[schema(value_type = String, example = "122385736258")]
    #[smithy(value_type = "String")]
    pub account_number: Secret<String>,
    /// The name of the receiving bank.
    #[smithy(value_type = "String")]
    pub bank_name: String,
    /// The routing number of the receiving bank.
    #[schema(value_type = String, example = "012")]
    #[smithy(value_type = "String")]
    pub routing_number: Secret<String>,
    /// The SWIFT code of the receiving bank.
    #[schema(value_type = String, example = "234")]
    #[smithy(value_type = "String")]
    pub swift_code: Secret<String>,
}

/// The amounts received, charged and still due for the bank transfer.
#[derive(
    Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct ReceiverDetails {
    /// The amount received by receiver
    #[smithy(value_type = "i64")]
    amount_received: i64,
    /// The amount charged through ACH.
    #[smithy(value_type = "Option<i64>")]
    amount_charged: Option<i64>,
    /// The amount remaining to be sent via ACH
    #[smithy(value_type = "Option<i64>")]
    amount_remaining: Option<i64>,
}

#[cfg(feature = "v1")]
#[derive(
    Clone,
    Debug,
    PartialEq,
    serde::Serialize,
    ToSchema,
    router_derive::PolymorphicSchema,
    SmithyModel,
)]
#[generate_schemas(PaymentsCreateResponseOpenApi)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct PaymentsResponse {
    /// Unique identifier for the payment. This ensures idempotency for multiple payments
    /// that have been done by a single merchant.
    #[schema(
        min_length = 30,
        max_length = 30,
        example = "pay_mbabizu24mvu3mela5njyhpit4",
        value_type = String,
    )]
    #[smithy(value_type = "String")]
    pub payment_id: id_type::PaymentId,

    /// This is an identifier for the merchant account. This is inferred from the API key
    /// provided during the request
    #[schema(max_length = 255, example = "merchant_1668273825", value_type = String)]
    #[smithy(value_type = "String")]
    pub merchant_id: id_type::MerchantId,

    #[schema(value_type = IntentStatus, example = "failed", default = "requires_confirmation")]
    #[smithy(value_type = "IntentStatus")]
    pub status: api_enums::IntentStatus,

    /// The payment amount. Amount for the payment in lowest denomination of the currency. (i.e) in cents for USD denomination, in paisa for INR denomination etc.,
    #[schema(value_type = i64, example = 6540)]
    #[smithy(value_type = "i64")]
    pub amount: MinorUnit,

    /// The payment net amount. net_amount = amount + surcharge_details.surcharge_amount + surcharge_details.tax_amount + shipping_cost + order_tax_amount,
    /// If no surcharge_details, shipping_cost, order_tax_amount, net_amount = amount
    #[schema(value_type = i64, example = 6540)]
    #[smithy(value_type = "i64")]
    pub net_amount: MinorUnit,

    /// The shipping cost for the payment.
    #[schema(value_type = Option<i64>, example = 6540)]
    #[smithy(value_type = "Option<i64>")]
    pub shipping_cost: Option<MinorUnit>,

    /// The amount (in minor units) that can still be captured for this payment. This is relevant when `capture_method` is `manual`. Once fully captured, or if `capture_method` is `automatic` and payment succeeded, this will be 0.
    #[schema(value_type = i64, minimum = 100, example = 6540)]
    #[smithy(value_type = "i64")]
    pub amount_capturable: MinorUnit,

    /// The total amount (in minor units) that has been captured for this payment. For `fauxpay` sandbox connector, this might reflect the authorized amount if `status` is `succeeded` even if `capture_method` was `manual`.
    #[schema(value_type = Option<i64>, example = 6540)]
    #[smithy(value_type = "Option<i64>")]
    pub amount_received: Option<MinorUnit>,

    /// The identifier for the processor merchant account. In platform-connected setups,
    /// this is the connected merchant ID. For standard merchants, this is same as merchant_id.
    #[schema(max_length = 255, example = "merchant_1689512302", value_type = String)]
    #[smithy(value_type = "String")]
    pub processor_merchant_id: id_type::MerchantId,

    /// Indicates who initiated the payment in platform-connected setups.
    /// - Some(Platform): Platform merchant initiated payment on behalf of connected merchant
    /// - Some(Connected): Connected merchant initiated payment directly in a platform setup
    /// - None: Standard merchant flow, JWT/Admin initiator, or insufficient information
    #[schema(value_type = Option<Initiator>, example = "platform")]
    #[smithy(value_type = "Option<Initiator>")]
    pub initiator: Option<platform::Initiator>,

    /// Token containing encoded information for sdk authorization.
    #[schema(value_type = Option<String>, example = "cHJvZmlsZV9pZD1wcm9mXzEyMyxwdWJsaXNoYWJsZV9rZXk9cGtfbGl2ZV8xMjM=")]
    #[smithy(value_type = "Option<String>")]
    pub sdk_authorization: Option<String>,

    /// The combined payment-method list, returned only for `X-Integration-Type: server`.
    #[cfg(feature = "errors")]
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<PaymentMethodListResult>)]
    #[smithy(value_type = "Option<Object>")]
    pub payment_method_list: Option<payment_methods::PaymentMethodListResult>,

    /// Wallet session tokens for this payment, returned only for `X-Integration-Type: server`.
    #[cfg(feature = "errors")]
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<SessionTokensResult>)]
    #[smithy(value_type = "Option<Object>")]
    pub session_tokens: Option<SessionTokensResult>,

    /// The name of the payment connector (e.g., 'stripe', 'adyen') that processed or is processing this payment.
    #[schema(example = "stripe")]
    #[smithy(value_type = "Option<String>")]
    pub connector: Option<String>,

    /// The current state metadata of the payment intent, providing additional context about its status.
    #[schema(value_type = Option<PaymentIntentStateMetadata>)]
    pub state_metadata: Option<common_types::payments::PaymentIntentStateMetadata>,

    /// A secret token unique to this payment intent. It is primarily used by client-side applications (e.g., Hyperswitch SDKs) to authenticate actions like confirming the payment or handling next actions. This secret should be handled carefully and not exposed publicly beyond its intended client-side use.
    #[schema(value_type = Option<String>, example = "pay_U42c409qyHwOkWo3vK60_secret_el9ksDkiB8hi6j9N78yo")]
    #[smithy(value_type = "Option<String>")]
    pub client_secret: Option<Secret<String>>,

    /// Timestamp indicating when this payment intent was created, in ISO 8601 format.
    #[schema(example = "2022-09-10T10:11:12Z")]
    #[serde(with = "common_utils::custom_serde::iso8601::option")]
    #[smithy(value_type = "Option<String>")]
    pub created: Option<PrimitiveDateTime>,

    /// Timestamp indicating when this payment intent was last modified, in ISO 8601 format.
    #[schema(example = "2022-09-10T10:11:12Z")]
    #[serde(with = "common_utils::custom_serde::iso8601::option")]
    #[smithy(value_type = "Option<String>")]
    pub modified_at: Option<PrimitiveDateTime>,

    /// A unique identifier for a customer provided by the connector.
    #[schema(value_type = Option<String>, example = "cus_Rnm2pDKGyQi506")]
    #[smithy(value_type = "Option<String>")]
    pub connector_customer_id: Option<String>,

    /// Three-letter ISO currency code (e.g., USD, EUR) for the payment amount.
    #[schema(value_type = Currency, example = "USD")]
    #[smithy(value_type = "Currency")]
    pub currency: String,

    /// The ID of the customer this payment belongs to. Use `customer.id` instead.
    #[schema(
        max_length = 64,
        min_length = 1,
        example = "cus_y3oqhf46pyzuxjbcn2giaqnb44",
        deprecated,
        value_type = Option<String>,
    )]
    #[smithy(value_type = "Option<String>")]
    pub customer_id: Option<id_type::CustomerId>,

    #[smithy(value_type = "Option<CustomerDetailsResponse>")]
    pub customer: Option<CustomerDetailsResponse>,

    /// An arbitrary string providing a description for the payment, often useful for display or internal record-keeping.
    #[schema(example = "It's my first payment request")]
    #[smithy(value_type = "Option<String>")]
    pub description: Option<String>,

    /// An array of refund objects associated with this payment. Empty or null if no refunds have been processed.
    #[schema(value_type = Option<Vec<RefundResponse>>)]
    #[smithy(value_type = "Option<Vec<RefundResponse>>")]
    pub refunds: Option<Vec<refunds::RefundResponse>>,

    /// List of disputes that happened on this intent
    #[schema(value_type = Option<Vec<DisputeResponsePaymentsRetrieve>>)]
    #[smithy(value_type = "Option<Vec<DisputeResponsePaymentsRetrieve>>")]
    pub disputes: Option<Vec<disputes::DisputeResponsePaymentsRetrieve>>,

    /// List of attempts that happened on this intent
    #[schema(value_type = Option<Vec<PaymentAttemptResponse>>)]
    #[serde(skip_serializing_if = "Option::is_none")]
    #[smithy(value_type = "Option<Vec<PaymentAttemptResponse>>")]
    pub attempts: Option<Vec<PaymentAttemptResponse>>,

    /// List of captures done on latest attempt
    #[schema(value_type = Option<Vec<CaptureResponse>>)]
    #[serde(skip_serializing_if = "Option::is_none")]
    #[smithy(value_type = "Option<Vec<CaptureResponse>>")]
    pub captures: Option<Vec<CaptureResponse>>,

    /// A unique identifier to link the payment to a mandate. Can be used instead of `payment_method_data` when setting up recurring payments.
    #[schema(max_length = 255, example = "mandate_iwer89rnjef349dni3", deprecated)]
    #[smithy(value_type = "Option<String>")]
    pub mandate_id: Option<String>,

    /// Provided mandate information for creating a mandate
    #[schema(deprecated)]
    #[smithy(value_type = "Option<MandateData>")]
    pub mandate_data: Option<MandateData>,

    /// Evidence of the customer's acceptance that was captured when the payment was confirmed, returned as stored on the payment attempt.
    #[schema(value_type = Option<CustomerAcceptance>)]
    #[smithy(value_type = "Option<CustomerAcceptance>")]
    pub customer_acceptance: Option<pii::SecretSerdeValue>,

    /// Indicates that you intend to make future payments with this Payment’s payment method. Providing this parameter will attach the payment method to the Customer, if present, after the Payment is confirmed and any required actions from the user are complete.
    #[schema(value_type = Option<FutureUsage>, example = "off_session")]
    #[smithy(value_type = "Option<FutureUsage>")]
    pub setup_future_usage: Option<api_enums::FutureUsage>,

    /// Set to true to indicate that the customer is not in your checkout flow during this payment, and therefore is unable to authenticate. This parameter is intended for scenarios where you collect card details and charge them later. This parameter can only be used with confirm=true.
    #[schema(example = true)]
    #[smithy(value_type = "Option<bool>")]
    pub off_session: Option<bool>,

    /// A timestamp (ISO 8601 code) that determines when the payment should be captured.
    /// Providing this field will automatically set `capture` to true
    #[schema(example = "2022-09-10T10:11:12Z")]
    #[serde(with = "common_utils::custom_serde::iso8601::option")]
    #[remove_in(PaymentsCreateResponseOpenApi)]
    #[smithy(value_type = "Option<String>")]
    pub capture_on: Option<PrimitiveDateTime>,

    /// This is the instruction for capture/ debit the money from the users' card. On the other hand authorization refers to blocking the amount on the users' payment method.
    #[schema(value_type = Option<CaptureMethod>, example = "automatic")]
    #[smithy(value_type = "Option<CaptureMethod>")]
    pub capture_method: Option<api_enums::CaptureMethod>,

    /// The capture method the payment was sent to the connector with. Same as `capture_method`,
    /// except when the profile's `auto_fallback_capture_method` is enabled and the connector did
    /// not support the requested `capture_method`, in which case it is `automatic`. `null` until
    /// the payment has been confirmed with a connector.
    #[schema(value_type = Option<CaptureMethod>, example = "automatic")]
    #[smithy(value_type = "Option<CaptureMethod>")]
    pub capture_method_applied: Option<api_enums::CaptureMethod>,

    /// The payment method that is to be used
    #[schema(value_type = PaymentMethod, example = "bank_transfer")]
    #[smithy(value_type = "Option<PaymentMethod>")]
    pub payment_method: Option<api_enums::PaymentMethod>,

    /// The payment method information provided for making a payment
    #[schema(value_type = Option<PaymentMethodDataResponseWithBilling>, example = "bank_transfer")]
    #[serde(serialize_with = "serialize_payment_method_data_response")]
    #[smithy(value_type = "Option<PaymentMethodDataResponseWithBilling>")]
    pub payment_method_data: Option<PaymentMethodDataResponseWithBilling>,

    /// Provide a reference to a stored payment method
    #[schema(example = "187282ab-40ef-47a9-9206-5099ba31e432")]
    #[smithy(value_type = "Option<String>")]
    pub payment_token: Option<String>,

    /// The shipping address for the payment
    #[smithy(value_type = "Option<Address>")]
    pub shipping: Option<Address>,

    /// The billing address for the payment
    #[smithy(value_type = "Option<Address>")]
    pub billing: Option<Address>,

    /// Information about the product , quantity and amount for connectors. (e.g. Klarna)
    #[schema(value_type = Option<Vec<OrderDetailsWithAmount>>, example = r#"[{
        "product_name": "gillete creme",
        "quantity": 15,
        "amount" : 900
    }]"#)]
    #[smithy(value_type = "Option<Vec<OrderDetailsWithAmount>>")]
    pub order_details: Option<Vec<pii::SecretSerdeValue>>,

    /// The customer's email address. Use `customer.email` instead.
    #[schema(max_length = 255, value_type = Option<String>, example = "johntest@test.com", deprecated)]
    #[smithy(value_type = "Option<String>")]
    pub email: Option<Email>,

    /// The customer's name. Use `customer.name` instead.
    #[schema(value_type = Option<String>, max_length = 255, example = "John Test", deprecated)]
    #[smithy(value_type = "Option<String>")]
    pub name: Option<Secret<String>>,

    /// The customer's phone number. Use `customer.phone` instead.
    #[schema(value_type = Option<String>, max_length = 255, example = "9123456789", deprecated)]
    #[smithy(value_type = "Option<String>")]
    pub phone: Option<Secret<String>>,

    /// The URL to redirect after the completion of the operation
    #[schema(example = "https://hyperswitch.io")]
    #[smithy(value_type = "Option<String>")]
    pub return_url: Option<String>,

    /// The transaction authentication can be set to undergo payer authentication. By default, the authentication will be marked as NO_THREE_DS, as the 3DS method helps with more robust payer authentication
    #[schema(value_type = Option<AuthenticationType>, example = "no_three_ds", default = "three_ds")]
    #[smithy(value_type = "Option<AuthenticationType>")]
    pub authentication_type: Option<api_enums::AuthenticationType>,

    /// For non-card charges, you can use this value as the complete description that appears on your customers’ statements. Must contain at least one letter, maximum 22 characters. Use `billing_descriptor` instead.
    #[schema(max_length = 255, example = "Hyperswitch Router", deprecated)]
    #[smithy(value_type = "Option<String>")]
    pub statement_descriptor_name: Option<String>,

    /// Provides information about a card payment that customers see on their statements. Concatenated with the prefix (shortened descriptor) or statement descriptor that’s set on the account to form the complete statement descriptor. Maximum 255 characters for the concatenated descriptor. Use `billing_descriptor` instead.
    #[schema(max_length = 255, example = "Payment for shoes purchase", deprecated)]
    #[smithy(value_type = "Option<String>")]
    pub statement_descriptor_suffix: Option<String>,

    /// If the payment requires further action from the customer (e.g., 3DS authentication, redirect to a bank page), this object will contain the necessary information for the client to proceed. Null if no further action is needed from the customer at this stage.
    #[smithy(value_type = "Option<NextActionData>")]
    pub next_action: Option<NextActionData>,

    /// If the payment intent was cancelled, this field provides a textual reason for the cancellation (e.g., "requested_by_customer", "abandoned").
    #[smithy(value_type = "Option<String>")]
    pub cancellation_reason: Option<String>,

    /// The connector-specific error code from the last failed payment attempt associated with this payment intent.
    #[schema(example = "E0001")]
    #[smithy(value_type = "Option<String>")]
    pub error_code: Option<String>,

    /// A human-readable error message from the last failed payment attempt associated with this payment intent.
    #[schema(example = "Failed while verifying the card")]
    #[smithy(value_type = "Option<String>")]
    pub error_message: Option<String>,

    /// An error code that is the same across processors, if the processor returned an error.
    #[remove_in(PaymentsCreateResponseOpenApi)]
    #[smithy(value_type = "Option<String>")]
    pub unified_code: Option<String>,

    /// An error message that is the same across processors, if the processor returned an error.
    #[remove_in(PaymentsCreateResponseOpenApi)]
    #[smithy(value_type = "Option<String>")]
    pub unified_message: Option<String>,

    /// Complete error details containing unified, issuer, and connector-level error information.
    #[schema(value_type = Option<PaymentErrorDetails>)]
    #[smithy(value_type = "Option<PaymentErrorDetails>")]
    pub error_details: Option<PaymentErrorDetails>,

    /// Describes the type of payment flow experienced by the customer (e.g., 'redirect_to_url', 'invoke_sdk', 'display_qr_code').
    #[schema(value_type = Option<PaymentExperience>, example = "redirect_to_url")]
    #[smithy(value_type = "Option<PaymentExperience>")]
    pub payment_experience: Option<api_enums::PaymentExperience>,

    /// The specific payment method subtype used for this payment (e.g., 'credit_card', 'klarna', 'gpay'). This provides more granularity than the 'payment_method' field.
    #[schema(value_type = Option<PaymentMethodType>, example = "gpay")]
    #[smithy(value_type = "Option<PaymentMethodType>")]
    pub payment_method_type: Option<api_enums::PaymentMethodType>,

    /// A label identifying the specific merchant connector account (MCA) used for this payment. This often combines the connector name, business country, and a custom label (e.g., "stripe_US_primary").
    #[schema(example = "stripe_US_food")]
    #[smithy(value_type = "Option<String>")]
    pub connector_label: Option<String>,

    /// The two-letter ISO country code (for example US or GB) of the business unit or profile under which this payment was processed. Use `profile_id` instead.
    #[schema(value_type = Option<CountryAlpha2>, example = "US", deprecated)]
    #[smithy(value_type = "Option<CountryAlpha2>")]
    pub business_country: Option<api_enums::CountryAlpha2>,

    /// The label identifying the specific business unit or profile under which this payment was processed by the merchant. Use `profile_id` instead.
    #[schema(deprecated)]
    #[smithy(value_type = "Option<String>")]
    pub business_label: Option<String>,

    /// An optional sub-label for further categorization of the business unit or profile used for this payment. Use `profile_id` instead.
    #[schema(deprecated)]
    #[smithy(value_type = "Option<String>")]
    pub business_sub_label: Option<String>,

    /// Allowed Payment Method Types for a given PaymentIntent
    #[schema(value_type = Option<Vec<PaymentMethodType>>)]
    #[smithy(value_type = "Option<Vec<PaymentMethodType>>")]
    pub allowed_payment_method_types: Option<serde_json::Value>,

    /// If true the payment can be retried with same or different payment method which means the confirm call can be made again.
    #[smithy(value_type = "Option<bool>")]
    pub manual_retry_allowed: Option<bool>,

    /// A unique identifier for a payment provided by the connector
    #[schema(value_type = Option<String>, example = "993672945374576J")]
    #[smithy(value_type = "Option<String>")]
    pub connector_transaction_id: Option<String>,

    /// Frm message contains information about the frm response
    #[smithy(value_type = "Option<FrmMessage>")]
    pub frm_message: Option<FrmMessage>,

    /// Metadata is useful for storing additional, structured information on an object.
    #[schema(value_type = Option<Object>, example = r#"{ "udf1": "some-value", "udf2": "some-value" }"#)]
    #[smithy(value_type = "Option<Object>")]
    pub metadata: Option<serde_json::Value>,

    /// Additional data related to some connectors
    #[schema(value_type = Option<ConnectorMetadata>)]
    #[smithy(value_type = "Option<ConnectorMetadata>")]
    pub connector_metadata: Option<serde_json::Value>, // This is Value because it is fetched from DB and before putting in DB the type is validated

    /// Returns additional provider-specific metadata for certain connectors
    #[schema(value_type = Option<ConnectorMetadataResponse>)]
    #[smithy(value_type = "Option<ConnectorMetadataResponse>")]
    pub connector_response_metadata: Option<ConnectorMetadataResponse>,

    /// Additional data that might be required by hyperswitch, to enable some specific features.
    #[schema(value_type = Option<FeatureMetadata>)]
    #[smithy(value_type = "Option<FeatureMetadata>")]
    pub feature_metadata: Option<FeatureMetadata>,

    /// The processor's reference for the payment.
    #[schema(value_type = Option<String>, example = "993672945374576J")]
    #[smithy(value_type = "Option<String>")]
    pub reference_id: Option<String>,

    /// The request reference ID sent to the connector for the active payment attempt (for example, merchant `payment_id`, `attempt_id`, or a connector-compliant generated ID). Useful for reconciliation with the connector.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>, example = "pay_mbabizu24mvu3mela5njyhpit4")]
    #[smithy(value_type = "Option<String>")]
    pub connector_request_reference_id: Option<String>,

    /// Details for Payment link
    pub payment_link: Option<PaymentLinkResponse>,
    /// The business profile that is associated with this payment
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub profile_id: Option<id_type::ProfileId>,

    /// Details of surcharge applied on this payment
    #[smithy(value_type = "Option<PaymentSurchargeDetailsResponse>")]
    pub surcharge_details: Option<PaymentSurchargeDetailsResponse>,

    /// Applied Offer Engine offer details for this payment, if an offer was applied.
    #[schema(value_type = Option<AppliedOffer>)]
    pub applied_offer: Option<AppliedOffer>,

    /// Total number of attempts associated with this payment
    #[smithy(value_type = "i16")]
    pub attempt_count: i16,

    /// Denotes the action(approve or reject) taken by merchant in case of manual review. Manual review can occur when the transaction is marked as risky by the frm_processor, payment processor or when there is underpayment/over payment incase of crypto payment
    #[smithy(value_type = "Option<String>")]
    pub merchant_decision: Option<String>,

    /// Identifier of the connector ( merchant connector account ) which was chosen to make the payment
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub merchant_connector_id: Option<id_type::MerchantConnectorAccountId>,

    /// If true, incremental authorization can be performed on this payment, in case the funds authorized initially fall short.
    #[smithy(value_type = "Option<bool>")]
    pub incremental_authorization_allowed: Option<bool>,

    /// Total number of authorizations happened in an incremental_authorization payment
    #[smithy(value_type = "Option<i32>")]
    pub authorization_count: Option<i32>,

    /// List of incremental authorizations happened to the payment
    #[smithy(value_type = "Option<Vec<IncrementalAuthorizationResponse>>")]
    pub incremental_authorizations: Option<Vec<IncrementalAuthorizationResponse>>,

    /// Details of external authentication
    #[smithy(value_type = "Option<ExternalAuthenticationDetailsResponse>")]
    pub external_authentication_details: Option<ExternalAuthenticationDetailsResponse>,

    /// Flag indicating if external 3ds authentication is made or not
    #[smithy(value_type = "Option<bool>")]
    pub external_3ds_authentication_attempted: Option<bool>,

    /// Date Time for expiry of the payment
    #[schema(example = "2022-09-10T10:11:12Z")]
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    #[smithy(value_type = "Option<String>")]
    pub expires_on: Option<PrimitiveDateTime>,

    /// Payment Fingerprint, to identify a particular card.
    /// It is a 20 character long alphanumeric code.
    #[smithy(value_type = "Option<String>")]
    pub fingerprint: Option<String>,

    /// Identifies whether the payment fingerprint was generated from a funding PAN (FPAN)
    /// or a wallet device PAN (DPAN).
    #[smithy(value_type = "Option<FingerprintType>")]
    pub fingerprint_type: Option<FingerprintType>,

    #[schema(value_type = Option<BrowserInformation>)]
    /// The browser information used for this payment
    #[smithy(value_type = "Option<BrowserInformation>")]
    pub browser_info: Option<serde_json::Value>,

    /// How the payment was initiated: `ecommerce`, `mail_order` or `telephone_order`. Any other value is accepted as a custom channel name, for example `pos`.
    #[schema(value_type = Option<String>, example = "ecommerce")]
    #[smithy(value_type = "Option<PaymentChannel>")]
    pub payment_channel: Option<common_enums::PaymentChannel>,

    /// A unique identifier for the payment method used in this payment. If the payment method was saved or tokenized, this ID can be used to reference it for future transactions or recurring payments.
    /// Refer `payment_method_tokenization_details` for detailed view of payment method tokenization
    #[smithy(value_type = "Option<String>")]
    pub payment_method_id: Option<String>,

    /// The network transaction ID is a unique identifier for the transaction as recognized by the payment network (e.g., Visa, Mastercard), this ID can be used to reference it for future transactions or recurring payments.
    /// Refer `payment_method_tokenization_details` for detailed view of payment method tokenization
    #[smithy(value_type = "Option<String>")]
    pub network_transaction_id: Option<String>,

    /// Payment Account Reference (PAR) returned by the connector for the underlying card, used to link tokenized and non-tokenized transactions for the same card.
    #[schema(example = "V001428640638148739")]
    #[smithy(value_type = "Option<String>")]
    pub payment_account_reference: Option<String>,

    /// The Mastercard Transaction Link Identifier (TLID) for this payment. Returned on CITs that set up
    /// stored credentials. External-vault merchants should persist this and echo it back on subsequent
    /// MIT requests. Mandatory for Mastercard recurring/MIT (no static fallback).
    #[smithy(value_type = "Option<String>")]
    pub network_transaction_link_id: Option<String>,

    /// Payment Method Status, refers to the status of the payment method used for this payment.
    /// Refer `payment_method_tokenization_details` for detailed view of payment method tokenization
    #[schema(value_type = Option<PaymentMethodStatus>)]
    #[smithy(value_type = "Option<PaymentMethodStatus>")]
    pub payment_method_status: Option<common_enums::PaymentMethodStatus>,

    /// Date time at which payment was updated
    #[schema(example = "2022-09-10T10:11:12Z")]
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    #[smithy(value_type = "Option<String>")]
    pub updated: Option<PrimitiveDateTime>,

    /// Fee information to be charged on the payment being collected
    #[schema(value_type = Option<ConnectorChargeResponseData>)]
    #[smithy(value_type = "Option<ConnectorChargeResponseData>")]
    pub split_payments: Option<common_types::payments::ConnectorChargeResponseData>,

    /// FRM Metadata is useful for storing additional, structured information on an object related to FRM.
    #[schema(value_type = Option<Object>, example = r#"{ "fulfillment_method" : "deliver", "coverage_request" : "fraud" }"#)]
    #[smithy(value_type = "Option<Object>")]
    pub frm_metadata: Option<pii::SecretSerdeValue>,

    /// Whether extended authorization was applied to this payment.
    #[schema(value_type = Option<bool>)]
    #[smithy(value_type = "Option<bool>")]
    pub extended_authorization_applied: Option<ExtendedAuthorizationAppliedBool>,

    /// When extended authorization was last applied to this payment.
    #[schema(example = "2022-09-10T10:11:12Z")]
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    pub extended_authorization_last_applied_at: Option<PrimitiveDateTime>,

    /// Optional boolean value to extent authorization period of this payment
    ///
    /// capture method must be manual or manual_multiple
    #[schema(value_type = Option<bool>, default = false)]
    #[smithy(value_type = "Option<bool>")]
    pub request_extended_authorization: Option<RequestExtendedAuthorizationBool>,

    /// The latest date and time this payment can be captured.
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    #[smithy(value_type = "Option<String>")]
    pub capture_before: Option<PrimitiveDateTime>,

    /// Merchant's identifier for the payment/invoice. This will be sent to the connector
    /// if the connector provides support to accept multiple reference ids.
    /// In case the connector supports only one reference id, Hyperswitch's Payment ID will be sent as reference.
    #[schema(
        value_type = Option<String>,
        max_length = 255,
        example = "Custom_Order_id_123"
    )]
    #[smithy(value_type = "Option<String>")]
    pub merchant_order_reference_id: Option<String>,
    /// order tax amount calculated by tax connectors
    #[smithy(value_type = "Option<i64>")]
    pub order_tax_amount: Option<MinorUnit>,

    /// Connector Identifier for the payment method
    #[smithy(value_type = "Option<String>")]
    pub connector_mandate_id: Option<String>,

    /// Method through which card was discovered
    #[schema(value_type = Option<CardDiscovery>, example = "manual")]
    #[smithy(value_type = "Option<CardDiscovery>")]
    pub card_discovery: Option<enums::CardDiscovery>,

    /// Indicates if 3ds challenge is forced
    #[smithy(value_type = "Option<bool>")]
    pub force_3ds_challenge: Option<bool>,

    /// Indicates if 3ds challenge is triggered
    #[smithy(value_type = "Option<bool>")]
    pub force_3ds_challenge_trigger: Option<bool>,

    /// Error code received from the issuer in case of failed payments
    #[smithy(value_type = "Option<String>")]
    pub issuer_error_code: Option<String>,

    /// Error message received from the issuer in case of failed payments
    #[smithy(value_type = "Option<String>")]
    pub issuer_error_message: Option<String>,

    /// Indicates if the redirection has to open in the iframe
    #[smithy(value_type = "Option<bool>")]
    pub is_iframe_redirection_enabled: Option<bool>,

    /// Contains whole connector response
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub whole_connector_response: Option<Secret<String>>,

    /// Allow partial authorization for this payment
    #[schema(value_type = Option<bool>, default = false)]
    #[smithy(value_type = "Option<bool>")]
    pub enable_partial_authorization: Option<primitive_wrappers::EnablePartialAuthorizationBool>,

    /// Bool indicating if overcapture  must be requested for this payment
    #[schema(value_type = Option<bool>)]
    #[smithy(value_type = "Option<bool>")]
    pub enable_overcapture: Option<primitive_wrappers::EnableOvercaptureBool>,

    /// Boolean indicating whether overcapture is effectively enabled for this payment
    #[schema(value_type = Option<bool>)]
    #[smithy(value_type = "Option<bool>")]
    pub is_overcapture_enabled: Option<primitive_wrappers::OvercaptureEnabledBool>,

    /// Contains card network response details (e.g., Visa/Mastercard advice codes).
    #[schema(value_type = Option<NetworkDetails>)]
    #[smithy(value_type = "Option<NetworkDetails>")]
    pub network_details: Option<NetworkDetails>,

    /// Boolean flag indicating whether this payment method is stored and has been previously used for payments
    #[schema(value_type = Option<bool>, example = true)]
    #[smithy(value_type = "Option<bool>")]
    pub is_stored_credential: Option<bool>,

    /// Specifies the category of a Merchant Initiated Transaction (MIT). In the case of MIT, `mit_category` tells what kind of MIT is being processed. In the case of CIT, it tells the future intended MIT type.
    #[schema(value_type = Option<MitCategory>, example = "recurring")]
    #[smithy(value_type = "Option<MitCategory>")]
    pub mit_category: Option<api_enums::MitCategory>,

    /// Billing descriptor information for the payment
    #[schema(value_type = Option<BillingDescriptor>)]
    pub billing_descriptor: Option<common_types::payments::BillingDescriptor>,

    /// Indicates whether this payment is an account funded transaction, where funds are pulled
    /// from a card account to fund another account rather than to pay for goods or services.
    #[schema(value_type = Option<bool>, example = true)]
    pub is_account_funded_transaction: Option<bool>,

    /// Partially masked details of the party receiving the funds in an account funded transaction.
    #[schema(value_type = Option<MaskedRecipientDetails>)]
    pub recipient_details: Option<MaskedRecipientDetails>,

    /// Partially masked details of the party providing the funds in an account funded
    /// transaction. The sender's date of birth is never returned.
    #[schema(value_type = Option<SenderDetailsResponse>)]
    pub sender_details: Option<SenderDetailsResponse>,

    /// The tokenization preference for the payment method. This is used to control whether a PSP token is created or not.
    #[schema(value_type = Option<Tokenization>,example="skip_psp")]
    pub tokenization: Option<enums::Tokenization>,

    /// Information identifying partner and merchant details
    #[schema(value_type = Option<PartnerMerchantIdentifierDetails>)]
    pub partner_merchant_identifier_details:
        Option<common_types::payments::PartnerMerchantIdentifierDetails>,

    /// Tokenization details of the payment method data
    pub payment_method_tokenization_details: Option<PaymentMethodTokenizationDetails>,

    /// Installment payment options associated with this payment, grouped by payment method
    #[schema(value_type = Option<Vec<InstallmentOption>>)]
    pub installment_options: Option<Vec<common_types::payments::InstallmentOption>>,

    /// Installment selection confirmed by the customer for this payment
    #[schema(value_type = Option<InstallmentData>)]
    pub installment_data: Option<common_types::payments::InstallmentData>,

    /// A connector-specific identifier representing the stored payment instrument
    #[schema(
        value_type = Option<String>,
        max_length = 255
    )]
    #[smithy(value_type = "Option<String>")]
    pub sender_payment_instrument_id: Option<String>,

    /// Whether address verification was requested for this payment.
    #[schema(example = true)]
    #[smithy(value_type = "Option<bool>")]
    pub enable_avs_check: Option<bool>,
    /// Whether account name verification was requested for this payment.
    #[schema(example = true)]
    #[smithy(value_type = "Option<bool>")]
    pub enable_account_name_verification: Option<bool>,
}

#[cfg(feature = "v1")]
#[derive(Clone, Debug, PartialEq, serde::Serialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
/// Details of the saved payment method used for this payment: its status, whether it has processor or network tokens, and whether it can be used for merchant-initiated payments.
pub struct PaymentMethodTokenizationDetails {
    /// The unique identifier for the payment method
    pub payment_method_id: String,
    /// The status of the payment method
    #[schema(value_type = Option<PaymentMethodStatus>)]
    pub payment_method_status: enums::PaymentMethodStatus,
    /// This indicates whether there is at least one active PSP token available
    pub psp_tokenization: bool,
    /// This indicates whether a payment method is tokenized with card network
    pub network_tokenization: bool,
    /// This is the transaction id generated by the network
    pub network_transaction_id: Option<String>,
    /// The Mastercard Transaction Link Identifier (TLID) stored on the saved payment method.
    pub network_transaction_link_id: Option<String>,
    /// This indicates whether a payment method is eligible for performing a mit transaction
    pub is_eligible_for_mit_payment: bool,
}

#[cfg(feature = "v2")]
#[derive(Clone, Debug, serde::Serialize, ToSchema)]
pub struct PaymentsListResponseItem {
    /// Unique identifier for the payment
    #[schema(
        min_length = 32,
        max_length = 64,
        example = "0a_pay_01926c58bc6e77c09e809964e72af8c8",
        value_type = String,
    )]
    pub id: id_type::GlobalPaymentId,

    /// This is an identifier for the merchant account. This is inferred from the API key
    /// provided during the request
    #[schema(max_length = 255, example = "merchant_1668273825", value_type = String)]
    pub merchant_id: id_type::MerchantId,

    /// The business profile that is associated with this payment
    #[schema(value_type = String)]
    pub profile_id: id_type::ProfileId,

    /// The identifier for the customer
    #[schema(
        min_length = 32,
        max_length = 64,
        example = "0a_cus_01926c58bc6e77c09e809964e72af8c8",
        value_type = Option<String>
    )]
    pub customer_id: Option<id_type::GlobalCustomerId>,

    /// Identifier for Payment Method used for the payment
    #[schema(value_type = Option<String>)]
    pub payment_method_id: Option<id_type::GlobalPaymentMethodId>,

    /// Status of the payment
    #[schema(value_type = IntentStatus, example = "failed", default = "requires_confirmation")]
    pub status: api_enums::IntentStatus,

    /// Amount related information for this payment and attempt
    pub amount: PaymentAmountDetailsResponse,

    /// Time when the payment was created
    #[schema(example = "2022-09-10T10:11:12Z")]
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub created: PrimitiveDateTime,

    /// The payment method type for this payment attempt
    #[schema(value_type = Option<PaymentMethod>, example = "wallet")]
    pub payment_method_type: Option<api_enums::PaymentMethod>,

    #[schema(value_type = Option<PaymentMethodType>, example = "apple_pay")]
    pub payment_method_subtype: Option<api_enums::PaymentMethodType>,

    /// The connector used for the payment
    #[schema(value_type = Option<Connector>, example = "stripe")]
    pub connector: Option<String>,

    /// Identifier of the connector ( merchant connector account ) which was chosen to make the payment
    #[schema(value_type = Option<String>)]
    pub merchant_connector_id: Option<id_type::MerchantConnectorAccountId>,

    /// Details of the customer
    pub customer: Option<CustomerDetailsResponse>,

    /// The reference id for the order in the merchant's system. This value can be passed by the merchant.
    #[schema(value_type = Option<String>)]
    pub merchant_reference_id: Option<id_type::PaymentReferenceId>,

    /// A unique identifier for a payment provided by the connector
    #[schema(value_type = Option<String>, example = "993672945374576J")]
    pub connector_payment_id: Option<String>,

    /// Reference to the capture at connector side
    pub connector_response_reference_id: Option<String>,

    /// Metadata is useful for storing additional, unstructured information on an object.
    #[schema(value_type = Option<Object>, example = r#"{ "udf1": "some-value", "udf2": "some-value" }"#)]
    pub metadata: Option<Secret<serde_json::Value>>,

    /// A description of the payment
    #[schema(example = "It's my first payment request")]
    pub description: Option<String>,

    /// The transaction authentication can be set to undergo payer authentication. By default, the authentication will be marked as NO_THREE_DS
    #[schema(value_type = Option<AuthenticationType>, example = "no_three_ds", default = "three_ds")]
    pub authentication_type: Option<api_enums::AuthenticationType>,

    /// This is the instruction for capture/ debit the money from the users' card. On the other hand authorization refers to blocking the amount on the users' payment method.
    #[schema(value_type = Option<CaptureMethod>, example = "automatic")]
    pub capture_method: Option<api_enums::CaptureMethod>,

    /// Indicates that you intend to make future payments with this Payment’s payment method. Providing this parameter will attach the payment method to the Customer, if present, after the Payment is confirmed and any required actions from the user are complete.
    #[schema(value_type = Option<FutureUsage>, example = "off_session")]
    pub setup_future_usage: Option<api_enums::FutureUsage>,

    /// Total number of attempts associated with this payment
    pub attempt_count: i16,

    /// Error details for the payment if any
    pub error: Option<ErrorDetails>,

    /// If the payment was cancelled the reason will be provided here
    pub cancellation_reason: Option<String>,

    /// Information about the product , quantity and amount for connectors. (e.g. Klarna)
    #[schema(value_type = Option<Vec<OrderDetailsWithAmount>>, example = r#"[{
        "product_name": "gillete creme",
        "quantity": 15,
        "amount" : 900
    }]"#)]
    pub order_details: Option<Vec<Secret<OrderDetailsWithAmount>>>,

    /// The URL to redirect after the completion of the operation
    #[schema(value_type = String, example = "https://hyperswitch.io")]
    pub return_url: Option<common_utils::types::Url>,

    /// For non-card charges, you can use this value as the complete description that appears on your customers’ statements. Must contain at least one letter, maximum 22 characters.
    #[schema(value_type = Option<String>, max_length = 255, example = "Hyperswitch Router")]
    pub statement_descriptor: Option<common_utils::types::StatementDescriptor>,

    /// Allowed Payment Method Types for a given PaymentIntent
    #[schema(value_type = Option<Vec<PaymentMethodType>>)]
    pub allowed_payment_method_types: Option<Vec<common_enums::PaymentMethodType>>,

    /// Total number of authorizations happened in an incremental_authorization payment
    pub authorization_count: Option<i32>,

    /// Date time at which payment was updated
    #[schema(example = "2022-09-10T10:11:12Z")]
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    pub modified_at: Option<PrimitiveDateTime>,

    /// Indicates if the payment amount is split across multiple payment methods
    pub is_split_payment: bool,
}

#[cfg(feature = "v2")]
#[derive(Clone, Debug, serde::Serialize, ToSchema)]
pub struct RecoveryPaymentsListResponseItem {
    /// Unique identifier for the payment
    #[schema(
        min_length = 32,
        max_length = 64,
        example = "0a_pay_01926c58bc6e77c09e809964e72af8c8",
        value_type = String,
    )]
    pub id: id_type::GlobalPaymentId,

    /// This is an identifier for the merchant account
    #[schema(max_length = 255, example = "merchant_1668273825", value_type = String)]
    pub merchant_id: id_type::MerchantId,

    /// The business profile that is associated with this payment
    #[schema(value_type = String)]
    pub profile_id: id_type::ProfileId,

    /// The identifier for the customer
    #[schema(
        min_length = 32,
        max_length = 64,
        example = "0a_cus_01926c58bc6e77c09e809964e72af8c8",
        value_type = Option<String>
    )]
    pub customer_id: Option<id_type::GlobalCustomerId>,

    /// Status of the payment
    #[schema(value_type = RecoveryStatus, example = "failed", default = "requires_confirmation")]
    pub status: api_enums::RecoveryStatus,

    /// Amount related information for this payment and attempt
    pub amount: PaymentAmountDetailsResponse,

    /// Time when the payment was created
    #[schema(example = "2022-09-10T10:11:12Z")]
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub created: PrimitiveDateTime,

    /// The payment method type for this payment attempt
    #[schema(value_type = Option<PaymentMethod>, example = "wallet")]
    pub payment_method_type: Option<api_enums::PaymentMethod>,

    #[schema(value_type = Option<PaymentMethodType>, example = "apple_pay")]
    pub payment_method_subtype: Option<api_enums::PaymentMethodType>,

    /// The connector used for the payment
    #[schema(value_type = Option<Connector>, example = "stripe")]
    pub connector: Option<String>,

    /// Identifier of the connector which was chosen to make the payment
    #[schema(value_type = Option<String>)]
    pub merchant_connector_id: Option<id_type::MerchantConnectorAccountId>,

    /// Details of the customer
    pub customer: Option<CustomerDetailsResponse>,

    /// The reference id for the order in the merchant's system. This value can be passed by the merchant.
    #[schema(value_type = Option<String>)]
    pub merchant_reference_id: Option<id_type::PaymentReferenceId>,

    /// A description of the payment
    #[schema(example = "It's my first payment request")]
    pub description: Option<String>,

    /// Total number of attempts associated with this payment
    pub attempt_count: i16,

    /// Error details for the payment if any
    pub error: Option<ErrorDetails>,

    /// If the payment was cancelled the reason will be provided here
    pub cancellation_reason: Option<String>,

    /// Date time at which payment was updated
    #[schema(example = "2022-09-10T10:11:12Z")]
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    pub modified_at: Option<PrimitiveDateTime>,

    /// Date time at which payment last attempt was created
    #[schema(example = "2022-09-10T10:11:12Z")]
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    pub last_attempt_at: Option<PrimitiveDateTime>,
}

// Serialize is implemented because, this will be serialized in the api events.
// Usually request types should not have serialize implemented.
//
/// Request for Payment Intent Confirm
#[cfg(feature = "v2")]
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PaymentsConfirmIntentRequest {
    /// The URL to which you want the user to be redirected after the completion of the payment operation
    /// If this url is not passed, the url configured in the business profile will be used
    #[schema(value_type = Option<String>, example = "https://hyperswitch.io")]
    pub return_url: Option<common_utils::types::Url>,

    /// The payment instrument data to be used for the payment
    pub payment_method_data: PaymentMethodDataRequest,

    /// The payment instrument data to be used for the payment in case of split payments
    pub split_payment_method_data: Option<Vec<SplitPaymentMethodDataRequest>>,

    /// The payment method type to be used for the payment. This should match with the `payment_method_data` provided
    #[schema(value_type = PaymentMethod, example = "card")]
    pub payment_method_type: api_enums::PaymentMethod,

    /// The payment method subtype to be used for the payment. This should match with the `payment_method_data` provided
    #[schema(value_type = Option<PaymentMethodType>, example = "apple_pay")]
    pub payment_method_subtype: Option<api_enums::PaymentMethodType>,

    /// The shipping address for the payment. This will override the shipping address provided in the create-intent request
    pub shipping: Option<Address>,

    /// This "CustomerAcceptance" object is passed during Payments-Confirm request, it enlists the type, time, and mode of acceptance properties related to an acceptance done by the customer. The customer_acceptance sub object is usually passed by the SDK or client.
    #[schema(value_type = Option<CustomerAcceptance>)]
    pub customer_acceptance: Option<common_payments_types::CustomerAcceptance>,

    /// Additional details required by 3DS 2.0
    #[schema(value_type = Option<BrowserInformation>)]
    pub browser_info: Option<common_utils::types::BrowserInformation>,

    /// The payment_method_id to be associated with the payment
    #[schema(value_type = Option<String>)]
    pub payment_method_id: Option<id_type::GlobalPaymentMethodId>,

    #[schema(example = "187282ab-40ef-47a9-9206-5099ba31e432")]
    pub payment_token: Option<String>,

    /// Merchant connector details used to make payments.
    #[schema(value_type = Option<MerchantConnectorAuthDetails>)]
    pub merchant_connector_details: Option<common_types::domain::MerchantConnectorAuthDetails>,

    /// If true, returns stringified connector raw response body
    pub return_raw_connector_response: Option<bool>,

    /// The webhook endpoint URL to receive payment status notifications
    #[schema(value_type = Option<String>, example = "https://merchant.example.com/webhooks/payment")]
    pub webhook_url: Option<common_utils::types::Url>,

    /// Request address verification using the billing address for supported card payments.
    /// Omit this field on updates or confirmation to preserve the existing setting.
    #[schema(default = false, example = true)]
    pub enable_avs_check: Option<bool>,
    /// Request account name verification for supported payments.
    #[schema(default = false, example = true)]
    pub enable_account_name_verification: Option<bool>,
}

#[cfg(feature = "v2")]
#[derive(Debug, serde::Deserialize, serde::Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ProxyPaymentsRequest {
    /// The URL to which you want the user to be redirected after the completion of the payment operation
    /// If this url is not passed, the url configured in the business profile will be used
    #[schema(value_type = Option<String>, example = "https://hyperswitch.io")]
    pub return_url: Option<common_utils::types::Url>,

    pub amount: AmountDetails,

    pub recurring_details: mandates::ProcessorPaymentToken,

    pub shipping: Option<Address>,

    /// Additional details required by 3DS 2.0
    #[schema(value_type = Option<BrowserInformation>)]
    pub browser_info: Option<common_utils::types::BrowserInformation>,

    #[schema(example = "stripe")]
    pub connector: String,

    #[schema(value_type = String)]
    pub merchant_connector_id: id_type::MerchantConnectorAccountId,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
#[cfg(feature = "v2")]
pub struct ExternalVaultProxyPaymentsRequest {
    /// The URL to which you want the user to be redirected after the completion of the payment operation
    /// If this url is not passed, the url configured in the business profile will be used
    #[schema(value_type = Option<String>, example = "https://hyperswitch.io")]
    pub return_url: Option<common_utils::types::Url>,

    /// The payment instrument data to be used for the payment
    pub payment_method_data: ProxyPaymentMethodDataRequest,

    /// The payment method type to be used for the payment. This should match with the `payment_method_data` provided
    #[schema(value_type = PaymentMethod, example = "card")]
    pub payment_method_type: api_enums::PaymentMethod,

    /// The payment method subtype to be used for the payment. This should match with the `payment_method_data` provided
    #[schema(value_type = PaymentMethodType, example = "apple_pay")]
    pub payment_method_subtype: api_enums::PaymentMethodType,

    /// The shipping address for the payment. This will override the shipping address provided in the create-intent request
    pub shipping: Option<Address>,

    /// This "CustomerAcceptance" object is passed during Payments-Confirm request, it enlists the type, time, and mode of acceptance properties related to an acceptance done by the customer. The customer_acceptance sub object is usually passed by the SDK or client.
    #[schema(value_type = Option<CustomerAcceptance>)]
    pub customer_acceptance: Option<common_payments_types::CustomerAcceptance>,

    /// Additional details required by 3DS 2.0
    #[schema(value_type = Option<BrowserInformation>)]
    pub browser_info: Option<common_utils::types::BrowserInformation>,

    /// The payment_method_id to be associated with the payment
    #[schema(value_type = Option<String>)]
    pub payment_method_id: Option<id_type::GlobalPaymentMethodId>,

    #[schema(example = "187282ab-40ef-47a9-9206-5099ba31e432")]
    pub payment_token: Option<String>,

    /// Merchant connector details used to make payments.
    #[schema(value_type = Option<MerchantConnectorAuthDetails>)]
    pub merchant_connector_details: Option<common_types::domain::MerchantConnectorAuthDetails>,

    /// If true, returns stringified connector raw response body
    pub return_raw_connector_response: Option<bool>,
}

// This struct contains the union of fields in `PaymentsCreateIntentRequest` and
// `PaymentsConfirmIntentRequest`
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
#[cfg(feature = "v2")]
pub struct PaymentsRequest {
    /// The amount details for the payment
    pub amount_details: AmountDetails,

    /// Unique identifier for the payment. This ensures idempotency for multiple payments
    /// that have been done by a single merchant.
    #[schema(
        value_type = Option<String>,
        min_length = 30,
        max_length = 30,
        example = "pay_mbabizu24mvu3mela5njyhpit4"
    )]
    pub merchant_reference_id: Option<id_type::PaymentReferenceId>,

    /// The routing algorithm id to be used for the payment
    #[schema(value_type = Option<String>)]
    pub routing_algorithm_id: Option<id_type::RoutingId>,

    #[schema(value_type = Option<CaptureMethod>, example = "automatic")]
    pub capture_method: Option<api_enums::CaptureMethod>,

    #[schema(value_type = Option<AuthenticationType>, example = "no_three_ds", default = "no_three_ds")]
    pub authentication_type: Option<api_enums::AuthenticationType>,

    /// The billing details of the payment. This address will be used for invoicing.
    pub billing: Option<Address>,

    /// Payer details stored with the payment intent; does not create or attach a customer.
    pub customer_details: Option<CustomerDetails>,

    /// The shipping address for the payment
    pub shipping: Option<Address>,

    /// The identifier for the customer
    #[schema(
        min_length = 32,
        max_length = 64,
        example = "0a_cus_01926c58bc6e77c09e809964e72af8c8",
        value_type = String
    )]
    pub customer_id: Option<id_type::GlobalCustomerId>,

    /// Set to `present` to indicate that the customer is in your checkout flow during this payment, and therefore is able to authenticate. This parameter should be `absent` when merchant's doing merchant initiated payments and customer is not present while doing the payment.
    #[schema(example = "present", value_type = Option<PresenceOfCustomerDuringPayment>)]
    pub customer_present: Option<common_enums::PresenceOfCustomerDuringPayment>,

    /// A description for the payment
    #[schema(example = "It's my first payment request", value_type = Option<String>)]
    pub description: Option<types::Description>,

    /// The URL to which you want the user to be redirected after the completion of the payment operation
    #[schema(value_type = Option<String>, example = "https://hyperswitch.io")]
    pub return_url: Option<common_utils::types::Url>,

    #[schema(value_type = Option<FutureUsage>, example = "off_session")]
    pub setup_future_usage: Option<api_enums::FutureUsage>,

    /// Apply MIT exemption for a payment
    #[schema(value_type = Option<MitExemptionRequest>)]
    pub apply_mit_exemption: Option<common_enums::MitExemptionRequest>,

    /// For non-card charges, you can use this value as the complete description that appears on your customers’ statements. Must contain at least one letter, maximum 22 characters.
    #[schema(max_length = 22, example = "Hyperswitch Router", value_type = Option<String>)]
    pub statement_descriptor: Option<common_utils::types::StatementDescriptor>,

    /// Use this object to capture the details about the different products for which the payment is being made. The sum of amount across different products here should be equal to the overall payment amount
    #[schema(value_type = Option<Vec<OrderDetailsWithAmount>>, example = r#"[{
        "product_name": "Apple iPhone 16",
        "quantity": 1,
        "amount" : 69000
        "product_img_link" : "https://dummy-img-link.com"
    }]"#)]
    pub order_details: Option<Vec<OrderDetailsWithAmount>>,

    /// Use this parameter to restrict the Payment Method Types to show for a given PaymentIntent
    #[schema(value_type = Option<Vec<PaymentMethodType>>)]
    pub allowed_payment_method_types: Option<Vec<api_enums::PaymentMethodType>>,

    /// Metadata is useful for storing additional, unstructured information on an object.
    #[schema(value_type = Option<Object>, example = r#"{ "udf1": "some-value", "udf2": "some-value" }"#)]
    pub metadata: Option<untrusted_input::SecretUntrustedJson>,

    /// Some connectors like Airwallex and Noon might require some additional information, find specific details in the child attributes below.
    pub connector_metadata: Option<ConnectorMetadata>,

    /// Additional data that might be required by hyperswitch based on the requested features by the merchants.
    pub feature_metadata: Option<FeatureMetadata>,

    /// Whether to generate the payment link for this payment or not (if applicable)
    #[schema(value_type = Option<EnablePaymentLinkRequest>)]
    pub payment_link_enabled: Option<common_enums::EnablePaymentLinkRequest>,

    /// Configure a custom payment link for the particular payment
    #[schema(value_type = Option<PaymentLinkConfigRequest>)]
    pub payment_link_config: Option<admin::PaymentLinkConfigRequest>,

    ///Request an incremental authorization, i.e., increase the authorized amount on a confirmed payment before you capture it.
    #[schema(value_type = Option<RequestIncrementalAuthorization>)]
    pub request_incremental_authorization: Option<common_enums::RequestIncrementalAuthorization>,

    ///Will be used to expire client secret after certain amount of time to be supplied in seconds, if not sent it will be taken from profile config
    ///(900) for 15 mins
    #[schema(example = 900)]
    pub session_expiry: Option<u32>,

    /// Additional data related to some frm(Fraud Risk Management) connectors
    #[schema(value_type = Option<Object>, example = r#"{ "coverage_request" : "fraud", "fulfillment_method" : "delivery" }"#)]
    pub frm_metadata: Option<untrusted_input::SecretUntrustedJson>,

    /// Whether to perform external authentication (if applicable)
    #[schema(value_type = Option<External3dsAuthenticationRequest>)]
    pub request_external_three_ds_authentication:
        Option<common_enums::External3dsAuthenticationRequest>,

    /// The payment instrument data to be used for the payment
    pub payment_method_data: PaymentMethodDataRequest,

    /// The payment method type to be used for the payment. This should match with the `payment_method_data` provided
    #[schema(value_type = PaymentMethod, example = "card")]
    pub payment_method_type: api_enums::PaymentMethod,

    /// The payment method subtype to be used for the payment. This should match with the `payment_method_data` provided
    #[schema(value_type = Option<PaymentMethodType>, example = "apple_pay")]
    pub payment_method_subtype: Option<api_enums::PaymentMethodType>,

    /// This "CustomerAcceptance" object is passed during Payments-Confirm request, it enlists the type, time, and mode of acceptance properties related to an acceptance done by the customer. The customer_acceptance sub object is usually passed by the SDK or client.
    #[schema(value_type = Option<CustomerAcceptance>)]
    pub customer_acceptance: Option<common_payments_types::CustomerAcceptance>,

    /// Additional details required by 3DS 2.0
    #[schema(value_type = Option<BrowserInformation>)]
    pub browser_info: Option<common_utils::types::BrowserInformation>,

    /// The payment_method_id to be associated with the payment
    #[schema(value_type = Option<String>)]
    pub payment_method_id: Option<id_type::GlobalPaymentMethodId>,

    /// Indicates if 3ds challenge is forced
    pub force_3ds_challenge: Option<bool>,

    /// Indicates if the redirection has to open in the iframe
    pub is_iframe_redirection_enabled: Option<bool>,

    /// Merchant connector details used to make payments.
    #[schema(value_type = Option<MerchantConnectorAuthDetails>)]
    pub merchant_connector_details: Option<common_types::domain::MerchantConnectorAuthDetails>,

    /// Stringified connector raw response body. Only returned if `return_raw_connector_response` is true
    pub return_raw_connector_response: Option<bool>,

    /// Allow partial authorization for this payment
    #[schema(value_type = Option<bool>, default = false)]
    pub enable_partial_authorization: Option<primitive_wrappers::EnablePartialAuthorizationBool>,

    /// The webhook endpoint URL to receive payment status notifications
    #[schema(value_type = Option<String>, example = "https://merchant.example.com/webhooks/payment")]
    pub webhook_url: Option<common_utils::types::Url>,

    /// Indicates whether this payment is an account funded transaction, where funds are pulled
    /// from a card account to fund another account rather than to pay for goods or services.
    #[schema(value_type = Option<bool>, example = true)]
    pub is_account_funded_transaction: Option<bool>,

    /// Details of the party receiving the funds in an account funded transaction.
    #[schema(value_type = Option<RecipientDetails>)]
    pub recipient_details: Option<RecipientDetails>,

    /// Details of the party providing the funds in an account funded transaction.
    #[schema(value_type = Option<SenderDetails>)]
    pub sender_details: Option<SenderDetails>,

    /// Request address verification using the billing address for supported card payments.
    /// Omit this field on updates or confirmation to preserve the existing setting.
    #[schema(default = false, example = true)]
    pub enable_avs_check: Option<bool>,
    /// Request account name verification for supported payments.
    #[schema(default = false, example = true)]
    pub enable_account_name_verification: Option<bool>,
}

#[cfg(feature = "v2")]
impl From<&PaymentsRequest> for PaymentsCreateIntentRequest {
    fn from(request: &PaymentsRequest) -> Self {
        Self {
            amount_details: request.amount_details.clone(),
            merchant_reference_id: request.merchant_reference_id.clone(),
            routing_algorithm_id: request.routing_algorithm_id.clone(),
            capture_method: request.capture_method,
            authentication_type: request.authentication_type,
            billing: request.billing.clone(),
            customer_details: request.customer_details.clone(),
            shipping: request.shipping.clone(),
            customer_id: request.customer_id.clone(),
            customer_present: request.customer_present,
            description: request.description.clone(),
            return_url: request.return_url.clone(),
            setup_future_usage: request.setup_future_usage,
            apply_mit_exemption: request.apply_mit_exemption,
            statement_descriptor: request.statement_descriptor.clone(),
            order_details: request.order_details.clone(),
            allowed_payment_method_types: request.allowed_payment_method_types.clone(),
            metadata: request.metadata.clone(),
            connector_metadata: request.connector_metadata.clone(),
            feature_metadata: request.feature_metadata.clone(),
            payment_link_enabled: request.payment_link_enabled,
            payment_link_config: request.payment_link_config.clone(),
            request_incremental_authorization: request.request_incremental_authorization,
            session_expiry: request.session_expiry,
            frm_metadata: request.frm_metadata.clone(),
            request_external_three_ds_authentication: request
                .request_external_three_ds_authentication,
            force_3ds_challenge: request.force_3ds_challenge,
            merchant_connector_details: request.merchant_connector_details.clone(),
            enable_partial_authorization: request.enable_partial_authorization,
            is_account_funded_transaction: request.is_account_funded_transaction,
            recipient_details: request.recipient_details.clone(),
            sender_details: request.sender_details.clone(),
            enable_avs_check: request.enable_avs_check,
            enable_account_name_verification: request.enable_account_name_verification,
            mit_category: None,
        }
    }
}

#[cfg(feature = "v2")]
impl From<&PaymentsRequest> for PaymentsConfirmIntentRequest {
    fn from(request: &PaymentsRequest) -> Self {
        Self {
            return_url: request.return_url.clone(),
            payment_method_data: request.payment_method_data.clone(),
            payment_method_type: request.payment_method_type,
            payment_method_subtype: request.payment_method_subtype,
            shipping: request.shipping.clone(),
            customer_acceptance: request.customer_acceptance.clone(),
            browser_info: request.browser_info.clone(),
            payment_method_id: request.payment_method_id.clone(),
            payment_token: None,
            merchant_connector_details: request.merchant_connector_details.clone(),
            return_raw_connector_response: request.return_raw_connector_response,
            split_payment_method_data: None,
            webhook_url: request.webhook_url.clone(),
            enable_avs_check: request.enable_avs_check,
            enable_account_name_verification: request.enable_account_name_verification,
        }
    }
}

// Serialize is implemented because, this will be serialized in the api events.
// Usually request types should not have serialize implemented.
//
/// Request body for Payment Status
#[cfg(feature = "v2")]
#[derive(Debug, serde::Deserialize, serde::Serialize, ToSchema)]
pub struct PaymentsRetrieveRequest {
    /// A boolean used to indicate if the payment status should be fetched from the connector
    /// If this is set to true, the status will be fetched from the connector
    #[serde(default)]
    pub force_sync: bool,
    /// A boolean used to indicate if all the attempts needs to be fetched for the intent.
    /// If this is set to true, attempts list will be available in the response.
    #[serde(default)]
    pub expand_attempts: bool,
    /// These are the query params that are sent in case of redirect response.
    /// These can be ingested by the connector to take necessary actions.
    pub param: Option<String>,
    /// If true, returns stringified connector raw response body
    pub return_raw_connector_response: Option<bool>,
    /// Merchant connector details used to make payments.
    #[schema(value_type = Option<MerchantConnectorAuthDetails>)]
    pub merchant_connector_details: Option<common_types::domain::MerchantConnectorAuthDetails>,
}

#[cfg(feature = "v2")]
#[derive(Debug, serde::Deserialize, serde::Serialize, ToSchema)]
/// Request for Payment Status
pub struct PaymentsStatusRequest {
    /// A boolean used to indicate if the payment status should be fetched from the connector
    /// If this is set to true, the status will be fetched from the connector
    #[serde(default)]
    pub force_sync: bool,
    /// A boolean used to indicate if all the attempts needs to be fetched for the intent.
    /// If this is set to true, attempts list will be available in the response.
    #[serde(default)]
    pub expand_attempts: bool,
    /// These are the query params that are sent in case of redirect response.
    /// These can be ingested by the connector to take necessary actions.
    pub param: Option<String>,
    /// If true, returns stringified connector raw response body
    pub return_raw_connector_response: Option<bool>,
}

/// Complete error details for V1 PaymentsResponse containing unified, issuer, and connector-level error information.
#[cfg(feature = "v1")]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq, ToSchema)]
pub struct PaymentErrorDetails {
    /// Unified error details (standardized across connectors)
    pub unified_details: Option<ApiUnifiedErrorDetails>,
    /// Error details from the card issuer
    pub issuer_details: Option<ApiIssuerErrorDetails>,
    /// Error details from the payment connector
    pub connector_details: Option<ApiConnectorErrorDetails>,
}

/// Unified error details standardized across all payment connectors
#[cfg(feature = "v1")]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq, ToSchema)]
pub struct ApiUnifiedErrorDetails {
    /// Error category
    #[schema(value_type = Option<UnifiedCode>)]
    pub category: Option<String>,
    /// A readable error message, the same across processors.
    pub message: Option<String>,
    /// Standardised error code
    #[schema(value_type = Option<StandardisedCode>)]
    pub standardised_code: Option<api_enums::StandardisedCode>,
    /// Detailed description of the error
    pub description: Option<String>,
    /// User-friendly guidance message
    pub user_guidance_message: Option<String>,
    /// Recommended action (e.g., "do_not_retry", "retry_later")
    #[schema(value_type = Option<RecommendedAction>)]
    pub recommended_action: Option<api_enums::RecommendedAction>,
}

/// Error details from the card issuer
#[cfg(feature = "v1")]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq, ToSchema)]
pub struct ApiIssuerErrorDetails {
    /// The decline code from the card issuer.
    pub code: Option<String>,
    /// The decline message from the card issuer.
    pub message: Option<String>,
    /// Network-specific error details
    pub network_details: Option<ApiNetworkErrorDetails>,
}

/// Network-specific error details (e.g., Visa, Mastercard)
#[cfg(feature = "v1")]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq, ToSchema)]
pub struct ApiNetworkErrorDetails {
    /// Card network (e.g., Visa, Mastercard)
    #[schema(value_type = Option<CardNetwork>)]
    pub name: Option<api_enums::CardNetwork>,
    /// The advice code the card network returned with the decline.
    pub advice_code: Option<String>,
    /// The advice message the card network returned with the decline.
    pub advice_message: Option<String>,
}

/// Error details from the payment connector
#[cfg(feature = "v1")]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq, ToSchema)]
pub struct ApiConnectorErrorDetails {
    /// The error code returned by the processor.
    pub code: Option<String>,
    /// Connector-specific error message
    pub message: Option<String>,
    /// Additional error reason/details
    pub reason: Option<String>,
}

/// Error details for the payment
#[cfg(feature = "v2")]
#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, PartialEq, ToSchema)]
pub struct ErrorDetails {
    /// The error code
    #[schema(value_type = String, example = "card_declined")]
    pub code: String,
    /// The error message
    #[schema(value_type = String, example = "The card was declined.")]
    pub message: String,
    /// The detailed error reason that was returned by the connector.
    #[schema(value_type = Option<String>, example = "The card was declined.")]
    pub reason: Option<String>,
    /// The unified error code across all connectors.
    /// This can be relied upon for taking decisions based on the error.
    #[schema(value_type = Option<String>, example = "card_declined")]
    pub unified_code: Option<String>,
    /// The unified error message across all connectors.
    /// If there is a translation available, this will have the translated message
    #[schema(value_type = Option<String>, example = "The card was declined.")]
    pub unified_message: Option<String>,
    /// This field can be returned for both approved and refused Mastercard payments.
    /// This code provides additional information about the type of transaction or the reason why the payment failed.
    /// If the payment failed, the network advice code gives guidance on if and when you can retry the payment.
    #[schema(value_type = Option<String>, example = "01")]
    pub network_advice_code: Option<String>,
    /// For card errors resulting from a card issuer decline, a brand specific 2, 3, or 4 digit code which indicates the reason the authorization failed.
    #[schema(value_type = Option<String>, example = "05")]
    pub network_decline_code: Option<String>,
    /// A string indicating how to proceed with an network error if payment gateway provide one. This is used to understand the network error code better.
    #[schema(value_type = Option<String>, example = "Do not retry")]
    pub network_error_message: Option<String>,
}

/// Token information that can be used to initiate transactions by the merchant.
#[cfg(feature = "v2")]
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ConnectorTokenDetails {
    /// A token that can be used to make payments directly with the connector.
    #[schema(example = "pm_9UhMqBMEOooRIvJFFdeW")]
    pub token: String,

    /// The reference id sent to the connector when creating the token
    pub connector_token_request_reference_id: Option<String>,
}

/// Response for Payment Intent Confirm
/// Few fields should be expandable, we need not return these in the normal response
/// But when explicitly requested for expanded objects, these can be returned
/// For example
/// shipping, billing, customer, payment_method
#[cfg(feature = "v2")]
#[derive(Debug, Clone, serde::Serialize, ToSchema)]
pub struct PaymentsResponse {
    /// Unique identifier for the payment. This ensures idempotency for multiple payments
    /// that have been done by a single merchant.
    #[schema(
        min_length = 32,
        max_length = 64,
        example = "0a_pay_01926c58bc6e77c09e809964e72af8c8",
        value_type = String,
    )]
    pub id: id_type::GlobalPaymentId,

    #[schema(value_type = IntentStatus, example = "succeeded")]
    pub status: api_enums::IntentStatus,

    /// Amount related information for this payment and attempt
    pub amount: PaymentAmountDetailsResponse,

    /// The identifier for the customer
    #[schema(
        min_length = 32,
        max_length = 64,
        example = "0a_cus_01926c58bc6e77c09e809964e72af8c8",
        value_type = String
    )]
    pub customer_id: Option<id_type::GlobalCustomerId>,

    /// The identifier for the processor merchant account. In platform-connected setups,
    /// this is the connected merchant ID. For standard merchants, this is same as merchant_id.
    #[schema(max_length = 255, example = "merchant_1689512302", value_type = String)]
    pub processor_merchant_id: id_type::MerchantId,

    /// Indicates who initiated the payment in platform-connected setups.
    /// - Some(Platform): Platform merchant initiated payment on behalf of connected merchant
    /// - Some(Connected): Connected merchant initiated payment directly in a platform setup
    /// - None: Standard merchant flow, JWT/Admin initiator, or insufficient information
    #[schema(value_type = Option<Initiator>, example = "platform")]
    pub initiator: Option<platform::Initiator>,

    /// The connector used for the payment
    #[schema(example = "stripe")]
    pub connector: Option<String>,

    /// Time when the payment was created
    #[schema(example = "2022-09-10T10:11:12Z")]
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub created: PrimitiveDateTime,

    /// Time when the payment was last modified
    #[schema(example = "2022-09-10T10:11:12Z")]
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub modified_at: PrimitiveDateTime,

    /// The payment method information provided for making a payment
    #[schema(value_type = Option<PaymentMethodDataResponseWithBilling>)]
    #[serde(serialize_with = "serialize_payment_method_data_response")]
    pub payment_method_data: Option<PaymentMethodDataResponseWithBilling>,

    /// The payment method type for this payment attempt
    #[schema(value_type = Option<PaymentMethod>, example = "wallet")]
    pub payment_method_type: Option<api_enums::PaymentMethod>,

    #[schema(value_type = Option<PaymentMethodType>, example = "apple_pay")]
    pub payment_method_subtype: Option<api_enums::PaymentMethodType>,

    /// A unique identifier for a payment provided by the connector
    #[schema(value_type = Option<String>, example = "993672945374576J")]
    pub connector_transaction_id: Option<String>,

    /// The processor's reference for the payment.
    #[schema(value_type = Option<String>, example = "993672945374576J")]
    pub connector_reference_id: Option<String>,

    /// Identifier of the connector ( merchant connector account ) which was chosen to make the payment
    #[schema(value_type = Option<String>)]
    pub merchant_connector_id: Option<id_type::MerchantConnectorAccountId>,

    /// The browser information used for this payment
    #[schema(value_type = Option<BrowserInformation>)]
    pub browser_info: Option<common_utils::types::BrowserInformation>,

    /// Error details for the payment if any
    pub error: Option<ErrorDetails>,

    /// The shipping address associated with the payment intent
    pub shipping: Option<Address>,

    /// The billing address associated with the payment intent
    pub billing: Option<Address>,

    /// List of payment attempts associated with payment intent
    pub attempts: Option<Vec<PaymentAttemptResponse>>,

    /// Connector token information that can be used to make payments directly by the merchant.
    pub connector_token_details: Option<ConnectorTokenDetails>,

    /// The payment_method_id associated with the payment
    #[schema(value_type = Option<String>)]
    pub payment_method_id: Option<id_type::GlobalPaymentMethodId>,

    /// Additional information required for redirection
    pub next_action: Option<NextActionData>,

    /// The url to which user must be redirected to after completion of the purchase
    #[schema(value_type = Option<String>)]
    pub return_url: Option<common_utils::types::Url>,

    /// The authentication type that was requested for this order
    #[schema(value_type = Option<AuthenticationType>, example = "no_three_ds", default = "no_three_ds")]
    pub authentication_type: Option<api_enums::AuthenticationType>,

    /// The authentication type that was appliced for this order
    /// This depends on the 3DS rules configured, If not a default authentication type will be applied
    #[schema(value_type = Option<AuthenticationType>, example = "no_three_ds", default = "no_three_ds")]
    pub authentication_type_applied: Option<api_enums::AuthenticationType>,

    /// Indicates if the redirection has to open in the iframe
    pub is_iframe_redirection_enabled: Option<bool>,

    /// Unique identifier for the payment. This ensures idempotency for multiple payments
    /// that have been done by a single merchant.
    #[schema(
        value_type = Option<String>,
        min_length = 30,
        max_length = 30,
        example = "pay_mbabizu24mvu3mela5njyhpit4"
    )]
    pub merchant_reference_id: Option<id_type::PaymentReferenceId>,

    /// Stringified connector raw response body. Only returned if `return_raw_connector_response` is true
    #[schema(value_type = Option<String>)]
    pub raw_connector_response: Option<Secret<String>>,

    /// Additional data that might be required by hyperswitch based on the additional features.
    pub feature_metadata: Option<FeatureMetadata>,

    /// Metadata is useful for storing additional, structured information on an object.
    #[schema(value_type = Option<Object>, example = r#"{ "udf1": "some-value", "udf2": "some-value" }"#)]
    pub metadata: Option<pii::SecretSerdeValue>,

    /// Whether address verification was requested for this payment.
    #[schema(example = true)]
    pub enable_avs_check: Option<bool>,
    /// Whether account name verification was requested for this payment.
    #[schema(example = true)]
    pub enable_account_name_verification: Option<bool>,
}

#[cfg(feature = "v2")]
impl PaymentAttemptListResponse {
    pub fn find_attempt_in_attempts_list_using_connector_transaction_id(
        &self,
        connector_transaction_id: &common_utils::types::ConnectorTransactionId,
    ) -> Option<PaymentAttemptResponse> {
        self.payment_attempt_list.iter().find_map(|attempt| {
            attempt
                .connector_payment_id
                .as_ref()
                .filter(|txn_id| *txn_id == connector_transaction_id)
                .map(|_| attempt.clone())
        })
    }
    pub fn find_attempt_in_attempts_list_using_charge_id(
        &self,
        charge_id: String,
    ) -> Option<PaymentAttemptResponse> {
        self.payment_attempt_list.iter().find_map(|attempt| {
            attempt.feature_metadata.as_ref().and_then(|metadata| {
                metadata.revenue_recovery.as_ref().and_then(|recovery| {
                    recovery
                        .charge_id
                        .as_ref()
                        .filter(|id| **id == charge_id)
                        .map(|_| attempt.clone())
                })
            })
        })
    }
}

#[derive(Debug, serde::Deserialize, serde::Serialize, Clone)]
#[cfg(feature = "v2")]
pub struct PaymentStartRedirectionRequest {
    /// Global Payment ID
    pub id: id_type::GlobalPaymentId,
}

#[derive(Debug, serde::Deserialize, serde::Serialize, Clone)]
#[cfg(feature = "v2")]
pub struct PaymentStartRedirectionParams {
    /// The identifier for the Merchant Account.
    pub publishable_key: String,
    /// The identifier for business profile
    pub profile_id: id_type::ProfileId,
}

/// Details of external authentication
#[derive(Setter, Clone, Default, Debug, PartialEq, serde::Serialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct ExternalAuthenticationDetailsResponse {
    /// Authentication Type - Challenge / Frictionless
    #[schema(value_type = Option<DecoupledAuthenticationType>)]
    #[smithy(value_type = "Option<DecoupledAuthenticationType>")]
    pub authentication_flow: Option<enums::DecoupledAuthenticationType>,
    /// Electronic Commerce Indicator (eci)
    #[smithy(value_type = "Option<String>")]
    pub electronic_commerce_indicator: Option<String>,
    /// Authentication Status
    #[schema(value_type = AuthenticationStatus)]
    #[smithy(value_type = "AuthenticationStatus")]
    pub status: enums::AuthenticationStatus,
    /// The transaction ID from the 3DS directory server.
    #[smithy(value_type = "Option<String>")]
    pub ds_transaction_id: Option<String>,
    /// The 3DS protocol version used, for example `2.2.0`.
    #[smithy(value_type = "Option<String>")]
    pub version: Option<String>,
    /// The error code from 3DS authentication, if it failed.
    #[smithy(value_type = "Option<String>")]
    pub error_code: Option<String>,
    /// The error message from 3DS authentication, if it failed.
    #[smithy(value_type = "Option<String>")]
    pub error_message: Option<String>,
    /// Why the 3DS challenge was cancelled, as a code from the 3DS server.
    pub challenge_cancel_code: Option<String>,
    /// The reason code for the 3DS authentication result, from the 3DS server.
    pub trans_status_reason: Option<String>,
}

#[cfg(feature = "v1")]
#[derive(Clone, Debug, serde::Deserialize, ToSchema, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct PaymentListConstraints {
    /// The identifier for customer
    #[schema(
        max_length = 64,
        min_length = 1,
        example = "cus_y3oqhf46pyzuxjbcn2giaqnb44",
        value_type = Option<String>,
    )]
    pub customer_id: Option<id_type::CustomerId>,

    /// A cursor for use in pagination, fetch the next list after some object
    #[schema(example = "pay_fafa124123", value_type = Option<String>)]
    pub starting_after: Option<id_type::PaymentId>,

    /// A cursor for use in pagination, fetch the previous list before some object
    #[schema(example = "pay_fafa124123", value_type = Option<String>)]
    pub ending_before: Option<id_type::PaymentId>,

    /// limit on the number of objects to return
    #[serde(default)]
    pub limit: common_utils::types::list::PageSize,

    /// The time at which payment is created
    #[schema(example = "2022-09-10T10:11:12Z")]
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    pub created: Option<PrimitiveDateTime>,

    /// Time less than the payment created time
    #[schema(example = "2022-09-10T10:11:12Z")]
    #[serde(
        default,
        with = "common_utils::custom_serde::iso8601::option",
        rename = "created.lt"
    )]
    pub created_lt: Option<PrimitiveDateTime>,

    /// Time greater than the payment created time
    #[schema(example = "2022-09-10T10:11:12Z")]
    #[serde(
        default,
        with = "common_utils::custom_serde::iso8601::option",
        rename = "created.gt"
    )]
    pub created_gt: Option<PrimitiveDateTime>,

    /// Time less than or equals to the payment created time
    #[schema(example = "2022-09-10T10:11:12Z")]
    #[serde(
        default,
        with = "common_utils::custom_serde::iso8601::option",
        rename = "created.lte"
    )]
    pub created_lte: Option<PrimitiveDateTime>,

    /// Time greater than or equals to the payment created time
    #[schema(example = "2022-09-10T10:11:12Z")]
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    #[serde(rename = "created.gte")]
    pub created_gte: Option<PrimitiveDateTime>,
}

#[cfg(feature = "v2")]
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(deny_unknown_fields)]
pub struct PaymentListConstraints {
    /// The identifier for payment
    #[param(example = "pay_fafa124123", value_type = Option<String>)]
    pub payment_id: Option<id_type::GlobalPaymentId>,

    /// Optional business-profile filter. Must match the authenticated X-Profile-Id header.
    #[param(example = "pro_abcdefgh12345678", value_type = Option<String>)]
    pub profile_id: Option<id_type::ProfileId>,

    /// The identifier for customer
    #[param(
        max_length = 64,
        min_length = 1,
        example = "cus_y3oqhf46pyzuxjbcn2giaqnb44",
        value_type = Option<String>,
    )]
    pub customer_id: Option<id_type::GlobalCustomerId>,

    /// A cursor for use in pagination, fetch the next list after some object
    #[param(example = "pay_fafa124123", value_type = Option<String>)]
    pub starting_after: Option<id_type::GlobalPaymentId>,

    /// A cursor for use in pagination, fetch the previous list before some object
    #[param(example = "pay_fafa124123", value_type = Option<String>)]
    pub ending_before: Option<id_type::GlobalPaymentId>,

    /// limit on the number of objects to return
    #[serde(default)]
    pub limit: common_utils::types::list::PageSize,

    /// The starting point within a list of objects
    #[serde(default)]
    pub offset: common_utils::types::list::PageOffset,

    /// The time at which payment is created
    #[param(example = "2022-09-10T10:11:12Z")]
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    pub created: Option<PrimitiveDateTime>,

    /// Time less than the payment created time
    #[param(example = "2022-09-10T10:11:12Z")]
    #[serde(
        default,
        with = "common_utils::custom_serde::iso8601::option",
        rename = "created.lt"
    )]
    pub created_lt: Option<PrimitiveDateTime>,

    /// Time greater than the payment created time
    #[param(example = "2022-09-10T10:11:12Z")]
    #[serde(
        default,
        with = "common_utils::custom_serde::iso8601::option",
        rename = "created.gt"
    )]
    pub created_gt: Option<PrimitiveDateTime>,

    /// Time less than or equals to the payment created time
    #[param(example = "2022-09-10T10:11:12Z")]
    #[serde(
        default,
        with = "common_utils::custom_serde::iso8601::option",
        rename = "created.lte"
    )]
    pub created_lte: Option<PrimitiveDateTime>,

    /// Time greater than or equals to the payment created time
    #[param(example = "2022-09-10T10:11:12Z")]
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    #[serde(rename = "created.gte")]
    pub created_gte: Option<PrimitiveDateTime>,

    /// The start amount to filter list of transactions which are greater than or equal to the start amount
    pub start_amount: Option<i64>,
    /// The end amount to filter list of transactions which are less than or equal to the end amount
    pub end_amount: Option<i64>,
    /// The connector to filter payments list
    #[param(value_type = Option<Vec<Connector>>)]
    #[serde(deserialize_with = "parse_comma_separated", default)]
    pub connector: Option<Vec<api_enums::Connector>>,
    /// The currency to filter payments list
    #[param(value_type = Option<Vec<Currency>>)]
    #[serde(deserialize_with = "parse_comma_separated", default)]
    pub currency: Option<Vec<enums::Currency>>,
    /// The payment status to filter payments list
    #[param(value_type = Option<Vec<IntentStatus>>)]
    #[serde(deserialize_with = "parse_comma_separated", default)]
    pub status: Option<Vec<enums::IntentStatus>>,
    /// The payment method type to filter payments list
    #[param(value_type = Option<Vec<PaymentMethod>>)]
    #[serde(deserialize_with = "parse_comma_separated", default)]
    pub payment_method_type: Option<Vec<enums::PaymentMethod>>,
    /// The payment method subtype to filter payments list
    #[param(value_type = Option<Vec<PaymentMethodType>>)]
    #[serde(deserialize_with = "parse_comma_separated", default)]
    pub payment_method_subtype: Option<Vec<enums::PaymentMethodType>>,
    /// The authentication type to filter payments list
    #[param(value_type = Option<Vec<AuthenticationType>>)]
    #[serde(deserialize_with = "parse_comma_separated", default)]
    pub authentication_type: Option<Vec<enums::AuthenticationType>>,
    /// The merchant connector id to filter payments list
    #[param(value_type = Option<Vec<String>>)]
    #[serde(deserialize_with = "parse_comma_separated", default)]
    pub merchant_connector_id: Option<Vec<id_type::MerchantConnectorAccountId>>,
    /// The field on which the payments list should be sorted
    #[serde(default)]
    pub order_on: SortOn,
    /// The order in which payments list should be sorted
    #[serde(default)]
    pub order_by: SortBy,
    /// The card networks to filter payments list
    #[param(value_type = Option<Vec<CardNetwork>>)]
    #[serde(deserialize_with = "parse_comma_separated", default)]
    pub card_network: Option<Vec<enums::CardNetwork>>,
    /// The identifier for merchant order reference id
    pub merchant_order_reference_id: Option<String>,
}

#[cfg(feature = "v2")]
impl PaymentListConstraints {
    pub fn has_no_attempt_filters(&self) -> bool {
        self.connector.is_none()
            && self.payment_method_type.is_none()
            && self.payment_method_subtype.is_none()
            && self.authentication_type.is_none()
            && self.merchant_connector_id.is_none()
            && self.card_network.is_none()
    }
}

#[cfg(feature = "v1")]
#[derive(Clone, Debug, serde::Serialize, ToSchema)]
pub struct PaymentListResponse {
    /// The number of payments included in the list
    pub size: usize,
    // The list of payments response objects
    pub data: Vec<PaymentsResponse>,
}

#[cfg(feature = "v2")]
#[derive(Clone, Debug, serde::Serialize, ToSchema)]
pub struct PaymentListResponse {
    /// The number of payments included in the current response
    pub count: usize,
    /// The total number of available payments for given constraints
    pub total_count: i64,
    /// The list of payments response objects
    pub data: Vec<PaymentsListResponseItem>,
}

#[cfg(feature = "v1")]
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct PlatformPaymentListConstraints {
    /// The identifier for payment
    pub payment_id: Option<id_type::PaymentId>,

    /// The identifier for business profile
    pub profile_id: Option<id_type::ProfileId>,

    /// The connected (processor) merchant id to filter the list by.
    /// When omitted, payments across all connected merchants under the platform are returned.
    pub processor_merchant_id: Option<id_type::MerchantId>,

    /// The identifier for customer
    pub customer_id: Option<id_type::CustomerId>,

    /// limit on the number of objects to return
    #[serde(default)]
    pub limit: common_utils::types::list::PageSize,

    /// The starting point within a list of objects
    #[serde(default)]
    pub offset: common_utils::types::list::PageOffset,

    /// The created-at time range (`start_time` / `end_time`) to filter payments by.
    #[serde(flatten)]
    pub time_range: Option<TimeRange>,

    /// The start amount (inclusive) to filter payments by.
    pub start_amount: Option<i64>,

    /// The end amount (inclusive) to filter payments by.
    pub end_amount: Option<i64>,

    /// The comma separated list of connectors to filter payments list
    #[serde(deserialize_with = "parse_comma_separated", default)]
    pub connector: Option<Vec<api_enums::Connector>>,

    /// The comma separated list of currencies to filter payments list
    #[serde(deserialize_with = "parse_comma_separated", default)]
    pub currency: Option<Vec<enums::Currency>>,

    /// The comma separated list of payment status to filter payments list
    #[serde(deserialize_with = "parse_comma_separated", default)]
    pub status: Option<Vec<enums::IntentStatus>>,

    /// The comma separated list of payment methods to filter payments list
    #[serde(deserialize_with = "parse_comma_separated", default)]
    pub payment_method: Option<Vec<enums::PaymentMethod>>,

    /// The comma separated list of payment method types to filter payments list
    #[serde(deserialize_with = "parse_comma_separated", default)]
    pub payment_method_type: Option<Vec<enums::PaymentMethodType>>,

    /// The comma separated list of authentication types to filter payments list
    #[serde(deserialize_with = "parse_comma_separated", default)]
    pub authentication_type: Option<Vec<enums::AuthenticationType>>,

    /// The comma separated list of merchant connector ids to filter payments list for selected label
    #[serde(deserialize_with = "parse_comma_separated", default)]
    pub merchant_connector_id: Option<Vec<id_type::MerchantConnectorAccountId>>,

    /// The comma separated list of card networks to filter payments list
    #[serde(deserialize_with = "parse_comma_separated", default)]
    pub card_network: Option<Vec<enums::CardNetwork>>,

    /// The comma separated list of card discovery methods to filter payments list
    #[serde(deserialize_with = "parse_comma_separated", default)]
    pub card_discovery: Option<Vec<enums::CardDiscovery>>,

    /// The identifier for merchant order reference id
    pub merchant_order_reference_id: Option<String>,

    /// The field (`on`) and direction (`by`) on which the payments list should be sorted.
    #[serde(flatten)]
    pub order: Option<Order>,
}

/// A single item in the platform payments list.
///
/// Built directly from raw diesel rows with no decryption, since a platform listing spans many
/// connected merchants each with their own key store. Encrypted/PII fields (customer, billing,
/// shipping, payment method data) and `connector_response_metadata` (derived on the domain
/// `PaymentAttempt`) are therefore omitted. Use the single-payment retrieve (scoped to the
/// connected merchant) when full PII is required.
#[cfg(feature = "v1")]
#[derive(Clone, Debug, serde::Serialize)]
pub struct PlatformPaymentListItem {
    /// Unique identifier for the payment.
    pub payment_id: id_type::PaymentId,

    /// Identifier of the platform merchant. Equals the caller's merchant id.
    pub merchant_id: id_type::MerchantId,

    /// Identifier of the connected merchant that owns this payment.
    pub processor_merchant_id: Option<id_type::MerchantId>,

    pub status: api_enums::IntentStatus,

    /// Amount in lowest denomination of the currency.
    pub amount: MinorUnit,

    /// Net amount of the active attempt.
    pub net_amount: Option<MinorUnit>,

    /// Amount still capturable on the active attempt.
    pub amount_capturable: MinorUnit,

    /// The current state metadata of the payment intent.
    pub state_metadata: Option<common_types::payments::PaymentIntentStateMetadata>,

    /// A secret token unique to this payment intent.
    pub client_secret: Option<Secret<String>>,

    #[serde(with = "common_utils::custom_serde::iso8601::option", default)]
    pub created: Option<PrimitiveDateTime>,

    #[serde(with = "common_utils::custom_serde::iso8601::option", default)]
    pub modified_at: Option<PrimitiveDateTime>,

    pub currency: Option<api_enums::Currency>,

    /// Reference id of the customer (PII fields are intentionally excluded for platform listings).
    pub customer_id: Option<id_type::CustomerId>,

    /// Description of the payment.
    pub description: Option<String>,

    /// Order details associated with the payment.
    pub order_details: Option<Vec<pii::SecretSerdeValue>>,

    /// Connector used on the active attempt.
    pub connector: Option<String>,

    /// Payment method of the active attempt.
    pub payment_method: Option<api_enums::PaymentMethod>,

    /// Payment method type of the active attempt.
    pub payment_method_type: Option<api_enums::PaymentMethodType>,

    /// The business label of the profile under which this payment was processed.
    pub business_label: Option<String>,

    /// The business country of the profile under which this payment was processed.
    pub business_country: Option<api_enums::CountryAlpha2>,

    /// An optional sub-label for the business unit on the active attempt.
    pub business_sub_label: Option<String>,

    pub setup_future_usage: Option<api_enums::FutureUsage>,

    pub capture_method: Option<api_enums::CaptureMethod>,

    pub authentication_type: Option<api_enums::AuthenticationType>,

    /// Connector's transaction id for the active attempt.
    pub connector_transaction_id: Option<String>,

    /// Total number of payment attempts associated with this payment.
    pub attempt_count: i16,

    /// Identifier of the business profile under which this payment was created.
    pub profile_id: Option<id_type::ProfileId>,

    /// The merchant connector account id used on the active attempt.
    pub merchant_connector_id: Option<id_type::MerchantConnectorAccountId>,

    /// Merchant-supplied order reference id.
    pub merchant_order_reference_id: Option<String>,

    /// Merchant-supplied metadata.
    pub metadata: Option<serde_json::Value>,

    /// A human-readable error message from the active attempt, if the payment failed.
    pub error_message: Option<String>,

    /// Date time at which the payment was last updated.
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    pub updated: Option<PrimitiveDateTime>,

    /// Whether extended authorization is applied on this payment.
    pub extended_authorization_applied: Option<ExtendedAuthorizationAppliedBool>,

    /// Date time at which extended authorization was last applied.
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    pub extended_authorization_last_applied_at: Option<PrimitiveDateTime>,

    /// Date time after which this payment cannot be captured.
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    pub capture_before: Option<PrimitiveDateTime>,

    /// Method through which the card was discovered.
    pub card_discovery: Option<enums::CardDiscovery>,

    /// The category of a Merchant Initiated Transaction (MIT).
    pub mit_category: Option<api_enums::MitCategory>,

    /// The tokenization preference for the payment method.
    pub tokenization: Option<enums::Tokenization>,

    /// Whether 3ds challenge is forced.
    pub force_3ds_challenge: Option<bool>,

    /// Whether 3ds challenge is triggered.
    pub force_3ds_challenge_trigger: Option<bool>,

    /// Error code received from the issuer in case of failed payments.
    pub issuer_error_code: Option<String>,

    /// Error message received from the issuer in case of failed payments.
    pub issuer_error_message: Option<String>,

    /// Whether the redirection has to open in the iframe.
    pub is_iframe_redirection_enabled: Option<bool>,

    /// Indicates how the payment was initiated.
    pub payment_channel: Option<common_enums::PaymentChannel>,

    /// Whether partial authorization is allowed for this payment.
    pub enable_partial_authorization: Option<primitive_wrappers::EnablePartialAuthorizationBool>,

    /// Whether overcapture must be requested for this payment.
    pub enable_overcapture: Option<primitive_wrappers::EnableOvercaptureBool>,

    /// Whether overcapture is effectively enabled for this payment.
    pub is_overcapture_enabled: Option<primitive_wrappers::OvercaptureEnabledBool>,

    /// Card network response details (e.g. Visa/Mastercard advice codes).
    pub network_details: Option<NetworkDetails>,

    /// Whether this payment method is stored and previously used.
    pub is_stored_credential: Option<bool>,

    /// Whether extended authorization was requested for this payment.
    pub request_extended_authorization: Option<RequestExtendedAuthorizationBool>,

    /// Billing descriptor information for the payment.
    pub billing_descriptor: Option<common_types::payments::BillingDescriptor>,

    /// Information identifying partner and merchant details.
    pub partner_merchant_identifier_details:
        Option<common_types::payments::PartnerMerchantIdentifierDetails>,

    /// Installment selection confirmed by the customer for this payment.
    pub installment_data: Option<common_types::payments::InstallmentData>,

    /// A connector-specific identifier representing the stored payment instrument.
    pub sender_payment_instrument_id: Option<String>,

    /// Surcharge and tax-on-surcharge applied on the active attempt.
    pub surcharge_details: Option<PaymentSurchargeDetailsResponse>,

    /// Installment options available/selected for this payment.
    pub installment_options: Option<Vec<common_types::payments::InstallmentOption>>,
}

#[cfg(feature = "v1")]
#[derive(Clone, Debug, serde::Serialize)]
pub struct PlatformPaymentListResponse {
    /// The number of payments included in the current response.
    pub count: usize,
    /// The total number of payments matching the given constraints (ignores limit/offset).
    pub total_count: i64,
    /// The list of payment summaries across the platform's connected merchants.
    pub data: Vec<PlatformPaymentListItem>,
}

#[cfg(feature = "v2")]
#[derive(Clone, Debug, serde::Serialize, ToSchema)]
pub struct RecoveryPaymentListResponse {
    /// The number of payments included in the current response
    pub count: usize,
    /// The total number of available payments for given constraints
    pub total_count: i64,
    /// The list of payments response objects
    pub data: Vec<RecoveryPaymentsListResponseItem>,
}

#[derive(Setter, Clone, Default, Debug, PartialEq, serde::Serialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct IncrementalAuthorizationResponse {
    /// The unique identifier of authorization
    #[smithy(value_type = "String")]
    pub authorization_id: String,
    /// Amount the authorization has been made for
    #[schema(value_type = i64, example = 6540)]
    #[smithy(value_type = "i64")]
    pub amount: MinorUnit,
    #[schema(value_type= AuthorizationStatus)]
    #[smithy(value_type = "AuthorizationStatus")]
    /// The status of the authorization
    pub status: common_enums::AuthorizationStatus,
    /// Error code sent by the connector for authorization
    #[smithy(value_type = "Option<String>")]
    pub error_code: Option<String>,
    /// Error message sent by the connector for authorization
    #[smithy(value_type = "Option<String>")]
    pub error_message: Option<String>,
    /// Previously authorized amount for the payment
    #[smithy(value_type = "i64")]
    pub previously_authorized_amount: MinorUnit,
}

#[cfg(feature = "v1")]
#[derive(Clone, Debug, serde::Serialize)]
pub struct PaymentListResponseV2 {
    /// The number of payments included in the list for given constraints
    pub count: usize,
    /// The total number of available payments for given constraints
    pub total_count: i64,
    /// The list of payments response objects
    pub data: Vec<PaymentsResponse>,
}

#[cfg(feature = "v1")]
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct PaymentListFilterConstraints {
    /// Search text for scoped OpenSearch payment list search
    pub query: Option<String>,
    /// The identifier for payment
    pub payment_id: Option<id_type::PaymentId>,
    /// The identifier for business profile
    pub profile_id: Option<id_type::ProfileId>,
    /// The identifier for customer
    pub customer_id: Option<id_type::CustomerId>,
    /// The limit on the number of objects. The default limit is 10 and max limit is 20
    #[serde(default)]
    pub limit: common_utils::types::list::PageSize,
    /// The starting point within a list of objects
    #[serde(default)]
    pub offset: common_utils::types::list::PageOffset,
    /// The amount to filter payments list
    pub amount_filter: Option<AmountFilter>,
    /// The time range for which objects are needed. TimeRange has two fields start_time and end_time from which objects can be filtered as per required scenarios (created_at, time less than, greater than etc).
    #[serde(flatten)]
    pub time_range: Option<TimeRange>,
    /// The list of connectors to filter payments list
    pub connector: Option<Vec<api_enums::Connector>>,
    /// The list of currencies to filter payments list
    pub currency: Option<Vec<enums::Currency>>,
    /// The list of payment status to filter payments list
    pub status: Option<Vec<enums::IntentStatus>>,
    /// The list of payment methods to filter payments list
    pub payment_method: Option<Vec<enums::PaymentMethod>>,
    /// The list of payment method types to filter payments list
    pub payment_method_type: Option<Vec<enums::PaymentMethodType>>,
    /// The list of authentication types to filter payments list
    pub authentication_type: Option<Vec<enums::AuthenticationType>>,
    /// The list of merchant connector ids to filter payments list for selected label
    pub merchant_connector_id: Option<Vec<id_type::MerchantConnectorAccountId>>,
    /// The order in which payments list should be sorted
    #[serde(default)]
    pub order: Order,
    /// The List of all the card networks to filter payments list
    pub card_network: Option<Vec<enums::CardNetwork>>,
    /// The card last four digits to filter payments list
    pub card_last_4: Option<Vec<String>>,
    /// The active attempt ids to filter payments list
    pub active_attempt_id: Option<Vec<String>>,
    /// The card issuers to filter payments list
    pub card_issuer: Option<Vec<String>>,
    /// The routing approaches to filter payments list
    pub routing_approach: Option<Vec<api_enums::RoutingApproach>>,
    /// The refund statuses to filter sessionized payments list
    pub refunds_status: Option<Vec<String>>,
    /// The dispute statuses to filter sessionized payments list
    pub dispute_status: Option<Vec<String>>,
    /// The client sources to filter payments list
    pub client_source: Option<Vec<String>>,
    /// The client versions to filter payments list
    pub client_version: Option<Vec<String>>,
    /// Whether the payment succeeded on the first attempt. `true` maps to attempt_count = 1, `false` maps to attempt_count > 1.
    pub first_attempt: Option<Vec<bool>>,
    /// The identifier for merchant order reference id
    pub merchant_order_reference_id: Option<String>,
    /// Indicates the method by which a card is discovered during a payment
    pub card_discovery: Option<Vec<enums::CardDiscovery>>,
    /// The customer email to filter payments list
    pub customer_email: Option<Email>,
}

#[cfg(feature = "v1")]
impl PaymentListFilterConstraints {
    pub fn has_no_attempt_filters(&self) -> bool {
        self.connector.is_none()
            && self.payment_method.is_none()
            && self.payment_method_type.is_none()
            && self.authentication_type.is_none()
            && self.merchant_connector_id.is_none()
            && self.card_network.is_none()
            && self.card_last_4.is_none()
            && self.active_attempt_id.is_none()
            && self.card_issuer.is_none()
            && self.routing_approach.is_none()
            && self.refunds_status.is_none()
            && self.dispute_status.is_none()
            && self.client_source.is_none()
            && self.client_version.is_none()
            && self.first_attempt.is_none()
            && self.card_discovery.is_none()
    }
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct PaymentListFilters {
    /// The list of available connector filters
    pub connector: Vec<String>,
    /// The list of available currency filters
    pub currency: Vec<enums::Currency>,
    /// The list of available payment status filters
    pub status: Vec<enums::IntentStatus>,
    /// The list of available payment method filters
    pub payment_method: Vec<enums::PaymentMethod>,
    /// The list of available payment method types
    pub payment_method_type: Vec<enums::PaymentMethodType>,
    /// The list of available authentication types
    pub authentication_type: Vec<enums::AuthenticationType>,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct PaymentListFiltersV2 {
    /// The list of available connector filters
    pub connector: HashMap<String, Vec<MerchantConnectorInfo>>,
    /// The list of available currency filters
    pub currency: Vec<enums::Currency>,
    /// The list of available payment status filters
    pub status: Vec<enums::IntentStatus>,
    /// The list payment method and their corresponding types
    pub payment_method: HashMap<enums::PaymentMethod, HashSet<enums::PaymentMethodType>>,
    /// The list of available authentication types
    pub authentication_type: Vec<enums::AuthenticationType>,
    /// The list of available card networks
    pub card_network: Vec<enums::CardNetwork>,
    /// The list of available Card discovery methods
    pub card_discovery: Vec<enums::CardDiscovery>,
}

/// Available filter values for a platform payments list, aggregated across all of the
/// platform's connected merchants.
#[cfg(feature = "v1")]
#[derive(Clone, Debug, serde::Serialize)]
pub struct PlatformPaymentListFilters {
    /// The available connector filters, keyed by connector name
    pub connector: HashMap<String, Vec<MerchantConnectorInfo>>,
    /// The list of available currency filters
    pub currency: Vec<enums::Currency>,
    /// The list of available payment status filters
    pub status: Vec<enums::IntentStatus>,
    /// The available payment methods and their corresponding payment method types
    pub payment_method: HashMap<enums::PaymentMethod, HashSet<enums::PaymentMethodType>>,
    /// The list of available authentication types
    pub authentication_type: Vec<enums::AuthenticationType>,
    /// The list of available card networks
    pub card_network: Vec<enums::CardNetwork>,
    /// The list of available card discovery methods
    pub card_discovery: Vec<enums::CardDiscovery>,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct PaymentsAggregateResponse {
    /// The list of intent status with their count
    pub status_with_count: HashMap<enums::IntentStatus, i64>,
}

#[derive(
    Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct AmountFilter {
    /// The start amount to filter list of transactions which are greater than or equal to the start amount
    #[smithy(value_type = "Option<i64>")]
    pub start_amount: Option<i64>,
    /// The end amount to filter list of transactions which are less than or equal to the end amount
    #[smithy(value_type = "Option<i64>")]
    pub end_amount: Option<i64>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema)]
pub struct Order {
    /// The field to sort, such as Amount or Created etc.
    pub on: SortOn,
    /// The order in which to sort the items, either Ascending or Descending
    pub by: SortBy,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SortOn {
    /// Sort by the amount field
    Amount,
    /// Sort by the attempt_count field
    AttemptCount,
    /// Sort by the created_at field
    #[default]
    Created,
    /// Sort by the modified_at field
    Modified,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SortBy {
    /// Sort in ascending order
    Asc,
    /// Sort in descending order
    #[default]
    Desc,
}

#[derive(Setter, Clone, Default, Debug, PartialEq, serde::Serialize)]
pub struct VerifyResponse {
    pub verify_id: Option<id_type::PaymentId>,
    pub merchant_id: Option<id_type::MerchantId>,
    // pub status: enums::VerifyStatus,
    pub client_secret: Option<Secret<String>>,
    pub customer_id: Option<id_type::CustomerId>,
    pub email: Option<Email>,
    pub name: Option<Secret<String>>,
    pub phone: Option<Secret<String>>,
    pub mandate_id: Option<String>,
    #[auth_based]
    pub payment_method: Option<api_enums::PaymentMethod>,
    #[auth_based]
    pub payment_method_data: Option<PaymentMethodDataResponse>,
    pub payment_token: Option<String>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
}

#[derive(Default, Debug, serde::Deserialize, serde::Serialize)]
pub struct PaymentsRedirectionResponse {
    pub redirect_url: String,
}

pub struct MandateValidationFields {
    pub recurring_details: Option<RecurringDetails>,
    pub confirm: Option<bool>,
    pub customer_id: Option<id_type::CustomerId>,
    pub mandate_data: Option<MandateData>,
    pub setup_future_usage: Option<api_enums::FutureUsage>,
    pub off_session: Option<bool>,
}

#[cfg(feature = "v1")]
impl From<&PaymentsRequest> for MandateValidationFields {
    fn from(req: &PaymentsRequest) -> Self {
        let recurring_details = req
            .mandate_id
            .clone()
            .map(RecurringDetails::MandateId)
            .or(req.recurring_details.clone());

        Self {
            recurring_details,
            confirm: req.confirm,
            customer_id: req
                .customer
                .as_ref()
                .and_then(|customer_details| customer_details.id.as_ref())
                .or(req.customer_id.as_ref())
                .cloned(),
            mandate_data: req.mandate_data.clone(),
            setup_future_usage: req.setup_future_usage,
            off_session: req.off_session,
        }
    }
}

impl From<&VerifyRequest> for MandateValidationFields {
    fn from(req: &VerifyRequest) -> Self {
        Self {
            recurring_details: None,
            confirm: Some(true),
            customer_id: req.customer_id.clone(),
            mandate_data: req.mandate_data.clone(),
            off_session: req.off_session,
            setup_future_usage: req.setup_future_usage,
        }
    }
}

// #[cfg(all(feature = "v2", feature = "payment_v2"))]
// impl From<PaymentsSessionRequest> for PaymentsSessionResponse {
//     fn from(item: PaymentsSessionRequest) -> Self {
//         let client_secret: Secret<String, pii::ClientSecret> = Secret::new(item.client_secret);
//         Self {
//             session_token: vec![],
//             payment_id: item.payment_id,
//             client_secret,
//         }
//     }
// }

#[cfg(feature = "v1")]
impl From<PaymentsStartRequest> for PaymentsRequest {
    fn from(item: PaymentsStartRequest) -> Self {
        Self {
            payment_id: Some(PaymentIdType::PaymentIntentId(item.payment_id)),
            merchant_id: Some(item.merchant_id),
            ..Default::default()
        }
    }
}

impl From<AdditionalCardInfo> for CardResponse {
    fn from(card: AdditionalCardInfo) -> Self {
        Self {
            last4: card.last4,
            card_type: card.card_type,
            card_subtype: card.card_subtype,
            card_segment_type: card.card_segment_type,
            funding_source: card.funding_source,
            card_network: card.card_network,
            card_issuer: card.card_issuer,
            card_issuing_country: card.card_issuing_country,
            card_isin: card.card_isin,
            card_extended_bin: card.card_extended_bin,
            card_exp_month: card.card_exp_month,
            card_exp_year: card.card_exp_year,
            card_holder_name: card.card_holder_name,
            payment_checks: card.payment_checks,
            authentication_data: card.authentication_data,
            auth_code: card.auth_code,
        }
    }
}

impl From<AdditionalNetworkTokenInfo> for NetworkTokenResponse {
    fn from(network_token: AdditionalNetworkTokenInfo) -> Self {
        Self {
            last4: network_token.last4,
            token_isin: network_token.token_isin,
            card_type: network_token.card_type,
            card_network: network_token.card_network,
            card_issuer: network_token.card_issuer,
            card_issuing_country: network_token.card_issuing_country,
            token_exp_month: network_token.token_exp_month,
            token_exp_year: network_token.token_exp_year,
            card_holder_name: network_token.card_holder_name,
            par: network_token.par,
        }
    }
}

impl From<KlarnaSdkPaymentMethod> for PaylaterResponse {
    fn from(klarna_sdk: KlarnaSdkPaymentMethod) -> Self {
        Self {
            klarna_sdk: Some(KlarnaSdkPaymentMethodResponse {
                payment_type: klarna_sdk.payment_type,
            }),
        }
    }
}

impl From<AdditionalPaymentData> for PaymentMethodDataResponse {
    fn from(payment_method_data: AdditionalPaymentData) -> Self {
        match payment_method_data {
            AdditionalPaymentData::Card(card) => Self::Card(Box::new(CardResponse::from(*card))),
            AdditionalPaymentData::PayLater { klarna_sdk } => match klarna_sdk {
                Some(sdk) => Self::PayLater(Box::new(PaylaterResponse::from(sdk))),
                None => Self::PayLater(Box::new(PaylaterResponse { klarna_sdk: None })),
            },
            AdditionalPaymentData::Wallet {
                apple_pay,
                google_pay,
                samsung_pay,
                paypal,
            } => match (apple_pay, google_pay, samsung_pay, paypal) {
                (Some(apple_pay_pm), _, _, _) => Self::Wallet(Box::new(WalletResponse {
                    details: Some(WalletResponseData::ApplePay(Box::new(
                        WalletAdditionalDataForCard {
                            last4: Some(
                                apple_pay_pm
                                    .display_name
                                    .clone()
                                    .chars()
                                    .rev()
                                    .take(4)
                                    .collect::<String>()
                                    .chars()
                                    .rev()
                                    .collect::<String>(),
                            ),
                            card_network: Some(apple_pay_pm.network.clone()),
                            payment_method_data_type: Some(apple_pay_pm.pm_type.clone()),
                            card_exp_month: apple_pay_pm.card_exp_month,
                            card_exp_year: apple_pay_pm.card_exp_year,
                            auth_code: apple_pay_pm.auth_code,
                            email: None,
                            device_pan_bin: apple_pay_pm.device_pan_bin,
                            device_pan_extended_bin: apple_pay_pm.device_pan_extended_bin,
                            card_bin: apple_pay_pm.card_bin,
                            card_subtype: apple_pay_pm.card_subtype,
                            card_segment_type: apple_pay_pm.card_segment_type,
                            funding_source: apple_pay_pm.funding_source,
                            card_type: apple_pay_pm.card_type,
                            issuer_name: apple_pay_pm.issuer_name,
                            issuer_country: apple_pay_pm.issuer_country,
                            payment_checks: apple_pay_pm.payment_checks,
                        },
                    ))),
                })),
                (_, Some(google_pay_pm), _, _) => Self::Wallet(Box::new(WalletResponse {
                    details: Some(WalletResponseData::GooglePay(google_pay_pm)),
                })),
                (_, _, Some(samsung_pay_pm), _) => Self::Wallet(Box::new(WalletResponse {
                    details: Some(WalletResponseData::SamsungPay(samsung_pay_pm)),
                })),
                (_, _, _, Some(paypal_pm)) => Self::Wallet(Box::new(WalletResponse {
                    details: Some(WalletResponseData::Paypal(paypal_pm)),
                })),
                _ => Self::Wallet(Box::new(WalletResponse { details: None })),
            },
            AdditionalPaymentData::BankRedirect {
                bank_name,
                details,
                interac,
            } => Self::BankRedirect(Box::new(BankRedirectResponse {
                bank_name,
                details,
                interac,
            })),
            AdditionalPaymentData::Crypto { details } => {
                Self::Crypto(Box::new(CryptoResponse { details }))
            }
            AdditionalPaymentData::BankDebit { details } => {
                Self::BankDebit(Box::new(BankDebitResponse { details }))
            }
            AdditionalPaymentData::MandatePayment {} => Self::MandatePayment {},
            AdditionalPaymentData::Reward {} => Self::Reward {},
            AdditionalPaymentData::RealTimePayment { details } => {
                Self::RealTimePayment(Box::new(RealTimePaymentDataResponse { details }))
            }
            AdditionalPaymentData::Upi { details } => Self::Upi(Box::new(UpiResponse { details })),
            AdditionalPaymentData::BankTransfer { details } => {
                Self::BankTransfer(Box::new(BankTransferResponse { details }))
            }
            AdditionalPaymentData::Voucher { details } => {
                Self::Voucher(Box::new(VoucherResponse { details }))
            }
            AdditionalPaymentData::GiftCard { details } => {
                Self::GiftCard(Box::new(GiftCardResponse { details }))
            }
            AdditionalPaymentData::CardRedirect { details } => {
                Self::CardRedirect(Box::new(CardRedirectResponse { details }))
            }
            AdditionalPaymentData::CardToken { details } => {
                Self::CardToken(Box::new(CardTokenResponse { details }))
            }
            AdditionalPaymentData::OpenBanking { details } => {
                Self::OpenBanking(Box::new(OpenBankingResponse { details }))
            }
            AdditionalPaymentData::MobilePayment { details } => {
                Self::MobilePayment(Box::new(MobilePaymentResponse { details }))
            }
            AdditionalPaymentData::NetworkToken(network_token) => {
                Self::NetworkToken(Box::new(NetworkTokenResponse::from(*network_token)))
            }
        }
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct PgRedirectResponse {
    pub payment_id: id_type::PaymentId,
    pub status: api_enums::IntentStatus,
    pub gateway_id: String,
    pub customer_id: Option<id_type::CustomerId>,
    pub amount: Option<MinorUnit>,
}

#[cfg(feature = "v1")]
#[derive(Debug, serde::Serialize, PartialEq, Eq, serde::Deserialize)]
pub struct RedirectionResponse {
    pub return_url: String,
    pub params: Vec<(String, Secret<String>)>,
    pub return_url_with_query_params: Secret<String>,
    pub http_method: String,
    pub headers: Vec<(String, String)>,
}

#[cfg(feature = "v2")]
#[derive(Debug, serde::Serialize, PartialEq, Eq, serde::Deserialize)]
pub struct RedirectionResponse {
    pub return_url_with_query_params: Secret<String>,
}

#[derive(Debug, serde::Deserialize)]
pub struct PaymentsResponseForm {
    pub transaction_id: String,
    // pub transaction_reference_id: String,
    pub merchant_id: id_type::MerchantId,
    pub order_id: String,
}

#[cfg(feature = "v1")]
#[derive(Default, Debug, serde::Deserialize, serde::Serialize, Clone, ToSchema)]
pub struct PaymentsRetrieveRequest {
    /// The type of ID (ex: payment intent id, payment attempt id or connector txn id)
    #[schema(value_type = String)]
    pub resource_id: PaymentIdType,
    /// The identifier for the Merchant Account.
    #[schema(value_type = Option<String>)]
    pub merchant_id: Option<id_type::MerchantId>,
    /// Decider to enable or disable the connector call for retrieve request
    pub force_sync: bool,
    /// Optional query parameters that might be specific to a connector or flow, passed through during the retrieve operation. Use with caution and refer to specific connector documentation if applicable.
    pub param: Option<String>,
    /// Optionally specifies the connector to be used for a 'force_sync' retrieve operation. If provided, Hyperswitch will attempt to sync the payment status from this specific connector.
    pub connector: Option<String>,
    /// Merchant connector details used to make payments.
    #[schema(value_type = Option<MerchantConnectorDetailsWrap>)]
    pub merchant_connector_details: Option<admin::MerchantConnectorDetailsWrap>,
    /// This is a token which expires after 15 minutes, used from the client to authenticate and create sessions from the SDK
    pub client_secret: Option<String>,
    /// If enabled provides list of captures linked to latest attempt
    pub expand_captures: Option<bool>,
    /// If enabled provides list of attempts linked to payment intent
    pub expand_attempts: Option<bool>,
    /// If enabled, provides whole connector response
    pub all_keys_required: Option<bool>,
}

/// Percentage value used to represent the discount applied on an item.
pub type DiscountPercentage = Percentage<DISCOUNT_PERCENTAGE_PRECISION_LENGTH>;

pub type VatPercentage = ScalarPercentage<DISCOUNT_PERCENTAGE_PRECISION_LENGTH>;

#[derive(
    Debug, Default, PartialEq, serde::Deserialize, serde::Serialize, Clone, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct OrderDetailsWithAmount {
    /// Name of the product that is being purchased
    #[schema(max_length = 255, example = "shirt")]
    #[smithy(value_type = "String")]
    pub product_name: String,
    /// The quantity of the product to be purchased
    #[schema(example = 1)]
    #[smithy(value_type = "u16")]
    pub quantity: u16,
    /// The price of one unit of the item, in the smallest currency unit.
    #[schema(value_type = i64)]
    #[smithy(value_type = "i64")]
    pub amount: MinorUnit,
    /// The tax rate for the item. It's passed to the processor unchanged, so use the format your processor expects.
    #[smithy(value_type = "Option<f64>")]
    pub tax_rate: Option<f64>,
    /// The total tax for the item, in the smallest currency unit.
    #[schema(value_type = Option<i64>)]
    #[smithy(value_type = "Option<i64>")]
    pub total_tax_amount: Option<MinorUnit>,
    /// Whether the item needs to be shipped.
    #[smithy(value_type = "Option<bool>")]
    pub requires_shipping: Option<bool>,
    /// The URL of the product's image.
    #[smithy(value_type = "Option<String>")]
    pub product_img_link: Option<String>,
    /// ID of the product that is being purchased
    #[smithy(value_type = "Option<String>")]
    pub product_id: Option<String>,
    /// Category of the product that is being purchased
    #[smithy(value_type = "Option<String>")]
    pub category: Option<String>,
    /// Sub category of the product that is being purchased
    #[smithy(value_type = "Option<String>")]
    pub sub_category: Option<String>,
    /// Brand of the product that is being purchased
    #[smithy(value_type = "Option<String>")]
    pub brand: Option<String>,
    /// Type of the product that is being purchased
    pub product_type: Option<ProductType>,
    /// The product's tax code.
    #[smithy(value_type = "Option<String>")]
    pub product_tax_code: Option<String>,
    /// A description of the item.
    #[smithy(value_type = "Option<String>")]
    pub description: Option<String>,
    /// Stock Keeping Unit (SKU) or the item identifier for this item.
    #[smithy(value_type = "Option<String>")]
    pub sku: Option<String>,
    /// Universal Product Code for the item.
    #[smithy(value_type = "Option<String>")]
    pub upc: Option<String>,
    /// Code describing a commodity or a group of commodities pertaining to goods classification.
    #[smithy(value_type = "Option<String>")]
    pub commodity_code: Option<String>,
    /// Unit of measure used for the item quantity.
    #[smithy(value_type = "Option<String>")]
    pub unit_of_measure: Option<String>,
    /// The total amount for the item, in the smallest currency unit.
    #[schema(value_type = Option<i64>)]
    #[smithy(value_type = "Option<i64>")]
    pub total_amount: Option<MinorUnit>, // total_amount,
    /// Discount name applied to this item.
    #[smithy(value_type = "Option<String>")]
    pub discount_name: Option<String>,
    /// Discount amount applied to this item.
    #[schema(value_type = Option<i64>)]
    #[smithy(value_type = "Option<i64>")]
    pub unit_discount_amount: Option<MinorUnit>,
    /// Discount percentage applied to this item.
    #[schema(value_type = Option<Percentage<DISCOUNT_PERCENTAGE_PRECISION_LENGTH>>)]
    #[smithy(value_type = "Option<Percentage<DISCOUNT_PERCENTAGE_PRECISION_LENGTH>>")]
    pub discount_percentage: Option<DiscountPercentage>,
    /// Discount type applied to this item.
    #[smithy(value_type = "Option<String>")]
    pub discount_type: Option<String>,
}

impl hyperswitch_masking::SerializableSecret for OrderDetailsWithAmount {}

#[derive(
    Default,
    Debug,
    Eq,
    PartialEq,
    serde::Deserialize,
    serde::Serialize,
    Clone,
    ToSchema,
    SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
/// The data the customer was redirected back with, passed to the processor to complete the payment.
pub struct RedirectResponse {
    /// The query parameters the customer was redirected back with.
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub param: Option<Secret<String>>,
    /// The JSON body the customer was redirected back with.
    #[schema(value_type = Option<Object>)]
    #[smithy(value_type = "Option<Object>")]
    pub json_payload: Option<pii::SecretSerdeValue>,
}

#[cfg(feature = "v2")]
#[derive(Debug, serde::Deserialize, serde::Serialize, Clone, ToSchema)]
pub struct PaymentsSessionRequest {}

#[cfg(feature = "v1")]
#[derive(Debug, serde::Deserialize, serde::Serialize, Clone, ToSchema)]
pub struct PaymentsSessionRequest {
    /// The identifier for the payment
    #[schema(value_type = String)]
    pub payment_id: id_type::PaymentId,
    /// This is a token which expires after 15 minutes, used from the client to authenticate and create sessions from the SDK
    pub client_secret: Option<String>,
    /// The list of the supported wallets
    #[schema(value_type = Vec<PaymentMethodType>)]
    pub wallets: Vec<api_enums::PaymentMethodType>,
    /// Merchant connector details used to make payments.
    #[schema(value_type = Option<MerchantConnectorDetailsWrap>)]
    pub merchant_connector_details: Option<admin::MerchantConnectorDetailsWrap>,
}

#[derive(Debug, serde::Deserialize, serde::Serialize, Clone, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PaymentsUpdateMetadataRequest {
    /// The unique identifier for the payment
    #[serde(skip_deserializing)]
    #[schema(value_type = String)]
    pub payment_id: id_type::PaymentId,
    /// Metadata is useful for storing additional, unstructured information on an object.
    #[schema(value_type = Object, example = r#"{ "udf1": "some-value", "udf2": "some-value" }"#)]
    pub metadata: Option<untrusted_input::SecretUntrustedJson>,
    /// Additional data that Hyperswitch may need for features the merchant has requested. Deprecated: use the payments update API to change it instead.
    #[schema(value_type = Option<FeatureMetadata>, deprecated)]
    pub feature_metadata: Option<FeatureMetadata>,
}

#[derive(Debug, serde::Serialize, Clone, ToSchema)]
pub struct PaymentsUpdateMetadataResponse {
    /// The identifier for the payment
    #[schema(value_type = String)]
    pub payment_id: id_type::PaymentId,
    /// Metadata is useful for storing additional, unstructured information on an object.
    #[schema(value_type = Option<Object>, example = r#"{ "udf1": "some-value", "udf2": "some-value" }"#)]
    pub metadata: Option<pii::SecretSerdeValue>,
    /// The status of the payment intent after the metadata update. Deprecated because a metadata update doesn't change the status, and the field might confuse integrators.
    #[schema(value_type = Option<IntentStatus>, example = "failed", default = "requires_confirmation", deprecated)]
    pub status: Option<api_enums::IntentStatus>,
    /// Additional data that Hyperswitch may need to enable specific features. Deprecated: use the payments update API to change it instead.
    #[deprecated(note = "feature_metadata update will be done via the /update api from now on")]
    #[schema(value_type = Option<FeatureMetadata>)]
    pub feature_metadata: Option<FeatureMetadata>,
}

#[derive(Debug, serde::Deserialize, serde::Serialize, Clone, ToSchema)]
pub struct PaymentsPostSessionTokensRequest {
    /// The unique identifier for the payment
    #[serde(skip_deserializing)]
    #[schema(value_type = String)]
    pub payment_id: id_type::PaymentId,
    /// It's a token used for client side verification.
    #[schema(value_type = Option<String>)]
    pub client_secret: Option<Secret<String>>,
    /// Payment method type
    #[schema(value_type = PaymentMethodType)]
    pub payment_method_type: api_enums::PaymentMethodType,
    /// The payment method that is to be used for the payment
    #[schema(value_type = PaymentMethod, example = "card")]
    pub payment_method: api_enums::PaymentMethod,
}

#[derive(Debug, serde::Serialize, Clone, ToSchema)]
pub struct PaymentsPostSessionTokensResponse {
    /// The identifier for the payment
    #[schema(value_type = String)]
    pub payment_id: id_type::PaymentId,
    /// Additional information required for redirection
    pub next_action: Option<NextActionData>,
    #[schema(value_type = IntentStatus, example = "failed", default = "requires_confirmation")]
    pub status: api_enums::IntentStatus,
}

#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, ToSchema)]
pub struct PaymentsDynamicTaxCalculationRequest {
    /// The unique identifier for the payment
    #[serde(skip_deserializing)]
    #[schema(value_type = String)]
    pub payment_id: id_type::PaymentId,
    /// The shipping address for the payment
    pub shipping: Address,
    /// The payment's client secret.
    #[schema(value_type = Option<String>)]
    pub client_secret: Option<Secret<String>>,
    /// Payment method type
    #[schema(value_type = PaymentMethodType)]
    pub payment_method_type: api_enums::PaymentMethodType,
    /// Session Id
    pub session_id: Option<String>,
}

#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, ToSchema)]
pub struct PaymentsDynamicTaxCalculationResponse {
    /// The identifier for the payment
    #[schema(value_type = String)]
    pub payment_id: id_type::PaymentId,
    /// net amount = amount + order_tax_amount + shipping_cost
    pub net_amount: MinorUnit,
    /// order tax amount calculated by tax connectors
    pub order_tax_amount: Option<MinorUnit>,
    /// shipping cost for the order
    pub shipping_cost: Option<MinorUnit>,
    /// amount in Base Unit display format
    pub display_amount: DisplayAmountOnSdk,
}

#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, ToSchema)]
pub struct DisplayAmountOnSdk {
    /// net amount = amount + order_tax_amount + shipping_cost
    #[schema(value_type = String)]
    pub net_amount: StringMajorUnit,
    /// order tax amount calculated by tax connectors
    #[schema(value_type = String)]
    pub order_tax_amount: Option<StringMajorUnit>,
    /// shipping cost for the order
    #[schema(value_type = String)]
    pub shipping_cost: Option<StringMajorUnit>,
}

/// The card settings passed to Google Pay, such as the allowed networks and authentication methods.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct GpayAllowedMethodsParameters {
    /// The list of allowed auth methods (ex: 3DS, No3DS, PAN_ONLY etc)
    #[smithy(value_type = "Vec<String>")]
    pub allowed_auth_methods: Vec<String>,
    /// The list of allowed card networks (ex: AMEX,JCB etc)
    #[smithy(value_type = "Vec<String>")]
    pub allowed_card_networks: Vec<String>,
    /// Whether to ask the customer for a billing address.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[smithy(value_type = "Option<bool>")]
    pub billing_address_required: Option<bool>,
    /// Billing address parameters
    #[serde(skip_serializing_if = "Option::is_none")]
    #[smithy(value_type = "Option<GpayBillingAddressParameters>")]
    pub billing_address_parameters: Option<GpayBillingAddressParameters>,
    /// Whether assurance details are required
    #[serde(skip_serializing_if = "Option::is_none")]
    #[smithy(value_type = "Option<bool>")]
    pub assurance_details_required: Option<bool>,
    /// Set to false if you don't want to allow credit cards
    #[serde(skip_serializing_if = "Option::is_none")]
    #[smithy(value_type = "Option<bool>")]
    pub allow_credit_cards: Option<bool>,
}

/// The billing address settings passed to Google Pay.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct GpayBillingAddressParameters {
    /// Is billing phone number required
    #[smithy(value_type = "bool")]
    pub phone_number_required: bool,
    /// Billing address format
    #[smithy(value_type = "GpayBillingAddressFormat")]
    pub format: GpayBillingAddressFormat,
}

/// How much of the billing address Google Pay returns: `FULL` or `MIN`.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum GpayBillingAddressFormat {
    FULL,
    MIN,
}

/// The gateway settings Google Pay uses to create the payment token.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct GpayTokenParameters {
    /// The name of the connector.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[smithy(value_type = "Option<String>")]
    pub gateway: Option<String>,
    /// The merchant ID registered in the connector associated
    #[serde(skip_serializing_if = "Option::is_none")]
    #[smithy(value_type = "Option<String>")]
    pub gateway_merchant_id: Option<String>,
    /// The Stripe API version, when Stripe is the gateway.
    #[serde(skip_serializing_if = "Option::is_none", rename = "stripe:version")]
    #[smithy(value_type = "Option<String>")]
    pub stripe_version: Option<String>,
    /// Your Stripe publishable key, when Stripe is the gateway.
    #[serde(
        skip_serializing_if = "Option::is_none",
        rename = "stripe:publishableKey"
    )]
    #[smithy(value_type = "Option<String>")]
    pub stripe_publishable_key: Option<String>,
    /// The protocol version for encryption
    #[serde(skip_serializing_if = "Option::is_none")]
    #[smithy(value_type = "Option<String>")]
    pub protocol_version: Option<String>,
    /// The public key provided by the merchant
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub public_key: Option<Secret<String>>,
}

/// The tokenization type sent to the Google Pay SDK.
///
/// Unlike [`GooglePayTokenizationType`], this holds only the values Google itself understands:
/// the Hyperswitch-internal `INTERNAL_GATEWAY` marker is resolved into `PAYMENT_GATEWAY` during
/// the session flow before this is built, so it can never leak into an SDK response.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    ToSchema,
    strum::Display,
    strum::EnumString,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[strum(serialize_all = "SCREAMING_SNAKE_CASE")]
pub enum GooglePayTokenizationSpecificationType {
    PaymentGateway,
    Direct,
}

/// Resolves the caller-facing [`GooglePayTokenizationType`] into the SDK-side equivalent.
///
/// `INTERNAL_GATEWAY` is not a tokenization type Google understands: sessions served through it
/// go through Hyperswitch's own registered gateway, which the SDK knows as `PAYMENT_GATEWAY`.
impl From<GooglePayTokenizationType> for GooglePayTokenizationSpecificationType {
    fn from(tokenization_type: GooglePayTokenizationType) -> Self {
        match tokenization_type {
            GooglePayTokenizationType::Direct => Self::Direct,
            GooglePayTokenizationType::PaymentGateway
            | GooglePayTokenizationType::InternalGateway => Self::PaymentGateway,
        }
    }
}

/// How Google Pay tokenizes the card.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct GpayTokenizationSpecification {
    /// The token specification type(ex: PAYMENT_GATEWAY)
    #[serde(rename = "type")]
    #[smithy(value_type = "GooglePayTokenizationSpecificationType")]
    pub token_specification_type: GooglePayTokenizationSpecificationType,
    /// The parameters for the token specification Google Pay
    #[smithy(value_type = "GpayTokenParameters")]
    pub parameters: GpayTokenParameters,
}

#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct GpayAllowedPaymentMethods {
    /// The payment method type, as Google Pay reports it.
    #[serde(rename = "type")]
    #[smithy(value_type = "String")]
    pub payment_method_type: String,
    /// The parameters Google Pay requires
    #[smithy(value_type = "GpayAllowedMethodsParameters")]
    pub parameters: GpayAllowedMethodsParameters,
    /// The tokenization specification for Google Pay
    #[smithy(value_type = "GpayTokenizationSpecification")]
    pub tokenization_specification: GpayTokenizationSpecification,
}

/// The amount and currency shown in Google Pay.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct GpayTransactionInfo {
    /// The country code
    #[schema(value_type = CountryAlpha2, example = "US")]
    #[smithy(value_type = "CountryAlpha2")]
    pub country_code: api_enums::CountryAlpha2,
    /// The currency code
    #[schema(value_type = Currency, example = "USD")]
    #[smithy(value_type = "Currency")]
    pub currency_code: api_enums::Currency,
    /// The total price status (ex: 'FINAL')
    #[smithy(value_type = "String")]
    pub total_price_status: String,
    /// The total price, in major units, for example `38.02`.
    #[schema(value_type = String, example = "38.02")]
    #[smithy(value_type = "String")]
    pub total_price: StringMajorUnit,
}

/// The merchant details shown in Google Pay.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct GpayMerchantInfo {
    /// The merchant Identifier that needs to be passed while invoking Gpay SDK
    #[serde(skip_serializing_if = "Option::is_none")]
    #[smithy(value_type = "Option<String>")]
    pub merchant_id: Option<String>,
    /// The name of the merchant that needs to be displayed on Gpay PopUp
    #[smithy(value_type = "String")]
    pub merchant_name: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct GpayMetaData {
    pub merchant_info: GpayMerchantInfo,
    pub allowed_payment_methods: Vec<GpayAllowedPaymentMethods>,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct GooglePayDetailsWrapper {
    #[serde(flatten)]
    pub data: Option<GpayMetaData>,
    support_predecrypted_token: Option<bool>,
}
impl GooglePayDetailsWrapper {
    pub fn is_predecrypted_token_supported(&self) -> bool {
        self.support_predecrypted_token.unwrap_or(false)
    }

    pub fn google_pay_accepts_decrypted_token(
        &self,
        wallet_details: Option<&GooglePayWalletDetails>,
    ) -> bool {
        self.is_predecrypted_token_supported()
            || wallet_details.is_some_and(|details| {
                let GooglePayProviderDetails::GooglePayMerchantDetails(details) =
                    &details.google_pay.provider_details;
                let specification = &details.merchant_info.tokenization_specification;
                match specification.tokenization_type {
                    GooglePayTokenizationType::InternalGateway => true,
                    GooglePayTokenizationType::Direct => {
                        specification.parameters.private_key.is_some()
                    }
                    GooglePayTokenizationType::PaymentGateway => false,
                }
            })
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct GpaySessionTokenData {
    pub google_pay: GooglePayDetailsWrapper,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PazeSessionTokenData {
    #[serde(rename = "paze")]
    pub data: PazeMetadata,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PazeMetadata {
    pub client_id: String,
    pub client_name: String,
    pub client_profile_id: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SamsungPayCombinedMetadata {
    // This is to support the Samsung Pay decryption flow with application credentials,
    // where the private key, certificates, or any other information required for decryption
    // will be obtained from the application configuration.
    ApplicationCredentials(SamsungPayApplicationCredentials),
    MerchantCredentials(SamsungPayMerchantCredentials),
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SamsungPaySessionTokenData {
    #[serde(rename = "samsung_pay")]
    pub data: SamsungPayCombinedMetadata,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SamsungPayMerchantCredentials {
    pub service_id: String,
    pub merchant_display_name: String,
    pub merchant_business_country: api_enums::CountryAlpha2,
    pub allowed_brands: Vec<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SamsungPayApplicationCredentials {
    pub merchant_display_name: String,
    pub merchant_business_country: api_enums::CountryAlpha2,
    pub allowed_brands: Vec<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PaypalSdkMetaData {
    pub client_id: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PaypalSdkSessionTokenData {
    #[serde(rename = "paypal_sdk")]
    pub data: PaypalSdkMetaData,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplepaySessionRequest {
    pub merchant_identifier: String,
    pub display_name: String,
    pub initiative: String,
    pub initiative_context: String,
}

/// Some connectors like Apple Pay, Airwallex and Noon might require some additional information, find specific details in the child attributes below.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct ConnectorMetadata {
    #[smithy(value_type = "Option<ApplepayConnectorMetadataRequest>")]
    pub apple_pay: Option<ApplepayConnectorMetadataRequest>,
    #[smithy(value_type = "Option<AirwallexData>")]
    pub airwallex: Option<AirwallexData>,
    #[smithy(value_type = "Option<NoonData>")]
    pub noon: Option<NoonData>,
    #[smithy(value_type = "Option<BraintreeData>")]
    pub braintree: Option<BraintreeData>,
    #[smithy(value_type = "Option<AdyenConnectorMetadata>")]
    pub adyen: Option<AdyenConnectorMetadata>,
    #[smithy(value_type = "Option<PeachpaymentsData>")]
    pub peachpayments: Option<PeachpaymentsData>,
    #[smithy(value_type = "Option<SantanderData>")]
    pub santander: Option<SantanderConnectorMetadataData>,
    #[smithy(value_type = "Option<PaypalConnectorMetadata>")]
    pub paypal: Option<PaypalConnectorMetadata>,
    #[smithy(value_type = "Option<WorldpayxmlData>")]
    pub worldpayxml: Option<WorldpayxmlData>,
    #[smithy(value_type = "Option<WorldpayraftConnectorMetadata>")]
    pub worldpayraft: Option<WorldpayraftConnectorMetadata>,
    #[smithy(value_type = "Option<CheckoutData>")]
    pub checkout: Option<CheckoutData>,
    #[smithy(value_type = "Option<StripeConnectorMetadata>")]
    pub stripe: Option<StripeConnectorMetadata>,
    #[smithy(value_type = "Option<JpmorganConnectorMetadata>")]
    pub jpmorgan: Option<JpmorganConnectorMetadata>,
    #[smithy(value_type = "Option<RapydConnectorMetadata>")]
    pub rapyd: Option<RapydConnectorMetadata>,
}

/// Rapyd-specific metadata supplied with a payment request.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct RapydConnectorMetadata {
    /// Destination wallet sent as ewallet in the Rapyd payment request.
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub ewallet: Option<Secret<String>>,
}

/// JPMorgan-specific metadata supplied with a payment request.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct JpmorganConnectorMetadata {
    /// Request an SCA exemption for a subsequent MIT whose initial CIT completed 3D Secure.
    #[smithy(value_type = "Option<bool>")]
    pub request_sca_exemption: Option<bool>,
}

/// PayPal-specific metadata supplied with a payment request.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct PaypalConnectorMetadata {
    /// FraudNet session identifier sent in the PAYPAL-CLIENT-METADATA-ID request header.
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub paypal_client_metadata_id: Option<Secret<String>>,
}

/// Stripe-specific details for this payment.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct StripeConnectorMetadata {
    /// For MIT (merchant-initiated) payments: when true, Stripe fails the payment outright
    /// instead of returning a `requires_action` status, since there's no customer present to
    /// complete additional authentication.
    #[smithy(value_type = "Option<bool>")]
    pub error_on_requires_action: Option<bool>,
}

/// Merchant-supplied data forwarded to Worldpay RAFT's UserDefinedData.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
#[serde(deny_unknown_fields)]
pub struct WorldpayraftConnectorMetadata {
    /// Worldpay RAFT UserData1. Maximum length: 35 characters.
    #[schema(max_length = 35)]
    #[smithy(value_type = "Option<String>")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_data1: Option<String>,
    /// Worldpay RAFT UserData2. Maximum length: 20 characters.
    #[schema(max_length = 20)]
    #[smithy(value_type = "Option<String>")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_data2: Option<String>,
    /// Worldpay RAFT UserData3. Maximum length: 20 characters.
    #[schema(max_length = 20)]
    #[smithy(value_type = "Option<String>")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_data3: Option<String>,
}

/// Checkout.com-specific details for this payment.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
#[serde(deny_unknown_fields)]
pub struct CheckoutData {
    /// Purpose of Payment. Required for AFT.
    #[schema(value_type = Option<String>, example = "wallet top-up")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub purpose_of_payment: Option<String>,
}

/// Worldpay (XML)-specific details for this payment. Required for account funding transactions (AFT).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
#[serde(deny_unknown_fields)]
pub struct WorldpayxmlData {
    /// Funding Transfer Type. Required for AFT.
    #[schema(value_type = Option<WorldpayxmlFundingTransactionType>, example = "account_to_account")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub funding_transaction_type: Option<WorldpayxmlFundingTransactionType>,
    /// Purpose of Payment. Required for AFT.
    #[schema(value_type = Option<WorldpayxmlPaymentPurpose>, example = "savings")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payment_purpose: Option<WorldpayxmlPaymentPurpose>,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
#[serde(rename_all = "snake_case")]
/// The type of account funding transaction (AFT). Required for AFT payments through Worldpay (XML).
pub enum WorldpayxmlFundingTransactionType {
    CreditCardBillRepayment,
    GiftCardPurchase,
    GiftCardPurchaseForAnother,
    NonReloadablePrepaidCard,
    ReloadablePrepaidCardOrAccount,
    GamingChipsPurchase,
    GamingStoredValueWallet,
    GamingStagedDigitalWallet,
    LiquidAndCryptoAssetsPurchase,
    LiquidAndCryptoStoredValueWalletLoad,
    StoredValueDigitalWalletLoad,
    StoredValueDigitalWalletLoadNonSecurities,
    SecuritiesStoredValueDigitalWalletLoad,
    SecuritiesStagedDigitalWalletLoad,
    SingleMerchantWalletLoad,
    DebitCardLoad,
    TransferToOwnDebitAccount,
    FundsTransferMeToMe,
    AccountToAccount,
    BackToBackP2pWithoutWallet,
    BackToBackP2pWithWallet,
    AgentCashOut,
    StagedDigitalWalletLoad,
    StagedDigitalWalletPurchase,
    BackToBackCardPurchase,
    PayrollDisbursementFunding,
    BusinessToConsumerDisbursement,
    BusinessToBusinessInvoicePayment,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
#[serde(rename_all = "snake_case")]
/// The purpose of the payment. Required for account funding transactions (AFT) through Worldpay (XML).
pub enum WorldpayxmlPaymentPurpose {
    FamilySupport,
    RegularLabourTransfers,
    TravelAndTourism,
    Education,
    HospitalisationAndMedicalTreatment,
    EmergencyNeed,
    Savings,
    Gifts,
    Other,
    Salary,
    CrowdLending,
    CryptoCurrency,
    HighRiskSecurities,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
#[serde(rename_all = "snake_case")]
/// Processor-specific details returned for this payment.
pub enum ConnectorMetadataResponse {
    #[schema(title = "Santander")]
    Santander(SantanderData),
    #[schema(title = "Revolv3")]
    Revolv3(Revolv3Data),
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
/// Revolv3-specific details returned for this payment.
pub struct Revolv3Data {
    /// Name of the downstream processor Revolv3 routed the payment to.
    #[schema(value_type = Option<String>, example = "Paysafe")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub processor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
#[serde(deny_unknown_fields)]
/// Santander-specific details returned for this payment.
pub struct SantanderData {
    /// The end-to-end ID Santander returned for the payment.
    #[schema(value_type = Option<String>, example = "E9040088820260710172800044983797")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_to_end_id: Option<String>,
    #[schema(value_type = Option<SantanderJourneyName>, example = "journey_1")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub journey_name: Option<SantanderJourneyName>,
    /// Actual timestamp when the payment was completed, as reported by Santander.
    #[schema(value_type = Option<PrimitiveDateTime>, example = "2025-07-20T14:35:00Z")]
    #[serde(
        skip_serializing_if = "Option::is_none",
        with = "common_utils::custom_serde::iso8601::option"
    )]
    pub paid_at: Option<PrimitiveDateTime>,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
/// The Pix Automático journey Santander used for this payment.
pub enum SantanderJourneyName {
    #[serde(rename = "journey_1")]
    // PixAutomaticoPush payment method type for zero-amount payments.
    Journey1,
    #[serde(rename = "journey_2")]
    // PixAutomaticoQr payment method type for zero-amount payments.
    Journey2,
    #[serde(rename = "journey_3")]
    // PixAutomaticoQr payment method type for non-zero payments with immediate QR expiry.
    Journey3,
    #[serde(rename = "journey_4")]
    // PixAutomaticoQr payment method type for non-zero payments with scheduled QR expiry.
    Journey4,
    #[serde(rename = "awaiting_definition")]
    // Journey could not be determined from the connector response.
    AwaitingDefinition,
}

impl ConnectorMetadata {
    pub fn from_value(
        value: pii::SecretSerdeValue,
    ) -> common_utils::errors::CustomResult<Self, common_utils::errors::ParsingError> {
        value
            .parse_value::<Self>("ConnectorMetadata")
            .change_context(common_utils::errors::ParsingError::StructParseFailure(
                "Metadata",
            ))
    }
    pub fn get_apple_pay_certificates(self) -> Option<(Secret<String>, Secret<String>)> {
        self.apple_pay.and_then(|applepay_metadata| {
            applepay_metadata
                .session_token_data
                .map(|session_token_data| {
                    let SessionTokenInfo {
                        certificate,
                        certificate_keys,
                        ..
                    } = session_token_data;
                    (certificate, certificate_keys)
                })
        })
    }
}

/// Airwallex-specific details for this payment.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct AirwallexData {
    /// Additional data for Airwallex.
    #[smithy(value_type = "Option<String>")]
    payload: Option<String>,
}
/// Noon-specific details for this payment.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct NoonData {
    /// Information about the order category that merchant wants to specify at connector level. (e.g. In Noon Payments it can take values like "pay", "food", or any other custom string set by the merchant in Noon's Dashboard)
    #[smithy(value_type = "Option<String>")]
    pub order_category: Option<String>,
}

/// Braintree-specific details for this payment.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct BraintreeData {
    /// Information about the merchant_account_id that merchant wants to specify at connector level.
    #[schema(value_type = String)]
    #[smithy(value_type = "String")]
    pub merchant_account_id: Option<Secret<String>>,
    /// Information about the merchant_config_currency that merchant wants to specify at connector level.
    #[schema(value_type = String)]
    #[smithy(value_type = "String")]
    pub merchant_config_currency: Option<api_enums::Currency>,
}

/// Datatrans multi-currency processing (multi-currency processing) details supplied by the merchant.
///
/// `amount`/`currency` here describe the **merchant settlement leg** — what Planet pays out to
/// the merchant. The payment's own `amount`/`currency` remain the **customer-facing leg**, i.e.
/// what the shopper saw at checkout and is charged. Hyperswitch never recomputes either leg; the
/// merchant is the source of truth for both.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct MultiCurrencyProcessingData {
    /// The merchant settlement currency, i.e. the currency the merchant is paid out in.
    #[schema(value_type = Currency)]
    #[smithy(value_type = "Currency")]
    pub currency: api_enums::Currency,
    /// The merchant settlement amount, expressed in `currency`. The merchant converts the
    /// customer-facing amount itself and supplies the result here.
    #[schema(value_type = i64)]
    #[smithy(value_type = "i64")]
    pub amount: MinorUnit,
    /// Conversion rate received from the currency rates endpoint. Required for dynamic multi-currency processing.
    #[smithy(value_type = "Option<f64>")]
    pub conversion_rate: Option<f64>,
    /// Transaction datetime received from the currency rates endpoint.
    #[schema(value_type = Option<PrimitiveDateTime>)]
    #[smithy(value_type = "Option<PrimitiveDateTime>")]
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    pub date: Option<PrimitiveDateTime>,
    /// Processing reference received from the currency rates endpoint.
    #[smithy(value_type = "Option<String>")]
    pub processing_reference_id: Option<String>,
    #[smithy(value_type = "Option<String>")]
    pub user_id: Option<String>,
    /// The provider for multi-currency processing.
    #[smithy(value_type = "Option<String>")]
    pub conversion_provider: Option<String>,
    /// Reason indicator received from the acquirer.
    #[smithy(value_type = "Option<String>")]
    pub conversion_reason_code: Option<String>,
}

/// Adyen-specific details for this payment.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct AdyenConnectorMetadata {
    #[smithy(value_type = "AdyenTestingData")]
    pub testing: AdyenTestingData,
}

/// Values that override what Hyperswitch sends to Adyen, for testing.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct AdyenTestingData {
    /// Holder name to be sent to Adyen for a card payment(CIT) or a generic payment(MIT). This value overrides the values for card.card_holder_name and applies during both CIT and MIT payment transactions.
    #[schema(value_type = String)]
    #[smithy(value_type = "String")]
    pub holder_name: Option<Secret<String>>,
}

/// Apple Pay details for this payment.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct ApplepayConnectorMetadataRequest {
    #[smithy(value_type = "Option<SessionTokenInfo>")]
    pub session_token_data: Option<SessionTokenInfo>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ApplepaySessionTokenData {
    pub apple_pay: ApplePayMetadata,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ApplePayCombinedWrapper {
    #[serde(flatten)]
    pub data: Option<ApplePayCombinedMetadata>,
    support_predecrypted_token: Option<bool>,
}
impl ApplePayCombinedWrapper {
    pub fn is_predecrypted_token_supported(&self) -> bool {
        self.support_predecrypted_token.unwrap_or(false)
    }

    pub fn apple_pay_accepts_decrypted_token(&self) -> bool {
        self.is_predecrypted_token_supported()
            || match &self.data {
                Some(ApplePayCombinedMetadata::Simplified { .. }) => true,
                Some(ApplePayCombinedMetadata::Manual {
                    session_token_data, ..
                }) => matches!(
                    session_token_data.payment_processing_details_at,
                    Some(PaymentProcessingDetailsAt::Hyperswitch(_))
                ),
                None => false,
            }
    }

    pub fn get_combined_metadata_required(
        &self,
    ) -> Result<ApplePayCombinedMetadata, ValidationError> {
        self.data
            .clone()
            .ok_or(ValidationError::IncorrectValueProvided {
                field_name: "metadata.apple_pay_combined".into(),
            })
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ApplepayCombinedSessionTokenData {
    pub apple_pay_combined: ApplePayCombinedWrapper,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApplepaySessionTokenMetadata {
    ApplePayCombined(ApplePayCombinedWrapper),
    ApplePay(ApplePayMetadata),
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ApplePayMetadata {
    pub payment_request_data: PaymentRequestMetadata,
    pub session_token_data: SessionTokenInfo,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApplePayCombinedMetadata {
    Simplified {
        payment_request_data: PaymentRequestMetadata,
        session_token_data: SessionTokenForSimplifiedApplePay,
    },
    Manual {
        payment_request_data: PaymentRequestMetadata,
        session_token_data: SessionTokenInfo,
    },
}

/// Peach Payments-specific details for this payment.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct PeachpaymentsData {
    /// A numeric reference number supplied by the system retaining the original source information and used to assist in locating that information or a copy thereof.
    #[schema(value_type = Option<String>)]
    #[smithy(value_type = "Option<String>")]
    pub rrn: Option<String>,
    /// Indicates the card-on-file transaction classification to use for Peach Payments when recurring_details.card_with_limited_data is supplied.
    #[schema(value_type = Option<PeachpaymentsCardOnFileTransactionType>)]
    #[smithy(value_type = "Option<PeachpaymentsCardOnFileTransactionType>")]
    pub card_on_file_transaction_type: Option<PeachpaymentsCardOnFileTransactionType>,
}

/// The card-on-file transaction type to send to Peach Payments when `recurring_details` is `card_with_limited_data`.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum PeachpaymentsCardOnFileTransactionType {
    /// One-off card payment without CVV.
    OneOff,
    /// Card without CVV where the customer is present — telephone sales where the customer reads the card, hospitality pre-auth, etc.
    CustomerInitiatedTransaction,
    /// Card without CVV where the customer is not present — backoffice recurring setup, merchant loading credentials on behalf of the customer.
    MerchantInitiatedMandate,
    /// Merchant-initiated charge where the merchant holds the card credentials.
    MerchantInitiatedTransaction,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PaymentRequestMetadata {
    pub supported_networks: Vec<String>,
    pub merchant_capabilities: Vec<String>,
    pub label: String,
}

/// Your Apple Pay merchant certificate and merchant details, used to start an Apple Pay session.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct SessionTokenInfo {
    /// Your Apple Pay merchant identity certificate.
    #[schema(value_type = String)]
    #[smithy(value_type = "String")]
    pub certificate: Secret<String>,
    /// The private key for your Apple Pay merchant identity certificate.
    #[schema(value_type = String)]
    #[smithy(value_type = "String")]
    pub certificate_keys: Secret<String>,
    /// Your Apple Pay merchant identifier.
    #[smithy(value_type = "String")]
    pub merchant_identifier: String,
    /// The merchant name shown on the Apple Pay sheet.
    #[smithy(value_type = "String")]
    pub display_name: String,
    #[smithy(value_type = "ApplepayInitiative")]
    pub initiative: ApplepayInitiative,
    /// The domain where Apple Pay runs, for `web`.
    #[smithy(value_type = "Option<String>")]
    pub initiative_context: Option<String>,
    #[schema(value_type = Option<CountryAlpha2>)]
    #[smithy(value_type = "Option<CountryAlpha2>")]
    pub merchant_business_country: Option<api_enums::CountryAlpha2>,
    #[serde(flatten)]
    pub payment_processing_details_at: Option<PaymentProcessingDetailsAt>,
    /// Optional in the request, always populated (defaults to `raw`) in the response
    #[serde(serialize_with = "serialize_payment_processing_detail_input_type")]
    #[schema(value_type = Option<PaymentProcessingDetailInputType>)]
    #[smithy(value_type = "Option<PaymentProcessingDetailInputType>")]
    pub payment_processing_detail_input_type: Option<PaymentProcessingDetailInputType>,
}

/// Where Apple Pay runs: `web` or `ios`.
#[derive(
    Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, Display, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum ApplepayInitiative {
    Web,
    Ios,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[serde(tag = "payment_processing_details_at")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum PaymentProcessingDetailsAt {
    #[smithy(value_type = "PaymentProcessingDetails")]
    #[schema(title = "Hyperswitch")]
    Hyperswitch(PaymentProcessingDetails),
    #[smithy(value_type = "smithy.api#Unit")]
    #[schema(title = "Connector")]
    Connector,
}

#[derive(
    Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct PaymentProcessingDetails {
    /// Your Apple Pay payment processing certificate.
    #[schema(value_type = String)]
    #[smithy(value_type = "String")]
    pub payment_processing_certificate: Secret<String>,
    /// The private key for your Apple Pay payment processing certificate.
    #[schema(value_type = String)]
    #[smithy(value_type = "String")]
    pub payment_processing_certificate_key: Secret<String>,
}

/// Specifies how the Apple Pay payment processing details are supplied.
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    ToSchema,
    SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum PaymentProcessingDetailInputType {
    /// The payment processing certificates are supplied as raw values.
    #[default]
    Raw,
    /// The payment processing certificates are linked from an organization level resource.
    LinkHierarchicalResource,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, ToSchema)]
pub struct SessionTokenForSimplifiedApplePay {
    pub initiative_context: String,
    #[schema(value_type = Option<CountryAlpha2>)]
    pub merchant_business_country: Option<api_enums::CountryAlpha2>,
}

/// Serializes the payment processing detail input type in its unwrapped form, so that the response
/// always carries a concrete value even when it was not provided in the request.
// serde's `serialize_with` requires the function to accept a reference to the field.
#[allow(clippy::trivially_copy_pass_by_ref)]
fn serialize_payment_processing_detail_input_type<S>(
    payment_processing_detail_input_type: &Option<PaymentProcessingDetailInputType>,
    serializer: S,
) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    Serialize::serialize(
        &payment_processing_detail_input_type.unwrap_or_default(),
        serializer,
    )
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct GooglePayWalletDetails {
    pub google_pay: GooglePayDetails,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct GooglePayDetails {
    pub provider_details: GooglePayProviderDetails,
    pub cards: GpayAllowedMethodsParameters,
}

// Google Pay Provider Details can of two types: GooglePayMerchantDetails or GooglePayHyperSwitchDetails
// GooglePayHyperSwitchDetails is not implemented yet
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum GooglePayProviderDetails {
    GooglePayMerchantDetails(GooglePayMerchantDetails),
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct GooglePayMerchantDetails {
    pub merchant_info: GooglePayMerchantInfo,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct GooglePayMerchantInfo {
    pub merchant_name: String,
    pub merchant_id: Option<String>,
    pub tokenization_specification: GooglePayTokenizationSpecification,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct GooglePayTokenizationSpecification {
    #[serde(rename = "type")]
    pub tokenization_type: GooglePayTokenizationType,
    /// Absent for `INTERNAL_GATEWAY`, where the merchant supplies no key material at all.
    #[serde(default)]
    pub parameters: GooglePayTokenizationParameters,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, strum::Display,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[strum(serialize_all = "SCREAMING_SNAKE_CASE")]
pub enum GooglePayTokenizationType {
    PaymentGateway,
    Direct,
    /// Hyperswitch-internal marker: the token is encrypted to Hyperswitch's own registered
    /// gateway key. Never sent to Google as-is; resolved to `PAYMENT_GATEWAY` in the session flow.
    InternalGateway,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct GooglePayTokenizationParameters {
    pub gateway: Option<String>,
    pub public_key: Option<Secret<String>>,
    pub private_key: Option<Secret<String>>,
    pub recipient_id: Option<Secret<String>>,
    pub gateway_merchant_id: Option<Secret<String>>,
    #[serde(rename = "stripe:publishableKey", alias = "stripe_publishable_key")]
    pub stripe_publishable_key: Option<Secret<String>>,
    #[serde(rename = "stripe:version", alias = "stripe_version")]
    pub stripe_version: Option<Secret<String>>,
}

/// Which integration the caller is building, taken from the `X-Integration-Type` header.
///
/// `Client` is the default by design: an integration that has never heard of the header keeps
/// its current response shape.
#[cfg(feature = "v1")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntegrationType {
    Client,
    Server,
}

#[cfg(feature = "v1")]
impl IntegrationType {
    /// Parses the raw header value. `None`, or anything other than `server`, is a client
    /// integration — the caller logs the unrecognised case, since this crate has no logger.
    pub fn from_header_value(value: Option<&str>) -> Self {
        value.map_or(Self::Client, |value| {
            if value.trim().eq_ignore_ascii_case("server") {
                Self::Server
            } else {
                Self::Client
            }
        })
    }

    pub fn is_server(self) -> bool {
        matches!(self, Self::Server)
    }

    /// The header spelling of this value.
    pub fn as_header_value(self) -> &'static str {
        match self {
            Self::Client => "client",
            Self::Server => "server",
        }
    }
}

/// Wallet session tokens for this payment, or the error that prevented them from being created. On success this is the session tokens object; on failure it is `{ "error": {...} }`.
// Serialized untagged: a success is the whole `PaymentsSessionResponse` object, a failure is
// `{ "error": {...} }`.
// Gated on `errors` as well as `v1` — see [`crate::payment_methods::PaymentMethodListResult`].
#[cfg(all(feature = "v1", feature = "errors"))]
#[derive(Debug, Clone, PartialEq, serde::Serialize, ToSchema)]
#[serde(untagged)]
pub enum SessionTokensResult {
    /// The session response exactly as `POST /payments/session_tokens` returns it, including
    /// `vault_details` — which carries the internal vault SDK authorization.
    Success(Box<PaymentsSessionResponse>),
    /// Serializes as `{ "error": { ... } }` — the same envelope the HTTP layer puts around
    /// `ErrorResponse`, so this reads identically to the standalone endpoint's error body.
    #[schema(title = "Error")]
    Failed {
        #[schema(value_type = GenericErrorResponseOpenApi)]
        error: Box<ErrorResponse>,
    },
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[serde(tag = "wallet_name")]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
/// A session token for a wallet or payment SDK, such as Google Pay, Apple Pay, PayPal or Klarna.
pub enum SessionToken {
    /// The session response structure for Google Pay
    #[smithy(value_type = "GpaySessionTokenResponse")]
    #[schema(title = "Google Pay")]
    GooglePay(Box<GpaySessionTokenResponse>),
    /// The session response structure for Samsung Pay
    #[smithy(value_type = "SamsungPaySessionTokenResponse")]
    #[schema(title = "Samsung Pay")]
    SamsungPay(Box<SamsungPaySessionTokenResponse>),
    /// The session response structure for Klarna
    #[smithy(value_type = "KlarnaSessionTokenResponse")]
    #[schema(title = "Klarna")]
    Klarna(Box<KlarnaSessionTokenResponse>),
    /// The session response structure for PayPal
    #[smithy(value_type = "PaypalSessionTokenResponse")]
    #[schema(title = "PayPal")]
    Paypal(Box<PaypalSessionTokenResponse>),
    /// The session response structure for Apple Pay
    #[smithy(value_type = "ApplepaySessionTokenResponse")]
    #[schema(title = "Apple Pay")]
    ApplePay(Box<ApplepaySessionTokenResponse>),
    /// Session token for OpenBanking PIS flow
    #[smithy(value_type = "OpenBankingSessionToken")]
    #[schema(title = "Open banking")]
    OpenBanking(OpenBankingSessionToken),
    /// The session response structure for Paze
    #[smithy(value_type = "PazeSessionTokenResponse")]
    #[schema(title = "Paze")]
    Paze(Box<PazeSessionTokenResponse>),
    /// The sessions response structure for ClickToPay
    #[smithy(value_type = "ClickToPaySessionResponse")]
    #[schema(title = "Click to pay")]
    ClickToPay(Box<ClickToPaySessionResponse>),
    /// The session response structure for Amazon Pay
    #[smithy(value_type = "AmazonPaySessionTokenResponse")]
    #[schema(title = "Amazon Pay")]
    AmazonPay(Box<AmazonPaySessionTokenResponse>),
    /// Whenever there is no session token response or an error in session response
    #[smithy(value_type = "smithy.api#Unit")]
    #[schema(title = "No session token received")]
    NoSessionTokenReceived,
}

/// Top-level vault details returned in the session-tokens response.
/// For v1: contains both internal vault (SDK authorization) and external vault details.
/// For v2: contains only external vault details.
#[derive(Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema)]
pub struct VaultDetails {
    /// Internal vault details containing the SDK authorization token (v1 only)
    pub internal_vault: Option<InternalVaultSessionDetails>,
    /// External vault details (e.g. VGS or Hyperswitch Vault)
    pub external_vault_details: Option<VaultSessionDetails>,
}

/// Internal vault details for SDK authorization
#[derive(Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema)]
pub struct InternalVaultSessionDetails {
    /// Base64-encoded SDK authorization token for the internal vault session
    pub sdk_authorization: String,
}

#[derive(Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum VaultSessionDetails {
    #[schema(title = "VGS")]
    Vgs(VgsSessionDetails),
    #[schema(title = "Hyperswitch vault")]
    HyperswitchVault(HyperswitchVaultSessionDetails),
}

#[derive(Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema)]
pub struct VgsSessionDetails {
    /// The identifier of the external vault
    #[schema(value_type = String)]
    pub external_vault_id: Secret<String>,
    /// The environment for the external vault initiation
    pub sdk_env: String,
}

#[derive(Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema)]
pub struct HyperswitchVaultSessionDetails {
    /// Base64-encoded SDK authorization token for the Hyperswitch Vault session
    #[schema(value_type = String)]
    pub sdk_authorization: Secret<String>,
}

/// V1-facing vault details for the session-tokens response, serialized as a tagged
/// `{ "vault_type": ..., "vault_data": { ... } }` object. Exactly one variant is returned:
/// external vault details when configured, otherwise the internal Hyperswitch vault session.
#[cfg(feature = "v1")]
#[derive(Debug, Clone, Eq, PartialEq, serde::Serialize, ToSchema)]
#[serde(tag = "vault_type", content = "vault_data", rename_all = "snake_case")]
pub enum VaultDetailsResponse {
    /// Internal/default Hyperswitch vault session
    #[schema(title = "Hyperswitch")]
    Hyperswitch(HyperswitchVaultData),
    /// External VGS vault session
    #[schema(title = "VGS")]
    Vgs(VgsVaultData),
}

#[cfg(feature = "v1")]
#[derive(Debug, Clone, Eq, PartialEq, serde::Serialize, ToSchema)]
/// The Hyperswitch Vault session details.
pub struct HyperswitchVaultData {
    /// Base64-encoded SDK authorization token for the Hyperswitch Vault session
    pub sdk_authorization: String,
}

#[cfg(feature = "v1")]
/// The VGS vault session details.
#[derive(Debug, Clone, Eq, PartialEq, serde::Serialize, ToSchema)]
pub struct VgsVaultData {
    /// The identifier of the external vault
    #[schema(value_type = String)]
    pub vault_id: Secret<String>,
    /// The environment for the external vault initiation
    pub environment: String,
}

#[cfg(feature = "v1")]
impl From<VaultDetails> for Option<VaultDetailsResponse> {
    fn from(details: VaultDetails) -> Self {
        match details.external_vault_details {
            // An external vault is configured: surface it as-is (VGS or Hyperswitch Vault).
            Some(VaultSessionDetails::Vgs(vgs)) => Some(VaultDetailsResponse::Vgs(VgsVaultData {
                vault_id: vgs.external_vault_id,
                environment: vgs.sdk_env,
            })),
            Some(VaultSessionDetails::HyperswitchVault(hs)) => {
                Some(VaultDetailsResponse::Hyperswitch(HyperswitchVaultData {
                    sdk_authorization: hs.sdk_authorization.expose(),
                }))
            }
            // No external vault configured (the SaaS default): fall back to the internal
            // Hyperswitch vault SDK authorization.
            None => details.internal_vault.map(|internal| {
                VaultDetailsResponse::Hyperswitch(HyperswitchVaultData {
                    sdk_authorization: internal.sdk_authorization,
                })
            }),
        }
    }
}

#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "lowercase")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct PazeSessionTokenResponse {
    /// Your Paze client ID.
    #[smithy(value_type = "String")]
    pub client_id: String,
    /// Client Name to be displayed on the Paze screen
    #[smithy(value_type = "String")]
    pub client_name: String,
    /// Your Paze client profile ID.
    #[smithy(value_type = "String")]
    pub client_profile_id: String,
    /// The transaction currency code
    #[schema(value_type = Currency, example = "USD")]
    #[smithy(value_type = "Currency")]
    pub transaction_currency_code: api_enums::Currency,
    /// The payment amount shown in Paze.
    #[schema(value_type = String, example = "38.02")]
    #[smithy(value_type = "String")]
    pub transaction_amount: StringMajorUnit,
    /// The customer's email address.
    #[schema(max_length = 255, value_type = Option<String>, example = "johntest@test.com")]
    #[smithy(value_type = "Option<String>")]
    pub email_address: Option<Email>,
}

#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[serde(untagged)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
// `SessionToken::GooglePay` already boxes this enum
#[allow(clippy::large_enum_variant)]
pub enum GpaySessionTokenResponse {
    /// Google pay response involving third party sdk
    #[smithy(value_type = "GooglePayThirdPartySdk")]
    ThirdPartyResponse(GooglePayThirdPartySdk),
    /// Google pay session response for non third party sdk
    #[smithy(value_type = "GooglePaySessionResponse")]
    GooglePaySession(GooglePaySessionResponse),
}

#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "lowercase")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
#[schema(title = "Third-party SDK")]
pub struct GooglePayThirdPartySdk {
    /// Identifier for the delayed session response
    #[smithy(value_type = "bool")]
    pub delayed_session_token: bool,
    /// The processor for this session.
    #[smithy(value_type = "String")]
    pub connector: String,
    /// The next action for the sdk (ex: calling confirm or sync call)
    #[smithy(value_type = "SdkNextAction")]
    pub sdk_next_action: SdkNextAction,
}

#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "lowercase")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
#[schema(title = "Google Pay session")]
pub struct GooglePaySessionResponse {
    /// The merchant info
    #[smithy(value_type = "GpayMerchantInfo")]
    pub merchant_info: GpayMerchantInfo,
    /// Whether to ask the customer for a shipping address.
    #[smithy(value_type = "bool")]
    pub shipping_address_required: bool,
    /// Whether to ask the customer for their email address.
    #[smithy(value_type = "bool")]
    pub email_required: bool,
    /// Shipping address parameters
    #[smithy(value_type = "GpayShippingAddressParameters")]
    pub shipping_address_parameters: GpayShippingAddressParameters,
    /// List of the allowed payment methods
    #[smithy(value_type = "Vec<GpayAllowedPaymentMethods>")]
    pub allowed_payment_methods: Vec<GpayAllowedPaymentMethods>,
    /// The transaction info Google Pay requires
    #[smithy(value_type = "GpayTransactionInfo")]
    pub transaction_info: GpayTransactionInfo,
    /// The recurring charges to show in Google Pay. When present, pass this to Google Pay instead of `transaction_info`.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[smithy(value_type = "Option<GpayRecurringTransactionInfo>")]
    pub recurring_transaction_info: Option<GpayRecurringTransactionInfo>,
    /// The later charge to show in Google Pay. When present, pass this to Google Pay instead of `transaction_info`.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[smithy(value_type = "Option<GpayDeferredTransactionInfo>")]
    pub deferred_transaction_info: Option<GpayDeferredTransactionInfo>,
    /// Identifier for the delayed session response
    #[smithy(value_type = "bool")]
    pub delayed_session_token: bool,
    /// The processor for this session.
    #[smithy(value_type = "String")]
    pub connector: String,
    /// The next action for the sdk (ex: calling confirm or sync call)
    #[smithy(value_type = "SdkNextAction")]
    pub sdk_next_action: SdkNextAction,
    /// Secrets for sdk display and payment
    #[smithy(value_type = " Option<SecretInfoToInitiateSdk>")]
    pub secrets: Option<SecretInfoToInitiateSdk>,
}

#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "lowercase")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct SamsungPaySessionTokenResponse {
    /// The Samsung Pay API version.
    #[smithy(value_type = "String")]
    pub version: String,
    /// Samsung Pay service ID to which session call needs to be made
    #[smithy(value_type = "String")]
    pub service_id: String,
    /// Order number of the transaction
    #[smithy(value_type = "String")]
    pub order_number: String,
    /// Field containing merchant information
    #[serde(rename = "merchant")]
    #[smithy(value_type = "SamsungPayMerchantPaymentInformation")]
    pub merchant_payment_information: SamsungPayMerchantPaymentInformation,
    /// Field containing the payment amount
    #[smithy(value_type = "SamsungPayAmountDetails")]
    pub amount: SamsungPayAmountDetails,
    /// Payment protocol type
    #[smithy(value_type = "SamsungPayProtocolType")]
    pub protocol: SamsungPayProtocolType,
    /// The card networks accepted.
    #[schema(value_type = Vec<String>)]
    #[smithy(value_type = "Vec<String>")]
    pub allowed_brands: Vec<String>,
    /// Is billing address required to be collected from wallet
    #[smithy(value_type = "bool")]
    pub billing_address_required: bool,
    /// Is shipping address required to be collected from wallet
    #[smithy(value_type = "bool")]
    pub shipping_address_required: bool,
}

/// The protocol Samsung Pay uses for the payment.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum SamsungPayProtocolType {
    Protocol3ds,
}

/// The merchant details shown in Samsung Pay.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "lowercase")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct SamsungPayMerchantPaymentInformation {
    /// Merchant name, this will be displayed on the Samsung Pay screen
    #[smithy(value_type = "String")]
    pub name: String,
    /// Merchant domain that process payments, required for web payments
    #[smithy(value_type = "Option<String>")]
    pub url: Option<String>,
    /// Merchant country code
    #[schema(value_type = CountryAlpha2, example = "US")]
    #[smithy(value_type = "CountryAlpha2")]
    pub country_code: api_enums::CountryAlpha2,
}

/// The amount shown in Samsung Pay.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "lowercase")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct SamsungPayAmountDetails {
    #[serde(rename = "option")]
    #[smithy(value_type = "SamsungPayAmountFormat")]
    /// Amount format to be displayed
    pub amount_format: SamsungPayAmountFormat,
    /// The currency code
    #[schema(value_type = Currency, example = "USD")]
    #[smithy(value_type = "Currency")]
    pub currency_code: api_enums::Currency,
    /// The total amount of the transaction
    #[serde(rename = "total")]
    #[schema(value_type = String, example = "38.02")]
    #[smithy(value_type = "String")]
    pub total_amount: StringMajorUnit,
}

/// How Samsung Pay shows the amount.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum SamsungPayAmountFormat {
    /// Display the total amount only
    FormatTotalPriceOnly,
    /// Display "Total (Estimated amount)" and total amount
    FormatTotalEstimatedAmount,
}

/// The shipping address settings passed to Google Pay.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "lowercase")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct GpayShippingAddressParameters {
    /// Is shipping phone number required
    #[smithy(value_type = "bool")]
    pub phone_number_required: bool,
}

#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "lowercase")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct KlarnaSessionTokenResponse {
    /// The Klarna session token.
    #[smithy(value_type = "String")]
    pub session_token: String,
    /// The identifier for the session
    #[smithy(value_type = "String")]
    pub session_id: String,
}

/// The PayPal flow to run.
#[derive(Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PaypalFlow {
    Checkout,
}

/// Whether PayPal captures the payment (`capture`) or only authorizes it (`authorize`).
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum PaypalCaptureMethod {
    Capture,
    Authorize,
}

impl From<common_enums::CaptureMethod> for PaypalCaptureMethod {
    fn from(from: common_enums::CaptureMethod) -> Self {
        match from {
            common_enums::CaptureMethod::SequentialAutomatic
            | common_enums::CaptureMethod::Automatic => Self::Capture,
            common_enums::CaptureMethod::Manual
            | common_enums::CaptureMethod::ManualMultiple
            | common_enums::CaptureMethod::Scheduled => Self::Authorize,
        }
    }
}

/// The amount and currency shown in PayPal.
#[derive(Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema)]
pub struct PaypalTransactionInfo {
    /// Paypal flow type
    #[schema(value_type = PaypalFlow, example = "checkout")]
    pub flow: PaypalFlow,
    /// Currency code
    #[schema(value_type = Currency, example = "USD")]
    pub currency_code: api_enums::Currency,
    /// The total price, in major units, for example `38.02`.
    #[schema(value_type = String, example = "38.02")]
    pub total_price: StringMajorUnit,
}

#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "lowercase")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct PaypalSessionTokenResponse {
    /// The processor for this session.
    #[smithy(value_type = "String")]
    pub connector: String,
    /// The PayPal session token.
    #[smithy(value_type = "String")]
    pub session_token: String,
    /// The next action for the sdk (ex: calling confirm or sync call)
    #[smithy(value_type = "SdkNextAction")]
    pub sdk_next_action: SdkNextAction,
    /// Authorization token used by client to initiate sdk
    pub client_token: Option<String>,
    /// The transaction info Paypal requires
    pub transaction_info: Option<PaypalTransactionInfo>,
    /// User token required for returning customer flow, used by client to initiate sdk
    pub data_user_id_token: Option<String>,
    /// Transaction currency code
    #[schema(example = "USD", value_type = Option<Currency>)]
    #[smithy(value_type = "Option<Currency>")]
    pub currency: Option<common_enums::Currency>,
    /// PayPal capture method
    #[schema(value_type = Option<PaypalCaptureMethod>)]
    #[smithy(value_type = "Option<PaypalCaptureMethod>")]
    pub intent: Option<PaypalCaptureMethod>,
}

#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "lowercase")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct OpenBankingSessionToken {
    /// The session token for OpenBanking Connectors
    #[smithy(value_type = "String")]
    pub open_banking_session_token: String,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[serde(rename_all = "lowercase")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct ApplepaySessionTokenResponse {
    /// Session object for Apple Pay
    /// The session_token_data will be null for iOS devices because the Apple Pay session call is skipped, as there is no web domain involved
    #[serde(skip_serializing_if = "Option::is_none")]
    #[smithy(value_type = "Option<ApplePaySessionResponse>")]
    pub session_token_data: Option<ApplePaySessionResponse>,
    /// Payment request object for Apple Pay
    #[smithy(value_type = "Option<ApplePayPaymentRequest>")]
    pub payment_request_data: Option<ApplePayPaymentRequest>,
    /// The session token is w.r.t this connector
    #[smithy(value_type = "String")]
    pub connector: String,
    /// Identifier for the delayed session response
    #[smithy(value_type = "bool")]
    pub delayed_session_token: bool,
    /// The next action for the sdk (ex: calling confirm or sync call)
    #[smithy(value_type = "SdkNextAction")]
    pub sdk_next_action: SdkNextAction,
    /// The processor's transaction ID.
    #[smithy(value_type = "Option<String>")]
    pub connector_reference_id: Option<String>,
    /// The public key id is to invoke third party sdk
    #[smithy(value_type = "Option<String>")]
    pub connector_sdk_public_key: Option<String>,
    /// Your merchant ID with the processor.
    #[smithy(value_type = "Option<String>")]
    pub connector_merchant_id: Option<String>,
}

#[derive(
    Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize, Clone, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
/// The call the SDK should make next, and whether to block the customer's confirm action.
pub struct SdkNextAction {
    /// The type of next action
    #[smithy(value_type = "NextActionCall")]
    pub next_action: NextActionCall,
    /// Whether the SDK should block the confirm call for user.
    pub should_block_confirm: Option<bool>,
}

#[derive(
    Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize, Clone, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
/// The call the SDK should make next.
pub enum NextActionCall {
    /// The next action call is Post Session Tokens
    #[schema(title = "Post session tokens")]
    PostSessionTokens,
    /// The next action call is confirm
    #[schema(title = "Confirm")]
    Confirm,
    /// The next action call is sync
    #[schema(title = "Sync")]
    Sync,
    /// The next action call is Complete Authorize
    #[schema(title = "Complete authorize")]
    CompleteAuthorize,
    /// The next action is to await for a merchant callback
    #[schema(title = "Await merchant callback")]
    AwaitMerchantCallback,
    /// The next action is to deny the payment with an error message
    #[schema(title = "Deny")]
    Deny {
        /// The error message to show the customer.
        message: String,
        /// A stable, machine-readable identifier for the reason the payment was denied
        #[schema(value_type = Option<BlockReasonCode>)]
        #[smithy(value_type = "Option<BlockReasonCode>")]
        code: Option<api_enums::BlockReasonCode>,
    },
    /// The next action is to perform eligibility check
    #[schema(title = "Eligibility check")]
    EligibilityCheck,
}

/// The Apple Pay merchant session used to start the Apple Pay sheet.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[serde(untagged)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum ApplePaySessionResponse {
    ///  We get this session response, when third party sdk is involved
    #[smithy(value_type = "ThirdPartySdkSessionResponse")]
    ThirdPartySdk(ThirdPartySdkSessionResponse),
    ///  We get this session response, when there is no involvement of third party sdk
    /// This is the common response most of the times
    #[smithy(value_type = "smithy.api#Document")]
    NoThirdPartySdk(serde_json::Value),
    /// This is for the empty session response
    #[smithy(value_type = "smithy.api#Unit")]
    NoSessionResponse(NullObject),
}

#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
#[schema(title = "Third-party SDK")]
pub struct ThirdPartySdkSessionResponse {
    #[smithy(value_type = "SecretInfoToInitiateSdk")]
    pub secrets: SecretInfoToInitiateSdk,
}

/// Secrets the SDK needs to start the wallet.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, ToSchema, serde::Deserialize, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct SecretInfoToInitiateSdk {
    /// The secret the client uses to start the wallet SDK.
    #[schema(value_type = String)]
    #[smithy(value_type = "String")]
    pub display: Secret<String>,
    /// The secret the client uses to make the payment.
    #[schema(value_type = String)]
    #[smithy(value_type = "Option<String>")]
    pub payment: Option<Secret<String>>,
}

/// The payment request passed to Apple Pay to show the payment sheet.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, ToSchema, serde::Deserialize, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct ApplePayPaymentRequest {
    /// The code for country
    #[schema(value_type = CountryAlpha2, example = "US")]
    #[smithy(value_type = "CountryAlpha2")]
    pub country_code: api_enums::CountryAlpha2,
    /// The code for currency
    #[schema(value_type = Currency, example = "USD")]
    #[smithy(value_type = "Currency")]
    pub currency_code: api_enums::Currency,
    /// Represents the total for the payment.
    #[smithy(value_type = "AmountInfo")]
    pub total: AmountInfo,
    /// The list of merchant capabilities(ex: whether capable of 3ds or no-3ds)
    #[smithy(value_type = "Option<Vec<String>>")]
    pub merchant_capabilities: Option<Vec<String>>,
    /// The list of supported networks
    #[smithy(value_type = "Option<Vec<String>>")]
    pub supported_networks: Option<Vec<String>>,
    /// Your Apple Pay merchant identifier.
    #[smithy(value_type = "Option<String>")]
    pub merchant_identifier: Option<String>,
    /// The required billing contact fields for connector
    #[serde(skip_serializing_if = "Option::is_none")]
    #[smithy(value_type = "Option<Vec<ApplePayAddressParameters>>")]
    pub required_billing_contact_fields: Option<ApplePayBillingContactFields>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The required shipping contacht fields for connector
    #[smithy(value_type = "Option<Vec<ApplePayAddressParameters>>")]
    pub required_shipping_contact_fields: Option<ApplePayShippingContactFields>,
    /// Recurring payment request for apple pay Merchant Token
    #[serde(skip_serializing_if = "Option::is_none")]
    #[smithy(value_type = "Option<ApplePayRecurringPaymentRequest>")]
    pub recurring_payment_request: Option<ApplePayRecurringPaymentRequest>,
}

/// Details of a recurring payment, shown to the customer on the Apple Pay sheet.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct ApplePayRecurringPaymentRequest {
    /// A description of the recurring payment that Apple Pay displays to the user in the payment sheet
    #[smithy(value_type = "String")]
    pub payment_description: String,
    /// The regular billing cycle for the recurring payment, including start and end dates, an interval, and an interval count
    #[smithy(value_type = "ApplePayRegularBillingRequest")]
    pub regular_billing: ApplePayRegularBillingRequest,
    /// A localized billing agreement that the payment sheet displays to the user before the user authorizes the payment
    #[serde(skip_serializing_if = "Option::is_none")]
    #[smithy(value_type = "Option<String>")]
    pub billing_agreement: Option<String>,
    /// A URL to a web page where the user can update or delete the payment method for the recurring payment
    #[schema(value_type = String, example = "https://hyperswitch.io")]
    #[smithy(value_type = "String")]
    pub management_u_r_l: common_utils::types::Url,
}

/// The amount and schedule of the recurring Apple Pay charge.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct ApplePayRegularBillingRequest {
    /// The amount of the recurring payment
    #[schema(value_type = String, example = "38.02")]
    #[smithy(value_type = "String")]
    pub amount: StringMajorUnit,
    /// The label that Apple Pay displays to the user in the payment sheet with the recurring details
    #[smithy(value_type = "String")]
    pub label: String,
    /// The time that the payment occurs as part of a successful transaction
    #[smithy(value_type = "ApplePayPaymentTiming")]
    pub payment_timing: ApplePayPaymentTiming,
    /// The date of the first payment, as an ISO 8601 date-time.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(with = "common_utils::custom_serde::iso8601::option")]
    #[smithy(value_type = "Option<String>")]
    pub recurring_payment_start_date: Option<PrimitiveDateTime>,
    /// The date of the final payment, as an ISO 8601 date-time.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(with = "common_utils::custom_serde::iso8601::option")]
    #[smithy(value_type = "Option<String>")]
    pub recurring_payment_end_date: Option<PrimitiveDateTime>,
    /// The amount of time — in calendar units, such as day, month, or year — that represents a fraction of the total payment interval
    #[serde(skip_serializing_if = "Option::is_none")]
    #[smithy(value_type = "Option<RecurringPaymentIntervalUnit>")]
    pub recurring_payment_interval_unit: Option<RecurringPaymentIntervalUnit>,
    /// The number of interval units that make up the total payment interval
    #[serde(skip_serializing_if = "Option::is_none")]
    #[smithy(value_type = "Option<i32>")]
    pub recurring_payment_interval_count: Option<i32>,
}

/// When the recurring charge happens: `immediate` or `recurring`.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum ApplePayPaymentTiming {
    /// A value that specifies that the payment occurs when the transaction is complete
    Immediate,
    /// A value that specifies that the payment occurs on a regular basis
    Recurring,
}

/// The billing contact fields the Apple Pay sheet asks the customer for.
#[derive(Debug, Clone, Eq, PartialEq, serde::Serialize, ToSchema, serde::Deserialize)]
pub struct ApplePayBillingContactFields(pub Vec<ApplePayAddressParameters>);
/// The shipping contact fields the Apple Pay sheet asks the customer for.
#[derive(Debug, Clone, Eq, PartialEq, serde::Serialize, ToSchema, serde::Deserialize)]
pub struct ApplePayShippingContactFields(pub Vec<ApplePayAddressParameters>);

#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, ToSchema, serde::Deserialize, SmithyModel,
)]
#[serde(rename_all = "camelCase")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum ApplePayAddressParameters {
    PostalAddress,
    Phone,
    Email,
}

/// The total shown on the Apple Pay payment sheet.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, ToSchema, serde::Deserialize, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct AmountInfo {
    /// The label must be the name of the merchant.
    #[smithy(value_type = "String")]
    pub label: String,
    /// A value that indicates whether the line item(Ex: total, tax, discount, or grand total) is final or pending.
    #[serde(rename = "type")]
    #[smithy(value_type = "Option<String>")]
    pub total_type: Option<String>,
    /// The total amount for the payment in majot unit string (Ex: 38.02)
    #[schema(value_type = String, example = "38.02")]
    #[smithy(value_type = "String")]
    pub amount: StringMajorUnit,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplepayErrorResponse {
    pub status_code: String,
    pub status_message: String,
}

#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct AmazonPaySessionTokenResponse {
    /// Amazon Pay merchant account identifier
    #[smithy(value_type = "String")]
    pub merchant_id: String,
    /// Ledger currency provided during registration for the given merchant identifier
    #[schema(example = "USD", value_type = Currency)]
    #[smithy(value_type = "Currency")]
    pub ledger_currency: common_enums::Currency,
    /// Your Amazon Pay store ID.
    #[smithy(value_type = "String")]
    pub store_id: String,
    /// Payment flow for charging the buyer
    #[smithy(value_type = "AmazonPayPaymentIntent")]
    pub payment_intent: AmazonPayPaymentIntent,
    /// The total shipping cost.
    #[schema(value_type = String)]
    #[smithy(value_type = "String")]
    pub total_shipping_amount: StringMajorUnit,
    /// The total tax amount for the order
    #[schema(value_type = String)]
    #[smithy(value_type = "String")]
    pub total_tax_amount: StringMajorUnit,
    /// The total amount for items in the cart
    #[schema(value_type = String)]
    #[smithy(value_type = "String")]
    pub total_base_amount: StringMajorUnit,
    /// The delivery options available for the provided address
    #[smithy(value_type = "Vec<AmazonPayDeliveryOptions>")]
    pub delivery_options: Vec<AmazonPayDeliveryOptions>,
}

/// What Amazon Pay does when the customer completes checkout: `Confirm`, `Authorize` or `AuthorizeWithCapture`.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum AmazonPayPaymentIntent {
    /// Create a Charge Permission to authorize and capture funds at a later time
    Confirm,
    /// Authorize funds immediately and capture at a later time
    Authorize,
    /// Authorize and capture funds immediately
    AuthorizeWithCapture,
}

#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct AmazonPayDeliveryOptions {
    /// The delivery option's ID.
    #[smithy(value_type = "String")]
    pub id: String,
    /// Total delivery cost
    #[smithy(value_type = "AmazonPayDeliveryPrice")]
    pub price: AmazonPayDeliveryPrice,
    /// Shipping method details
    #[smithy(value_type = "AmazonPayShippingMethod")]
    pub shipping_method: AmazonPayShippingMethod,
    /// Specifies if this delivery option is the default
    #[smithy(value_type = "bool")]
    pub is_default: bool,
}

/// The delivery price shown in Amazon Pay.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct AmazonPayDeliveryPrice {
    /// Transaction amount in MinorUnit
    #[smithy(value_type = "i64")]
    pub amount: MinorUnit,
    #[serde(skip_deserializing)]
    /// Transaction amount in StringMajorUnit
    #[schema(value_type = String)]
    #[smithy(value_type = "String")]
    pub display_amount: StringMajorUnit,
    /// Transaction currency code in ISO 4217 format
    #[schema(example = "USD", value_type = Currency)]
    #[smithy(value_type = "Currency")]
    pub currency_code: common_enums::Currency,
}

/// A shipping method shown in Amazon Pay.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct AmazonPayShippingMethod {
    /// The shipping method's name.
    #[smithy(value_type = "String")]
    pub shipping_method_name: String,
    /// The shipping method's code.
    #[smithy(value_type = "String")]
    pub shipping_method_code: String,
}

impl AmazonPayDeliveryOptions {
    pub fn parse_delivery_options_request(
        delivery_options_request: &[serde_json::Value],
    ) -> Result<Vec<Self>, common_utils::errors::ParsingError> {
        delivery_options_request
            .iter()
            .map(|option| {
                serde_json::from_value(option.clone()).map_err(|_| {
                    common_utils::errors::ParsingError::StructParseFailure(
                        "AmazonPayDeliveryOptions",
                    )
                })
            })
            .collect()
    }

    pub fn get_default_delivery_amount(
        delivery_options: Vec<Self>,
    ) -> Result<MinorUnit, error_stack::Report<ValidationError>> {
        let mut default_options = delivery_options
            .into_iter()
            .filter(|delivery_option| delivery_option.is_default);

        match (default_options.next(), default_options.next()) {
            (Some(default_option), None) => Ok(default_option.price.amount),
            _ => Err(ValidationError::InvalidValue {
                message: "Amazon Pay Delivery Option".to_string(),
            })
            .attach_printable("Expected exactly one default Amazon Pay Delivery Option"),
        }
    }

    pub fn validate_currency(
        currency_code: common_enums::Currency,
        amazonpay_supported_currencies: HashSet<common_enums::Currency>,
    ) -> Result<(), ValidationError> {
        if !amazonpay_supported_currencies.contains(&currency_code) {
            return Err(ValidationError::InvalidValue {
                message: format!("{currency_code:?} is not a supported currency."),
            });
        }

        Ok(())
    }

    pub fn insert_display_amount(
        delivery_options: &mut Vec<Self>,
        currency_code: common_enums::Currency,
    ) -> Result<(), error_stack::Report<common_utils::errors::ParsingError>> {
        let required_amount_type = common_utils::types::StringMajorUnitForCore;
        for option in delivery_options {
            let display_amount = required_amount_type
                .convert(option.price.amount, currency_code)
                .change_context(common_utils::errors::ParsingError::I64ToStringConversionFailure)?;

            option.price.display_amount = display_amount;
        }

        Ok(())
    }
}

#[cfg(feature = "v1")]
#[derive(Default, Debug, serde::Serialize, Clone, PartialEq, ToSchema)]
#[schema(title = "Session tokens")]
pub struct PaymentsSessionResponse {
    /// The identifier for the payment
    #[schema(value_type = String)]
    pub payment_id: id_type::PaymentId,
    /// This is a token which expires after 15 minutes, used from the client to authenticate and create sessions from the SDK
    #[schema(value_type = String)]
    pub client_secret: Secret<String, pii::ClientSecret>,
    /// The list of session token object
    pub session_token: Vec<SessionToken>,
    /// Vault details for the session, returned as a tagged `{ vault_type, vault_data }` object
    pub vault_details: Option<VaultDetailsResponse>,
}

#[cfg(feature = "v2")]
#[derive(Debug, serde::Serialize, Clone, ToSchema)]
pub struct PaymentsSessionResponse {
    /// The identifier for the payment
    #[schema(value_type = String)]
    pub payment_id: id_type::GlobalPaymentId,
    /// The list of session token object
    pub session_token: Vec<SessionToken>,
    /// External vault session details
    pub vault_details: Option<VaultDetails>,
}

#[cfg(feature = "v1")]
#[derive(Default, Debug, serde::Deserialize, serde::Serialize, Clone, ToSchema)]
pub struct PaymentRetrieveBody {
    /// The identifier for the Merchant Account.
    #[schema(value_type = Option<String>)]
    pub merchant_id: Option<id_type::MerchantId>,
    /// Decider to enable or disable the connector call for retrieve request
    pub force_sync: Option<bool>,
    /// This is a token which expires after 15 minutes, used from the client to authenticate and create sessions from the SDK
    pub client_secret: Option<String>,
    /// If enabled provides list of captures linked to latest attempt
    pub expand_captures: Option<bool>,
    /// If enabled provides list of attempts linked to payment intent
    pub expand_attempts: Option<bool>,
    /// If enabled, provides whole connector response
    pub all_keys_required: Option<bool>,
}

#[cfg(feature = "v1")]
#[derive(Default, Debug, serde::Deserialize, serde::Serialize, Clone, ToSchema)]
pub struct PaymentRetrieveBodyWithCredentials {
    /// The identifier for payment.
    pub payment_id: id_type::PaymentId,
    /// The identifier for the Merchant Account.
    #[schema(value_type = Option<String>)]
    pub merchant_id: Option<id_type::MerchantId>,
    /// Decider to enable or disable the connector call for retrieve request
    pub force_sync: Option<bool>,
    /// Merchant connector details used to make payments.
    pub merchant_connector_details: Option<admin::MerchantConnectorDetailsWrap>,
}

#[derive(Default, Debug, serde::Deserialize, serde::Serialize, Clone, ToSchema)]
pub struct PaymentsCompleteAuthorizeRequest {
    /// The unique identifier for the payment
    #[serde(skip_deserializing)]
    pub payment_id: id_type::PaymentId,
    /// The shipping address for the payment
    pub shipping: Option<Address>,
    /// The payment's client secret.
    #[schema(value_type = Option<String>)]
    pub client_secret: Option<Secret<String>>,
    /// Indicates if 3DS method data was successfully completed or not
    pub threeds_method_comp_ind: Option<ThreeDsCompletionIndicator>,
}

#[cfg(feature = "v1")]
#[derive(Default, Debug, serde::Deserialize, serde::Serialize, Clone, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct PaymentsCancelRequest {
    /// The identifier for the payment
    #[serde(skip)]
    pub payment_id: id_type::PaymentId,
    /// The reason for the payment cancel
    #[smithy(value_type = "Option<String>")]
    #[schema(value_type = Option<String>)]
    pub cancellation_reason: Option<untrusted_input::UntrustedText>,
    /// Merchant connector details used to make payments.
    #[schema(value_type = Option<MerchantConnectorDetailsWrap>, deprecated)]
    #[smithy(value_type = "Option<MerchantConnectorDetailsWrap>")]
    pub merchant_connector_details: Option<admin::MerchantConnectorDetailsWrap>,
    /// If enabled, provides whole connector response
    #[smithy(value_type = "Option<bool>")]
    pub all_keys_required: Option<bool>,
    /// Collects payment method data to be passed through to the Connector
    #[smithy(value_type = "Option<PaymentMethodData>")]
    pub payment_method_data: Option<PaymentMethodData>,
}

/// Request to cancel a payment when the payment is already captured
#[derive(Default, Debug, serde::Deserialize, serde::Serialize, Clone, ToSchema)]
pub struct PaymentsCancelPostCaptureRequest {
    /// The identifier for the payment
    #[serde(skip)]
    pub payment_id: id_type::PaymentId,
    /// The reason for the payment cancel
    #[schema(value_type = Option<String>)]
    pub cancellation_reason: Option<untrusted_input::UntrustedText>,
    /// Collects payment method data to be passed through to the Connector
    pub payment_method_data: Option<PaymentMethodData>,
}

/// Tracking data for the post_capture_void_sync workflow stored in process_tracker
#[derive(Default, Debug, serde::Deserialize, serde::Serialize, Clone)]
pub struct PaymentsPostCaptureVoidSyncTrackingData {
    /// The identifier for the payment
    pub payment_id: id_type::PaymentId,
    /// The identifier for the merchant
    pub merchant_id: id_type::MerchantId,
}

#[derive(Default, Debug, serde::Deserialize, serde::Serialize, Clone, ToSchema)]
/// Request constructed internally for extending authorization
pub struct PaymentsExtendAuthorizationRequest {
    /// The identifier for the payment
    pub payment_id: id_type::PaymentId,
}

#[derive(Default, Debug, serde::Serialize, serde::Deserialize, Clone, ToSchema)]
pub struct PaymentsIncrementalAuthorizationRequest {
    /// The identifier for the payment
    #[serde(skip)]
    pub payment_id: id_type::PaymentId,
    /// The total amount including previously authorized amount and additional amount
    #[schema(value_type = i64, example = 6540)]
    pub amount: MinorUnit,
    /// Reason for incremental authorization
    #[schema(value_type = Option<String>)]
    pub reason: Option<untrusted_input::UntrustedText>,
    /// Collects payment method data to be passed through to the Connector
    pub payment_method_data: Option<PaymentMethodData>,
}

#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, ToSchema)]
pub struct PaymentsExternalAuthenticationRequest {
    /// The identifier for the payment
    #[serde(skip)]
    pub payment_id: id_type::PaymentId,
    /// The payment's client secret.
    #[schema(value_type = Option<String>)]
    pub client_secret: Option<Secret<String>>,
    /// SDK Information if request is from SDK
    pub sdk_information: Option<SdkInformation>,
    /// Device Channel indicating whether request is coming from App or Browser
    pub device_channel: DeviceChannel,
    /// Indicates if 3DS method data was successfully completed or not
    pub threeds_method_comp_ind: ThreeDsCompletionIndicator,
}

/// Indicates if 3DS method data was successfully completed or not
#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, ToSchema)]
pub struct PaymentsManualUpdateRequest {
    /// The identifier for the payment
    #[serde(skip)]
    pub payment_id: id_type::PaymentId,
    /// The identifier for the payment attempt
    pub attempt_id: String,
    /// Merchant ID
    #[schema(value_type = String)]
    pub merchant_id: id_type::MerchantId,
    /// The status of the attempt
    pub attempt_status: Option<enums::AttemptStatus>,
    /// Error code of the connector
    pub error_code: Option<String>,
    /// Error message of the connector
    pub error_message: Option<String>,
    /// Error reason of the connector
    pub error_reason: Option<String>,
    /// A unique identifier for a payment provided by the connector
    pub connector_transaction_id: Option<String>,
    /// The amount that can be captured on the payment.
    pub amount_capturable: Option<MinorUnit>,
    /// Whether to update amount_captured using amount_to_capture from the attempt.
    /// When true, amount_captured will be set to amount_to_capture
    pub update_amount_captured: Option<bool>,
    /// The amount that has been captured for the payment.
    pub amount_captured: Option<MinorUnit>,
}

#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, ToSchema)]
pub struct PaymentsManualUpdateResponse {
    /// The identifier for the payment
    pub payment_id: id_type::PaymentId,
    /// The identifier for the payment attempt
    pub attempt_id: String,
    /// Merchant ID
    #[schema(value_type = String)]
    pub merchant_id: id_type::MerchantId,
    /// The status of the attempt
    pub attempt_status: enums::AttemptStatus,
    /// Error code of the connector
    pub error_code: Option<String>,
    /// Error message of the connector
    pub error_message: Option<String>,
    /// Error reason of the connector
    pub error_reason: Option<String>,
    /// A unique identifier for a payment provided by the connector
    pub connector_transaction_id: Option<String>,
    /// The amount that can be captured on the payment.
    pub amount_capturable: Option<MinorUnit>,
    /// The amount that has been captured on the payment.
    pub amount_captured: Option<MinorUnit>,
}

/// Request to manually update payment status from the Review or Conflicted state (Dashboard API)
#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, ToSchema)]
pub struct PaymentsManualStatusUpdateRequest {
    /// The target status to transition to. From `review`, only Succeeded or Failed are valid;
    /// from `conflicted`, the valid subset is returned by the `/manual-status-update` (GET)
    /// eligibility check.
    pub intent_status: enums::ManualUpdateIntentStatus,
}

/// Response for manual payment status update (Dashboard API)
#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, ToSchema)]
pub struct PaymentsManualStatusUpdateResponse {
    /// The identifier for the payment
    pub payment_id: id_type::PaymentId,
    /// The identifier for the payment attempt
    pub attempt_id: String,
    /// The updated status of the intent
    pub intent_status: enums::IntentStatus,
    /// The updated status of the attempt
    pub attempt_status: enums::AttemptStatus,
}

/// Response listing which statuses a payment is currently eligible for a manual status update
/// to. Only returned for payments in the `conflicted` state.
#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, ToSchema)]
pub struct PaymentsManualStatusUpdateEligibleStatusesResponse {
    /// The identifier for the payment
    pub payment_id: id_type::PaymentId,
    /// The statuses that a manual status update for this payment may currently target,
    /// computed from the payment's capture method and requested/received/capturable amounts.
    pub eligible_statuses: HashSet<enums::ManualUpdateIntentStatus>,
}

#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
/// Indicates if 3DS method data was successfully completed or not
pub enum ThreeDsCompletionIndicator {
    /// 3DS method successfully completed
    #[serde(rename = "Y")]
    Success,
    /// 3DS method was not successful
    #[serde(rename = "N")]
    Failure,
    /// 3DS method URL was unavailable
    #[serde(rename = "U")]
    NotAvailable,
}

/// Device Channel indicating whether request is coming from App or Browser
#[derive(
    Debug,
    serde::Serialize,
    serde::Deserialize,
    Clone,
    ToSchema,
    Eq,
    PartialEq,
    Display,
    strum::EnumString,
)]
#[strum(serialize_all = "UPPERCASE")]
pub enum DeviceChannel {
    #[strum(serialize = "APP")]
    #[serde(rename = "APP")]
    App,
    #[strum(serialize = "BRW")]
    #[serde(rename = "BRW")]
    Browser,
}

/// SDK Information if request is from SDK
#[derive(Default, Debug, serde::Serialize, serde::Deserialize, Clone, ToSchema)]
pub struct SdkInformation {
    /// Unique ID created on installations of the 3DS Requestor App on a Consumer Device
    pub sdk_app_id: String,
    /// JWE Object containing data encrypted by the SDK for the DS to decrypt
    pub sdk_enc_data: String,
    /// Public key component of the ephemeral key pair generated by the 3DS SDK
    pub sdk_ephem_pub_key: HashMap<String, String>,
    /// Unique transaction identifier assigned by the 3DS SDK
    pub sdk_trans_id: String,
    /// Identifies the vendor and version for the 3DS SDK that is integrated in a 3DS Requestor App
    pub sdk_reference_number: String,
    /// Indicates maximum amount of time in minutes
    pub sdk_max_timeout: u8,
    /// Indicates the type of 3DS SDK
    pub sdk_type: Option<SdkType>,
    /// Device details for collecting Device information
    pub device_details: Option<DeviceDetails>,
}

/// Device details for collecting Device information
#[derive(Serialize, Deserialize, Debug, Clone, ToSchema)]
pub struct DeviceDetails {
    /// The device's type.
    pub device_type: Option<String>,
    /// The device's brand.
    pub device_brand: Option<String>,
    /// The device's operating system.
    pub device_os: Option<String>,
    /// The device's display.
    pub device_display: Option<String>,
}

/// Enum representing the type of 3DS SDK.
#[derive(Serialize, Deserialize, Debug, Clone, ToSchema)]
pub enum SdkType {
    #[serde(rename = "01")]
    DefaultSdk,
    #[serde(rename = "02")]
    SplitSdk,
    #[serde(rename = "03")]
    LimitedSdk,
    #[serde(rename = "04")]
    BrowserSdk,
    #[serde(rename = "05")]
    ShellSdk,
}

#[cfg(feature = "v2")]
#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, ToSchema)]
pub struct ListMethodsForPaymentsRequest {
    /// This is a 15 minute expiry token which shall be used from the client to authenticate and perform sessions from the SDK
    #[schema(max_length = 30, min_length = 30, example = "secret_k2uj3he2893eiu2d")]
    pub client_secret: Option<String>,

    /// The two-letter ISO currency code
    #[serde(deserialize_with = "parse_comma_separated", default)]
    #[schema(value_type = Option<Vec<CountryAlpha2>>, example = json!(["US", "UK", "IN"]))]
    pub accepted_countries: Option<Vec<api_enums::CountryAlpha2>>,

    /// Filter by amount
    #[schema(example = 60)]
    pub amount: Option<MinorUnit>,

    /// The three-letter ISO currency code
    #[serde(deserialize_with = "parse_comma_separated", default)]
    #[schema(value_type = Option<Vec<Currency>>,example = json!(["USD", "EUR"]))]
    pub accepted_currencies: Option<Vec<api_enums::Currency>>,

    /// Indicates whether the payment method supports recurring payments. Optional.
    #[schema(example = true)]
    pub recurring_enabled: Option<bool>,

    /// Indicates whether the payment method is eligible for card networks
    #[serde(deserialize_with = "parse_comma_separated", default)]
    #[schema(value_type = Option<Vec<CardNetwork>>, example = json!(["visa", "mastercard"]))]
    pub card_networks: Option<Vec<api_enums::CardNetwork>>,

    /// Indicates the limit of last used payment methods
    #[schema(example = 1)]
    pub limit: Option<i64>,
}

#[cfg(feature = "v2")]
#[derive(Debug, serde::Serialize, ToSchema)]
pub struct PaymentMethodListResponseForPayments {
    /// The list of payment methods that are enabled for the business profile
    pub payment_methods_enabled: Vec<ResponsePaymentMethodTypesForPayments>,

    /// The list of payment methods that are saved by the given customer
    /// This field is only returned if the customer_id is provided in the request
    #[schema(value_type = Option<Vec<CustomerPaymentMethodResponseItem>>)]
    pub customer_payment_methods: Option<Vec<payment_methods::CustomerPaymentMethodResponseItem>>,
}

#[cfg(feature = "v2")]
#[derive(Debug, Clone, serde::Serialize, ToSchema, PartialEq)]
pub struct ResponsePaymentMethodTypesForPayments {
    /// The payment method type enabled
    #[schema(example = "pay_later", value_type = PaymentMethod)]
    pub payment_method_type: common_enums::PaymentMethod,

    /// The payment method subtype enabled
    #[schema(example = "klarna", value_type = PaymentMethodType)]
    pub payment_method_subtype: common_enums::PaymentMethodType,

    /// The payment experience for the payment method
    #[schema(value_type = Option<Vec<PaymentExperience>>)]
    pub payment_experience: Option<Vec<common_enums::PaymentExperience>>,

    /// payment method subtype specific information
    #[serde(flatten)]
    #[schema(value_type = Option<PaymentMethodSubtypeSpecificData>)]
    pub extra_information: Option<payment_methods::PaymentMethodSubtypeSpecificData>,

    /// Required fields for the payment_method_type.
    /// This is the union of all the required fields for the payment method type enabled in all the connectors.
    #[schema(value_type = RequiredFieldInfo)]
    pub required_fields: Vec<payment_methods::RequiredFieldInfo>,

    /// surcharge details for this payment method type if exists
    #[schema(value_type = Option<SurchargeDetailsResponse>)]
    pub surcharge_details: Option<payment_methods::SurchargeDetailsResponse>,
}

#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, ToSchema)]
pub struct PaymentsExternalAuthenticationResponse {
    /// Indicates the transaction status
    #[serde(rename = "trans_status")]
    #[schema(value_type = TransactionStatus)]
    pub transaction_status: common_enums::TransactionStatus,
    /// Access Server URL to be used for challenge submission
    pub acs_url: Option<String>,
    /// Challenge request which should be sent to acs_url
    pub challenge_request: Option<String>,
    /// Challenge request key which should be set as form field name for creq
    pub challenge_request_key: Option<String>,
    /// Unique identifier assigned by the EMVCo(Europay, Mastercard and Visa)
    pub acs_reference_number: Option<String>,
    /// Unique identifier assigned by the ACS to identify a single transaction
    pub acs_trans_id: Option<String>,
    /// Unique identifier assigned by the 3DS Server to identify a single transaction
    pub three_dsserver_trans_id: Option<String>,
    /// Contains the JWS object created by the ACS for the ARes(Authentication Response) message
    pub acs_signed_content: Option<String>,
    /// Your 3DS requestor URL.
    pub three_ds_requestor_url: String,
    /// Merchant app declaring their URL within the CReq message so that the Authentication app can call the Merchant app after OOB authentication has occurred
    pub three_ds_requestor_app_url: Option<String>,
    /// The error message, if authentication failed.
    pub error_message: Option<String>,
}

#[derive(Default, Debug, serde::Deserialize, serde::Serialize, Clone, ToSchema)]
pub struct PaymentsApproveRequest {
    /// The identifier for the payment
    #[serde(skip)]
    pub payment_id: id_type::PaymentId,
}

#[derive(Default, Debug, serde::Deserialize, serde::Serialize, Clone, ToSchema)]
pub struct PaymentsRejectRequest {
    /// The identifier for the payment
    #[serde(skip)]
    pub payment_id: id_type::PaymentId,
}

#[derive(Default, Debug, serde::Deserialize, serde::Serialize, Clone)]
pub struct PaymentsStartRequest {
    /// Unique identifier for the payment. This ensures idempotency for multiple payments
    /// that have been done by a single merchant. This field is auto generated and is returned in the API response.
    pub payment_id: id_type::PaymentId,
    /// The identifier for the Merchant Account.
    pub merchant_id: id_type::MerchantId,
    /// The identifier for the payment transaction
    pub attempt_id: String,
}

/// Additional data that might be required by Hyperswitch.
#[cfg(feature = "v2")]
#[derive(Debug, Default, Clone, serde::Deserialize, serde::Serialize, ToSchema)]
pub struct FeatureMetadata {
    /// Redirection response coming in request as metadata field only for redirection scenarios
    #[schema(value_type = Option<RedirectResponse>)]
    pub redirect_response: Option<RedirectResponse>,
    /// Additional tags to be used for global search
    #[schema(value_type = Option<Vec<String>>)]
    pub search_tags: Option<Vec<HashedString<WithType>>>,
    /// Recurring payment details required for apple pay Merchant Token
    pub apple_pay_recurring_details: Option<ApplePayRecurringDetails>,
    /// The future merchant-initiated charges to show on the Google Pay sheet when the customer saves Google Pay. Currently used only with Stripe.
    #[schema(value_type = Option<GooglePayMitDetails>)]
    pub google_pay_mit_details: Option<common_types::payments::GooglePayMitDetails>,
    /// revenue recovery data for payment intent
    pub revenue_recovery: Option<PaymentRevenueRecoveryMetadata>,
    /// Pix QR Code expiry time for Merchants
    pub pix_additional_details: Option<PixAdditionalDetails>,
    /// Extra information like fine percentage, interest percentage etc required for Pix payment method
    pub boleto_additional_details: Option<BoletoAdditionalDetails>,
    /// Pix Automatico additional details for Push and QR flows
    pub pix_automatico_additional_details: Option<PixAutomaticoAdditionalDetails>,
    /// Extra information for Finix connector for fraud checks and risk evaluation
    pub finix_additional_details: Option<FinixAdditionalDetails>,
    /// Datatrans multi-currency processing settlement amount, currency and conversion details.
    #[cfg_attr(
        feature = "v1",
        smithy(value_type = "Option<MultiCurrencyProcessingData>")
    )]
    pub multi_currency_processing: Option<MultiCurrencyProcessingData>,
    /// Whether to skip the call to the card account updater (CAU) during network token generation. Defaults to the organization-level configuration when not provided.
    #[schema(value_type = Option<bool>, example = false)]
    pub skip_call_to_cau: Option<bool>,
}

#[cfg(feature = "v2")]
impl FeatureMetadata {
    pub fn get_retry_count(&self) -> Option<u16> {
        self.revenue_recovery
            .as_ref()
            .map(|metadata| metadata.total_retry_count)
    }
    /// Helper to extract the optional covenant_code from boleto details
    pub fn get_optional_boleto_covenant_code(&self) -> Option<Secret<String>> {
        self.boleto_additional_details
            .as_ref()
            .and_then(|boleto| boleto.covenant_code.clone())
    }
    /// Gets the Pix Automatico Push expiry time in seconds, returns error if not present
    pub fn get_pix_automatico_push_expiry_time(&self) -> Result<u32, ValidationError> {
        self.pix_automatico_additional_details
            .as_ref()
            .ok_or(ValidationError::MissingRequiredField {
                field_name: "feature_metadata.pix_automatico_additional_details".to_string(),
            })
            .and_then(|details| match details {
                PixAutomaticoAdditionalDetails::PixAutomaticoPush(push) => Ok(push.time),
                PixAutomaticoAdditionalDetails::PixAutomaticoQr(_) => {
                    Err(ValidationError::InvalidValue {
                        message: "Expected PixAutomaticoPush, found PixAutomaticoQr".to_string(),
                    })
                }
                PixAutomaticoAdditionalDetails::PixAutomaticoMit(_) => {
                    Err(ValidationError::InvalidValue {
                        message: "Expected CIT flow (PixAutomaticoPush), found MIT flow"
                            .to_string(),
                    })
                }
            })
    }

    /// Gets the optional fixed recurring mandate amount for Pix Automatico CIT flow
    pub fn get_optional_fixed_recurring_mit_amount_for_pix_automatico(
        &self,
    ) -> common_utils::errors::CustomResult<Option<MinorUnit>, ValidationError> {
        let pix_automatico = self.pix_automatico_additional_details.as_ref().ok_or(
            ValidationError::MissingRequiredField {
                field_name: "feature_metadata.pix_automatico_additional_details".to_string(),
            },
        )?;

        let mandate_details = match pix_automatico {
            PixAutomaticoAdditionalDetails::PixAutomaticoPush(push) => {
                push.mandate_details.as_ref()
            }
            PixAutomaticoAdditionalDetails::PixAutomaticoQr(qr) => qr.mandate_details.as_ref(),
            PixAutomaticoAdditionalDetails::PixAutomaticoMit(_) => {
                return Err(error_stack::report!(ValidationError::InvalidValue {
                    message: "Expected CIT flow, found MIT flow".to_string(),
                }))
            }
        };

        let mandate_details = mandate_details.ok_or(ValidationError::MissingRequiredField {
            field_name: "mandate_details".to_string(),
        })?;

        Ok(mandate_details.fixed_recurring_amount)
    }

    /// Gets the optional minimum recurring mandate amount for Pix Automatico CIT flow
    pub fn get_optional_min_recurring_amount_for_pix_automatico(
        &self,
    ) -> common_utils::errors::CustomResult<Option<MinorUnit>, ValidationError> {
        let pix_automatico = self.pix_automatico_additional_details.as_ref().ok_or(
            ValidationError::MissingRequiredField {
                field_name: "feature_metadata.pix_automatico_additional_details".to_string(),
            },
        )?;

        let mandate_details = match pix_automatico {
            PixAutomaticoAdditionalDetails::PixAutomaticoPush(push) => {
                push.mandate_details.as_ref()
            }
            PixAutomaticoAdditionalDetails::PixAutomaticoQr(qr) => qr.mandate_details.as_ref(),
            PixAutomaticoAdditionalDetails::PixAutomaticoMit(_) => {
                return Err(error_stack::report!(ValidationError::InvalidValue {
                    message: "Expected CIT flow, found MIT flow".to_string(),
                }))
            }
        };

        let mandate_details = mandate_details.ok_or(ValidationError::MissingRequiredField {
            field_name: "mandate_details".to_string(),
        })?;

        Ok(mandate_details.min_recurring_amount)
    }

    pub fn set_payment_revenue_recovery_metadata_using_api(
        self,
        payment_revenue_recovery_metadata: PaymentRevenueRecoveryMetadata,
    ) -> Self {
        Self {
            multi_currency_processing: self.multi_currency_processing,
            redirect_response: self.redirect_response,
            search_tags: self.search_tags,
            apple_pay_recurring_details: self.apple_pay_recurring_details,
            google_pay_mit_details: self.google_pay_mit_details,
            revenue_recovery: Some(payment_revenue_recovery_metadata),
            pix_additional_details: self.pix_additional_details,
            boleto_additional_details: self.boleto_additional_details,
            pix_automatico_additional_details: self.pix_automatico_additional_details,
            finix_additional_details: self.finix_additional_details,
            skip_call_to_cau: self.skip_call_to_cau,
        }
    }
    /// Extracts the Pix key and its secret value specifically from PixAdditionalDetails
    pub fn get_pix_key_and_value(&self) -> (Option<enums::PixKey>, Option<Secret<String>>) {
        let pix_key = self
            .pix_additional_details
            .as_ref()
            .and_then(|pix| match pix {
                PixAdditionalDetails::Immediate(imm) => imm.pix_key.clone(),
                PixAdditionalDetails::Scheduled(sch) => sch.pix_key.clone(),
            });
        let value = pix_key.as_ref().map(|pk| pk.get_inner_value());

        (pix_key, value)
    }
    /// Extracts the Pix key and its secret value specifically from BoletoAdditionalDetails
    pub fn get_boleto_pix_key_and_value(&self) -> (Option<enums::PixKey>, Option<Secret<String>>) {
        let pix_key = self
            .boleto_additional_details
            .as_ref()
            .and_then(|boleto| boleto.pix_key.clone());

        let value = pix_key.as_ref().map(|pk| pk.get_inner_value());

        (pix_key, value)
    }
    /// Checks if this is a Pix Automatico Journey 3 (Immediate expiration variant)
    pub fn is_pix_immediate(&self) -> bool {
        self.pix_additional_details
            .as_ref()
            .map(|details| matches!(details, PixAdditionalDetails::Immediate(_)))
            .unwrap_or(false)
    }
    /// Checks if this is a Pix Automatico Journey 4 (Scheduled expiration variant)
    pub fn is_pix_scheduled(&self) -> bool {
        self.pix_additional_details
            .as_ref()
            .map(|details| matches!(details, PixAdditionalDetails::Scheduled(_)))
            .unwrap_or(false)
    }
}

/// Additional data that might be required by Hyperswitch.
#[cfg(feature = "v1")]
#[derive(
    Debug, Default, Clone, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel, PartialEq,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct FeatureMetadata {
    /// Redirection response coming in request as metadata field only for redirection scenarios
    #[schema(value_type = Option<RedirectResponse>)]
    #[smithy(value_type = "Option<RedirectResponse>")]
    pub redirect_response: Option<RedirectResponse>,
    /// Additional tags to be used for global search
    #[schema(value_type = Option<Vec<String>>)]
    #[smithy(value_type = "Option<Vec<String>>")]
    pub search_tags: Option<Vec<HashedString<WithType>>>,
    /// Recurring payment details required for apple pay Merchant Token
    #[smithy(value_type = "Option<ApplePayRecurringDetails>")]
    pub apple_pay_recurring_details: Option<ApplePayRecurringDetails>,
    /// The future merchant-initiated charges to show on the Google Pay sheet when the customer saves Google Pay. Currently used only with Stripe.
    #[schema(value_type = Option<GooglePayMitDetails>)]
    #[smithy(value_type = "Option<GooglePayMitDetails>")]
    pub google_pay_mit_details: Option<common_types::payments::GooglePayMitDetails>,
    /// Extra information for Pix Payment Method Type like fine expiry, pix key etc
    #[smithy(value_type = "Option<PixAdditionalDetails>")]
    pub pix_additional_details: Option<PixAdditionalDetails>,
    /// Extra information like fine percentage, interest percentage etc required for Pix payment method
    #[smithy(value_type = "Option<BoletoAdditionalDetails>")]
    pub boleto_additional_details: Option<BoletoAdditionalDetails>,
    /// Pix Automatico additional details for Push Notification and QR based flows
    #[smithy(value_type = "Option<PixAutomaticoAdditionalDetails>")]
    pub pix_automatico_additional_details: Option<PixAutomaticoAdditionalDetails>,
    /// Extra information for Finix connector for fraud checks and risk evaluation
    #[smithy(value_type = "Option<FinixAdditionalDetails>")]
    pub finix_additional_details: Option<FinixAdditionalDetails>,
    /// Datatrans multi-currency processing settlement amount, currency and conversion details.
    #[smithy(value_type = "Option<MultiCurrencyProcessingData>")]
    pub multi_currency_processing: Option<MultiCurrencyProcessingData>,
    /// Whether to skip the call to the card account updater (CAU) during network token generation. Defaults to the organization-level configuration when not provided.
    #[schema(value_type = Option<bool>, example = false)]
    pub skip_call_to_cau: Option<bool>,
}

#[cfg(feature = "v1")]
impl FeatureMetadata {
    /// Helper to extract the optional covenant_code from boleto details
    pub fn get_optional_boleto_covenant_code(&self) -> Option<Secret<String>> {
        self.boleto_additional_details
            .as_ref()
            .and_then(|boleto| boleto.covenant_code.clone())
    }
    /// Gets the Pix Automatico Push expiry time in seconds, returns error if not present
    pub fn get_pix_automatico_push_expiry_time(&self) -> Result<u32, ValidationError> {
        self.pix_automatico_additional_details
            .as_ref()
            .ok_or(ValidationError::MissingRequiredField {
                field_name: "feature_metadata.pix_automatico_additional_details".to_string(),
            })
            .and_then(|details| match details {
                PixAutomaticoAdditionalDetails::PixAutomaticoPush(push) => Ok(push.time),
                PixAutomaticoAdditionalDetails::PixAutomaticoQr(_) => {
                    Err(ValidationError::InvalidValue {
                        message: "Expected PixAutomaticoPush, found PixAutomaticoQr".to_string(),
                    })
                }
                PixAutomaticoAdditionalDetails::PixAutomaticoMit(_) => {
                    Err(ValidationError::InvalidValue {
                        message: "Expected CIT flow (PixAutomaticoPush), found MIT flow"
                            .to_string(),
                    })
                }
            })
    }
    pub fn merge(self, other: Option<Self>) -> Self {
        if let Some(other) = other {
            Self {
                multi_currency_processing: self
                    .multi_currency_processing
                    .or(other.multi_currency_processing),
                redirect_response: self.redirect_response.or(other.redirect_response),
                search_tags: self.search_tags.or(other.search_tags),
                apple_pay_recurring_details: self
                    .apple_pay_recurring_details
                    .or(other.apple_pay_recurring_details),
                google_pay_mit_details: self
                    .google_pay_mit_details
                    .or(other.google_pay_mit_details),
                pix_additional_details: self
                    .pix_additional_details
                    .or(other.pix_additional_details),

                boleto_additional_details: BoletoAdditionalDetails::merge_optional(
                    self.boleto_additional_details,
                    other.boleto_additional_details,
                ),
                pix_automatico_additional_details: self
                    .pix_automatico_additional_details
                    .or(other.pix_automatico_additional_details),
                finix_additional_details: self
                    .finix_additional_details
                    .or(other.finix_additional_details),
                skip_call_to_cau: self.skip_call_to_cau.or(other.skip_call_to_cau),
            }
        } else {
            self
        }
    }
    /// Extracts the Pix key and its secret value specifically from PixAdditionalDetails
    pub fn get_pix_key_and_value(&self) -> (Option<enums::PixKey>, Option<Secret<String>>) {
        let pix_key = self
            .pix_additional_details
            .as_ref()
            .and_then(|pix| match pix {
                PixAdditionalDetails::Immediate(imm) => imm.pix_key.clone(),
                PixAdditionalDetails::Scheduled(sch) => sch.pix_key.clone(),
            });
        let value = pix_key.as_ref().map(|pk| pk.get_inner_value());

        (pix_key, value)
    }
    /// Extracts the Pix key and its secret value specifically from BoletoAdditionalDetails
    pub fn get_boleto_pix_key_and_value(&self) -> (Option<enums::PixKey>, Option<Secret<String>>) {
        let pix_key = self
            .boleto_additional_details
            .as_ref()
            .and_then(|boleto| boleto.pix_key.clone());

        let value = pix_key.as_ref().map(|pk| pk.get_inner_value());

        (pix_key, value)
    }
    /// Checks if this is a Pix Automatico Journey 3 (Immediate expiration variant)
    pub fn is_pix_immediate(&self) -> bool {
        self.pix_additional_details
            .as_ref()
            .map(|details| matches!(details, PixAdditionalDetails::Immediate(_)))
            .unwrap_or(false)
    }
    /// Checks if this is a Pix Automatico Journey 4 (Scheduled expiration variant)
    pub fn is_pix_scheduled(&self) -> bool {
        self.pix_additional_details
            .as_ref()
            .map(|details| matches!(details, PixAdditionalDetails::Scheduled(_)))
            .unwrap_or(false)
    }

    /// Gets the optional fixed recurring mandate amount for Pix Automatico CIT flow
    pub fn get_optional_fixed_recurring_mit_amount_for_pix_automatico(
        &self,
    ) -> common_utils::errors::CustomResult<Option<MinorUnit>, ValidationError> {
        let pix_automatico = self.pix_automatico_additional_details.as_ref().ok_or(
            ValidationError::MissingRequiredField {
                field_name: "feature_metadata.pix_automatico_additional_details".to_string(),
            },
        )?;

        let mandate_details = match pix_automatico {
            PixAutomaticoAdditionalDetails::PixAutomaticoPush(push) => {
                push.mandate_details.as_ref()
            }
            PixAutomaticoAdditionalDetails::PixAutomaticoQr(qr) => qr.mandate_details.as_ref(),
            PixAutomaticoAdditionalDetails::PixAutomaticoMit(_) => {
                return Err(error_stack::report!(ValidationError::InvalidValue {
                    message: "Expected CIT flow, found MIT flow".to_string(),
                }))
            }
        };

        let mandate_details = mandate_details.ok_or(ValidationError::MissingRequiredField {
            field_name: "mandate_details".to_string(),
        })?;

        Ok(mandate_details.fixed_recurring_amount)
    }

    /// Gets the optional minimum recurring mandate amount for Pix Automatico CIT flow
    pub fn get_optional_min_recurring_amount_for_pix_automatico(
        &self,
    ) -> common_utils::errors::CustomResult<Option<MinorUnit>, ValidationError> {
        let pix_automatico = self.pix_automatico_additional_details.as_ref().ok_or(
            ValidationError::MissingRequiredField {
                field_name: "feature_metadata.pix_automatico_additional_details".to_string(),
            },
        )?;

        let mandate_details = match pix_automatico {
            PixAutomaticoAdditionalDetails::PixAutomaticoPush(push) => {
                push.mandate_details.as_ref()
            }
            PixAutomaticoAdditionalDetails::PixAutomaticoQr(qr) => qr.mandate_details.as_ref(),
            PixAutomaticoAdditionalDetails::PixAutomaticoMit(_) => {
                return Err(error_stack::report!(ValidationError::InvalidValue {
                    message: "Expected CIT flow, found MIT flow".to_string(),
                }))
            }
        };

        let mandate_details = mandate_details.ok_or(ValidationError::MissingRequiredField {
            field_name: "mandate_details".to_string(),
        })?;

        Ok(mandate_details.min_recurring_amount)
    }
}

#[derive(Debug, Default, Clone, serde::Deserialize, serde::Serialize, ToSchema, PartialEq)]
/// Boleto details for this payment.
pub struct BoletoAdditionalDetails {
    /// The Boleto's due date, as `YYYY-MM-DD`.
    #[schema(value_type = Option<String>, example="2026-12-31")]
    #[serde(default, with = "common_utils::custom_serde::date_only_optional")]
    pub due_date: Option<PrimitiveDateTime>,
    /// The type of commercial document behind the boleto: what kind of transaction or contract it was issued for. Deprecated: it has been moved to `connector_metadata`.
    #[schema(value_type = Option<BoletoDocumentKind>, example="commercial_invoice")]
    pub document_kind: Option<common_enums::BoletoDocumentKind>,
    /// How the boleto can be paid: the exact amount only, a different amount, or in parts. Use `connector_metadata` instead.
    #[schema(value_type = Option<BoletoPaymentType>, example="fixed_amount", deprecated)]
    pub payment_type: Option<common_enums::BoletoPaymentType>,
    /// The covenant code: the number for the agreement between the merchant and the bank.
    #[schema(value_type = Option<String>, example="3568253")]
    pub covenant_code: Option<Secret<String>>,
    /// Pix identification details
    #[schema(
        value_type = Option<PixKey>, example = json!({
            "type": "email",
            "value": "user@example.com"
        })
    )]
    pub pix_key: Option<enums::PixKey>,
    /// Rules for applying discounts
    #[schema(value_type = Option<SantanderPaymentDiscountRules>)]
    #[serde(default)]
    pub discount_rules: Option<SantanderPaymentDiscountRules>,
    /// Rules for late payments (Interest and Fines)
    #[schema(value_type = Option<PenaltyRules>)]
    #[serde(default)]
    pub penalties: Option<PenaltyRules>,
    /// Legal or administrative actions for non-payment (Protest/Write-off)
    #[schema(value_type = Option<CollectionActions>)]
    #[serde(default)]
    pub collection_actions: Option<CollectionActions>,
    /// Constraints on how the payment can be made (Partial payments/Limits)
    #[schema(value_type = Option<BoletoPaymentTypeConstraints>)]
    #[serde(default)]
    pub payment_constraints: Option<BoletoPaymentTypeConstraints>,
    #[schema(value_type = Option<BeneficiaryDetails>)]
    #[serde(default)]
    pub beneficiary: Option<BeneficiaryDetails>,
}

impl BoletoAdditionalDetails {
    pub fn merge(self, other: Self) -> Self {
        Self {
            due_date: self.due_date.or(other.due_date),
            document_kind: self.document_kind.or(other.document_kind),
            payment_type: self.payment_type.or(other.payment_type),
            covenant_code: self.covenant_code.or(other.covenant_code),
            pix_key: self.pix_key.or(other.pix_key),
            discount_rules: self.discount_rules.or(other.discount_rules),
            penalties: self.penalties.or(other.penalties),
            collection_actions: self.collection_actions.or(other.collection_actions),
            payment_constraints: self.payment_constraints.or(other.payment_constraints),
            beneficiary: self.beneficiary.or(other.beneficiary),
        }
    }

    pub fn merge_optional(left: Option<Self>, right: Option<Self>) -> Option<Self> {
        match (left, right) {
            (Some(l), Some(r)) => Some(l.merge(r)),
            (l, r) => l.or(r),
        }
    }
}

#[derive(Debug, Default, Clone, serde::Deserialize, serde::Serialize, ToSchema, PartialEq)]
/// Finix-specific details for this payment.
pub struct FinixAdditionalDetails {
    /// The fraud session ID used for Finix fraud detection
    #[schema(value_type = Option<String>, example = "1234567890abcdef")]
    pub fraud_session_id: Option<String>,
}

#[derive(Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema)]
/// When the Pix QR code expires: a number of seconds after it's created (`immediate`) or on a date (`scheduled`).
pub enum PixAdditionalDetails {
    #[serde(rename = "immediate")]
    #[schema(title = "Immediate")]
    Immediate(ImmediateExpirationTime),
    #[serde(rename = "scheduled")]
    #[schema(title = "Scheduled")]
    Scheduled(ScheduledExpirationTime),
}

#[derive(Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema)]
/// Pix details for a QR code that expires a set number of seconds after it's created.
pub struct ImmediateExpirationTime {
    /// How many seconds after creation the QR code expires.
    #[schema(value_type = u32)]
    pub time: u32,
    /// Pix identification details
    #[schema(
        value_type = Option<PixKey>, example = json!({
            "type": "email",
            "value": "user@example.com"
        })
    )]
    pub pix_key: Option<enums::PixKey>,
}

#[derive(Eq, PartialEq, Clone, Debug, serde::Deserialize, serde::Serialize, ToSchema)]
/// Pix details for a QR code that expires on a set date.
pub struct ScheduledExpirationTime {
    /// Expiration time in terms of date, format: YYYY-MM-DD
    #[schema(value_type = String, example="2026-07-08")]
    #[serde(with = "common_utils::custom_serde::date_only")]
    pub date: PrimitiveDateTime,
    /// Days after expiration date for which the QR code remains valid
    #[schema(value_type = Option<u32>, example=10)]
    pub validity_after_expiration: Option<u32>,
    /// Pix identification details
    #[schema(
        value_type = Option<PixKey>, example = json!({
            "type": "email",
            "value": "user@example.com"
        })
    )]
    pub pix_key: Option<enums::PixKey>,
}

/// Represents the specific data for Santander Pix Automatico (recurring PIX payments)
/// Split into CIT (Customer Initiated Transaction) and MIT (Merchant Initiated Transaction) variants
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PixAutomaticoAdditionalDetails {
    /// Customer Initiated Transaction - used during mandate setup for PixAutomaticoPush Payment Method Type
    #[schema(title = "Pix Automático push")]
    PixAutomaticoPush(PixAutomaticoPushData),
    /// Customer Initiated Transaction - used during mandate setup + non 0$ mandate setup for PixAutomaticoQr Payment Method Type
    #[schema(title = "Pix Automático QR")]
    PixAutomaticoQr(PixAutomaticoQrData),
    /// Merchant Initiated Transaction - used during recurring charge creation
    #[schema(title = "Pix Automático MIT")]
    PixAutomaticoMit(PixAutomaticoMitData),
}

/// Data for PixAutomaticoPush Payment Method Type CIT (Customer Initiated Transaction) - used during mandate setup
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct PixAutomaticoPushData {
    /// Time in seconds until which the push notification is valid
    #[schema(value_type = u32, example = 3600)]
    pub time: u32,
    /// Enable retry policy for failed payments (maps to PERMITE_3R_7D if true)
    #[smithy(value_type = "Option<bool>")]
    #[schema(value_type = Option<bool>, example = true)]
    pub retry_policy: Option<bool>,
    /// Mandate details for the recurring charge
    #[smithy(value_type = "Option<SantanderMandateDetails>")]
    #[schema(value_type = Option<SantanderMandateDetails>)]
    pub mandate_details: Option<SantanderMandateDetails>,
}

/// Data for PixAutomaticoQr Payment Method Type CIT (Customer Initiated Transaction) - used during mandate setup + non 0$ mandate setup
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct PixAutomaticoQrData {
    /// Enable retry policy for failed payments (maps to PERMITE_3R_7D if true)
    #[smithy(value_type = "Option<bool>")]
    #[schema(value_type = Option<bool>, example = true)]
    pub retry_policy: Option<bool>,
    /// Mandate details for the recurring charge
    #[smithy(value_type = "Option<SantanderMandateDetails>")]
    #[schema(value_type = Option<SantanderMandateDetails>)]
    pub mandate_details: Option<SantanderMandateDetails>,
}

/// Data for Santander Pix Automatico MIT (Merchant Initiated Transaction) - used during recurring charge creation
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct PixAutomaticoMitData {
    /// Receiver details for the recurring charge
    #[smithy(value_type = "Option<SantanderPixAutomaticoReceiverDetails>")]
    #[schema(value_type = Option<SantanderPixAutomaticoReceiverDetails>)]
    pub receiver_details: Option<SantanderPixAutomaticoReceiverDetails>,
    /// Execution date for the mandate charge (maps to data_de_vencimento). Format: YYYY-MM-DD.
    /// If not provided, defaults to current date + 1 day.
    #[schema(value_type = Option<String>, example = "2026-12-31")]
    #[serde(default, with = "common_utils::custom_serde::date_only_optional")]
    pub mandate_execution_date: Option<PrimitiveDateTime>,
    /// Whether to automatically adjust the due date to the next business day if it falls on a non-business day.
    /// Maps to ajuste_dia_util in Santander API. Defaults to true if not provided.
    #[smithy(value_type = "Option<bool>")]
    #[schema(value_type = Option<bool>, example = true)]
    pub auto_adjust_date: Option<bool>,
}

/// The terms of a Pix Automático mandate with Santander.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct SantanderMandateDetails {
    /// Fixed amount for each recurring charge in minor units (e.g., cents). If not provided, the mandate will allow variable amounts.
    #[schema(value_type = Option<u64>, example = 6540)]
    #[smithy(value_type = "Option<MinorUnit>")]
    pub fixed_recurring_amount: Option<MinorUnit>,
    /// Minimum amount for each recurring charge in minor units (e.g., cents). If not provided, there will be no minimum limit on the amount.
    #[schema(value_type = Option<u64>, example = 6540)]
    #[smithy(value_type = "Option<MinorUnit>")]
    pub min_recurring_amount: Option<MinorUnit>,
    /// Start date for the recurring charges. Format: YYYY-MM-DD. If not provided, the mandate will be valid immediately.
    #[schema(value_type = Option<String>, example="2026-12-31")]
    #[serde(default, with = "common_utils::custom_serde::date_only_optional")]
    pub start_date: Option<PrimitiveDateTime>,
    /// End date for the recurring charges. Format: YYYY-MM-DD. If not provided, the mandate will be valid indefinitely.
    #[schema(value_type = Option<String>, example="2026-12-31")]
    #[serde(default, with = "common_utils::custom_serde::date_only_optional")]
    pub end_date: Option<PrimitiveDateTime>,
    /// Frequency of the recurring charges (e.g., weekly, monthly). If not provided, defaults to monthly.
    #[schema(value_type = Option<SantanderMandatePeriodicity>, example = "weekly")]
    #[smithy(value_type = "Option<SantanderMandatePeriodicity>")]
    pub periodicity: Option<SantanderMandatePeriodicity>,
}

/// How often the mandate is charged.
#[derive(
    Debug, Default, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
#[serde(rename_all = "snake_case")]
pub enum SantanderMandatePeriodicity {
    /// Every week
    Weekly,
    /// Every month
    #[default]
    Monthly,
    /// Every 3 months
    Quarterly,
    /// Every 6 months
    Semiannually,
    /// Every year
    Annually,
}

/// Account type for Santander Pix Automatico recurring charges
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum AccountType {
    /// Checking account (Conta Corrente)
    Current,
    /// Savings account (Conta Poupança)
    Savings,
    /// Payment account (Conta Pagamento)
    Payment,
}

/// Represents the receiver details for Santander Pix Automatico recurring charges
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct SantanderPixAutomaticoReceiverDetails {
    /// Branch code (agencia) of the receiver's bank account
    #[smithy(value_type = "Option<String>")]
    #[schema(value_type = Option<String>, example = "0001")]
    pub branch_code: Option<Secret<String>>,
    /// Account number (conta) of the receiver
    #[smithy(value_type = "Option<String>")]
    #[schema(value_type = Option<String>, example = "130333323")]
    pub account_number: Option<Secret<String>>,
    /// Account type (tipoConta) - CORRENTE, POUPANCA, or PAGAMENTO
    #[smithy(value_type = "Option<AccountType>")]
    #[schema(value_type = Option<AccountType>)]
    pub account_type: Option<AccountType>,
}

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel, PartialEq)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
/// Recurring payment details shown in the Apple Pay payment sheet, used for Apple Pay merchant tokens.
pub struct ApplePayRecurringDetails {
    /// A description of the recurring payment that Apple Pay displays to the user in the payment sheet
    #[smithy(value_type = "String")]
    pub payment_description: String,
    /// The regular billing cycle for the recurring payment, including start and end dates, an interval, and an interval count
    #[smithy(value_type = "ApplePayRegularBillingDetails")]
    pub regular_billing: ApplePayRegularBillingDetails,
    /// A localized billing agreement that the payment sheet displays to the user before the user authorizes the payment
    #[smithy(value_type = "Option<String>")]
    pub billing_agreement: Option<String>,
    /// A URL to a web page where the user can update or delete the payment method for the recurring payment
    #[schema(value_type = String, example = "https://hyperswitch.io")]
    #[smithy(value_type = "String")]
    pub management_url: common_utils::types::Url,
}

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel, PartialEq)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
/// The regular billing cycle for the recurring payment: start and end dates, and the interval.
pub struct ApplePayRegularBillingDetails {
    /// The label that Apple Pay displays to the user in the payment sheet with the recurring details
    pub label: String,
    /// The date of the first payment, as an ISO 8601 date-time.
    #[schema(example = "2023-09-10T23:59:59Z")]
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    #[smithy(value_type = "Option<String>")]
    pub recurring_payment_start_date: Option<PrimitiveDateTime>,
    /// The date of the final payment, as an ISO 8601 date-time.
    #[schema(example = "2023-09-10T23:59:59Z")]
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    #[smithy(value_type = "Option<String>")]
    pub recurring_payment_end_date: Option<PrimitiveDateTime>,
    /// The amount of time — in calendar units, such as day, month, or year — that represents a fraction of the total payment interval
    #[smithy(value_type = "Option<RecurringPaymentIntervalUnit>")]
    pub recurring_payment_interval_unit: Option<RecurringPaymentIntervalUnit>,
    /// The number of interval units that make up the total payment interval
    #[smithy(value_type = "Option<i32>")]
    pub recurring_payment_interval_count: Option<i32>,
}

#[derive(
    Debug, Clone, Eq, PartialEq, serde::Deserialize, serde::Serialize, ToSchema, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
/// The calendar unit for the billing interval.
pub enum RecurringPaymentIntervalUnit {
    Year,
    Month,
    Day,
    Hour,
    Minute,
}

/// The result of the fraud check (FRM). Present only when a fraud check ran on this payment.
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize, PartialEq, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct FrmMessage {
    /// The name of the fraud check provider.
    #[smithy(value_type = "String")]
    pub frm_name: String,
    /// The fraud check provider's ID for the check.
    #[smithy(value_type = "Option<String>")]
    pub frm_transaction_id: Option<String>,
    /// When the check ran: `pre_frm` (before authorization) or `post_frm` (after authorization).
    #[smithy(value_type = "Option<String>")]
    pub frm_transaction_type: Option<String>,
    /// The result: `fraud`, `manual_review`, `pending`, `legit` or `transaction_failure`.
    #[smithy(value_type = "Option<String>")]
    pub frm_status: Option<String>,
    /// The risk score from the provider.
    #[smithy(value_type = "Option<i32>")]
    pub frm_score: Option<i32>,
    /// The provider's reason for the result.
    #[smithy(value_type = "Option<Object>")]
    pub frm_reason: Option<serde_json::Value>,
    /// The error from the provider, if the check failed.
    #[smithy(value_type = "Option<String>")]
    pub frm_error: Option<String>,
}

#[cfg(feature = "v2")]
mod payment_id_type {
    use std::{borrow::Cow, fmt};

    use serde::{
        de::{self, Visitor},
        Deserializer,
    };

    use super::PaymentIdType;

    struct PaymentIdVisitor;
    struct OptionalPaymentIdVisitor;

    impl Visitor<'_> for PaymentIdVisitor {
        type Value = PaymentIdType;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("payment id")
        }

        fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            common_utils::id_type::GlobalPaymentId::try_from(Cow::Owned(value.to_string()))
                .map_err(de::Error::custom)
                .map(PaymentIdType::PaymentIntentId)
        }
    }

    impl<'de> Visitor<'de> for OptionalPaymentIdVisitor {
        type Value = Option<PaymentIdType>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("payment id")
        }

        fn visit_some<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
        where
            D: Deserializer<'de>,
        {
            deserializer.deserialize_any(PaymentIdVisitor).map(Some)
        }

        fn visit_none<E>(self) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            Ok(None)
        }

        fn visit_unit<E>(self) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            Ok(None)
        }
    }

    #[allow(dead_code)]
    pub(crate) fn deserialize<'a, D>(deserializer: D) -> Result<PaymentIdType, D::Error>
    where
        D: Deserializer<'a>,
    {
        deserializer.deserialize_any(PaymentIdVisitor)
    }

    #[allow(dead_code)]
    pub(crate) fn deserialize_option<'a, D>(
        deserializer: D,
    ) -> Result<Option<PaymentIdType>, D::Error>
    where
        D: Deserializer<'a>,
    {
        deserializer.deserialize_option(OptionalPaymentIdVisitor)
    }
}

#[cfg(feature = "v1")]
mod payment_id_type {
    use std::{borrow::Cow, fmt};

    use serde::{
        de::{self, Visitor},
        Deserializer,
    };

    use super::PaymentIdType;

    struct PaymentIdVisitor;
    struct OptionalPaymentIdVisitor;

    impl Visitor<'_> for PaymentIdVisitor {
        type Value = PaymentIdType;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("payment id")
        }

        fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            common_utils::id_type::PaymentId::try_from(Cow::Owned(value.to_string()))
                .map_err(de::Error::custom)
                .map(PaymentIdType::PaymentIntentId)
        }
    }

    impl<'de> Visitor<'de> for OptionalPaymentIdVisitor {
        type Value = Option<PaymentIdType>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("payment id")
        }

        fn visit_some<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
        where
            D: Deserializer<'de>,
        {
            deserializer.deserialize_any(PaymentIdVisitor).map(Some)
        }

        fn visit_none<E>(self) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            Ok(None)
        }

        fn visit_unit<E>(self) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            Ok(None)
        }
    }

    #[allow(dead_code)]
    pub(crate) fn deserialize<'a, D>(deserializer: D) -> Result<PaymentIdType, D::Error>
    where
        D: Deserializer<'a>,
    {
        deserializer.deserialize_any(PaymentIdVisitor)
    }

    pub(crate) fn deserialize_option<'a, D>(
        deserializer: D,
    ) -> Result<Option<PaymentIdType>, D::Error>
    where
        D: Deserializer<'a>,
    {
        deserializer.deserialize_option(OptionalPaymentIdVisitor)
    }
}

pub mod amount {
    use serde::de;

    use super::Amount;
    struct AmountVisitor;
    struct OptionalAmountVisitor;
    use crate::payments::MinorUnit;

    // This is defined to provide guarded deserialization of amount
    // which itself handles zero and non-zero values internally
    impl de::Visitor<'_> for AmountVisitor {
        type Value = Amount;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(formatter, "amount as integer")
        }

        fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            let v = i64::try_from(v).map_err(|_| {
                E::custom(format!(
                    "invalid value `{v}`, expected an integer between 0 and {}",
                    i64::MAX
                ))
            })?;
            self.visit_i64(v)
        }

        fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            if v.is_negative() {
                return Err(E::custom(format!(
                    "invalid value `{v}`, expected a positive integer"
                )));
            }
            Ok(Amount::from(MinorUnit::new(v)))
        }
    }

    impl<'de> de::Visitor<'de> for OptionalAmountVisitor {
        type Value = Option<Amount>;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(formatter, "option of amount (as integer)")
        }

        fn visit_some<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
        where
            D: serde::Deserializer<'de>,
        {
            deserializer.deserialize_i64(AmountVisitor).map(Some)
        }

        fn visit_none<E>(self) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            Ok(None)
        }
    }

    #[allow(dead_code)]
    pub(crate) fn deserialize<'de, D>(deserializer: D) -> Result<Amount, D::Error>
    where
        D: de::Deserializer<'de>,
    {
        deserializer.deserialize_any(AmountVisitor)
    }
    pub(crate) fn deserialize_option<'de, D>(deserializer: D) -> Result<Option<Amount>, D::Error>
    where
        D: de::Deserializer<'de>,
    {
        deserializer.deserialize_option(OptionalAmountVisitor)
    }
}

#[cfg(test)]
mod tests;

#[derive(Default, Debug, serde::Deserialize, Clone, ToSchema, serde::Serialize)]
pub struct RetrievePaymentLinkRequest {
    /// It's a token used for client side verification.
    pub client_secret: Option<String>,
}

#[derive(Clone, Debug, serde::Serialize, PartialEq, ToSchema)]
/// The payment link created for this payment.
pub struct PaymentLinkResponse {
    /// URL for rendering the open payment link
    pub link: String,
    /// URL for rendering the secure payment link
    pub secure_link: Option<String>,
    /// Identifier for the payment link
    pub payment_link_id: String,
}

#[derive(Clone, Debug, serde::Serialize, ToSchema)]
pub struct RetrievePaymentLinkResponse {
    /// Identifier for Payment Link
    pub payment_link_id: String,
    /// Identifier for the associated Payment
    #[schema(value_type = String)]
    pub payment_id: id_type::PaymentId,
    /// Identifier for Merchant
    #[schema(value_type = String)]
    pub merchant_id: id_type::MerchantId,
    /// Identifier for the processor merchant
    #[schema(value_type = Option<String>)]
    pub processor_merchant_id: Option<id_type::MerchantId>,
    /// Identifier for the business profile
    #[schema(value_type = Option<String>)]
    pub profile_id: Option<id_type::ProfileId>,
    /// Open payment link (without any security checks and listing SPMs)
    pub link_to_pay: String,
    /// The payment amount. Amount for the payment in the lowest denomination of the currency
    #[schema(value_type = i64, example = 6540)]
    pub amount: MinorUnit,
    /// Date and time of Payment Link creation
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub created_at: PrimitiveDateTime,
    /// Date and time of Expiration for Payment Link
    #[serde(with = "common_utils::custom_serde::iso8601::option")]
    pub expiry: Option<PrimitiveDateTime>,
    /// Description for Payment Link
    pub description: Option<String>,
    /// Status Of the Payment Link
    pub status: PaymentLinkStatus,
    #[schema(value_type = Option<Currency>)]
    pub currency: Option<api_enums::Currency>,
    /// Secure payment link (with security checks and listing saved payment methods)
    pub secure_link: Option<String>,
}

#[derive(Clone, Debug, serde::Deserialize, ToSchema, serde::Serialize)]
pub struct PaymentLinkInitiateRequest {
    #[schema(value_type = String)]
    pub merchant_id: id_type::MerchantId,
    #[schema(value_type = String)]
    pub payment_id: id_type::PaymentId,
}

#[derive(Debug, serde::Serialize)]
#[serde(untagged)]
pub enum PaymentLinkData {
    PaymentLinkDetails(Box<PaymentLinkDetails>),
    PaymentLinkStatusDetails(Box<PaymentLinkStatusDetails>),
}

#[derive(Debug, serde::Serialize, serde::Deserialize, Clone)]
pub struct PaymentLinkDetails {
    pub amount: StringMajorUnit,
    pub currency: api_enums::Currency,
    pub pub_key: String,
    pub client_secret: String,
    pub payment_id: id_type::PaymentId,
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub session_expiry: PrimitiveDateTime,
    pub merchant_logo: String,
    pub return_url: String,
    pub merchant_name: String,
    pub order_details: Option<Vec<OrderDetailsWithStringAmount>>,
    pub max_items_visible_after_collapse: i8,
    pub theme: String,
    pub merchant_description: Option<String>,
    pub sdk_layout: String,
    pub display_sdk_only: bool,
    pub hide_card_nickname_field: bool,
    pub show_card_form_by_default: bool,
    pub locale: Option<String>,
    pub transaction_details: Option<Vec<admin::PaymentLinkTransactionDetails>>,
    pub background_image: Option<admin::PaymentLinkBackgroundImageConfig>,
    pub details_layout: Option<api_enums::PaymentLinkDetailsLayout>,
    pub branding_visibility: Option<bool>,
    pub payment_button_text: Option<String>,
    pub skip_status_screen: Option<bool>,
    pub custom_message_for_card_terms: Option<String>,
    pub custom_message_for_payment_method_types:
        Option<common_types::payments::PaymentMethodsConfig>,
    pub payment_button_colour: Option<String>,
    pub payment_button_text_colour: Option<String>,
    pub background_colour: Option<String>,
    pub sdk_ui_rules: Option<HashMap<String, HashMap<String, String>>>,
    pub status: api_enums::IntentStatus,
    pub enable_button_only_on_form_ready: bool,
    pub payment_form_header_text: Option<String>,
    pub payment_form_label_type: Option<api_enums::PaymentLinkSdkLabelType>,
    pub show_card_terms: Option<api_enums::PaymentLinkShowSdkTerms>,
    pub is_setup_mandate_flow: Option<bool>,
    pub capture_method: Option<common_enums::CaptureMethod>,
    pub setup_future_usage_applied: Option<common_enums::FutureUsage>,
    pub color_icon_card_cvc_error: Option<String>,
    pub show_merchant_name: Option<bool>,
    pub payment_methods_separator_text: Option<String>,
}

#[derive(Debug, serde::Serialize, Clone)]
pub struct SecurePaymentLinkDetails {
    pub enabled_saved_payment_method: bool,
    pub hide_card_nickname_field: bool,
    pub show_card_form_by_default: bool,
    #[serde(flatten)]
    pub payment_link_details: PaymentLinkDetails,
    pub payment_button_text: Option<String>,
    pub skip_status_screen: Option<bool>,
    pub custom_message_for_card_terms: Option<String>,
    pub custom_message_for_payment_method_types:
        Option<common_types::payments::PaymentMethodsConfig>,
    pub payment_button_colour: Option<String>,
    pub payment_button_text_colour: Option<String>,
    pub background_colour: Option<String>,
    pub sdk_ui_rules: Option<HashMap<String, HashMap<String, String>>>,
    pub enable_button_only_on_form_ready: bool,
    pub payment_form_header_text: Option<String>,
    pub payment_form_label_type: Option<api_enums::PaymentLinkSdkLabelType>,
    pub show_card_terms: Option<api_enums::PaymentLinkShowSdkTerms>,
    pub color_icon_card_cvc_error: Option<String>,
    pub payment_methods_separator_text: Option<String>,
}

#[derive(Debug, serde::Serialize)]
pub struct PaymentLinkStatusDetails {
    pub amount: StringMajorUnit,
    pub currency: api_enums::Currency,
    pub payment_id: id_type::PaymentId,
    pub merchant_logo: String,
    pub merchant_name: String,
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub created: PrimitiveDateTime,
    pub status: PaymentLinkStatusWrap,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub redirect: bool,
    pub theme: String,
    pub return_url: String,
    pub locale: Option<String>,
    pub transaction_details: Option<Vec<admin::PaymentLinkTransactionDetails>>,
    pub unified_code: Option<String>,
    pub unified_message: Option<String>,
    pub capture_method: Option<common_enums::CaptureMethod>,
    pub setup_future_usage_applied: Option<common_enums::FutureUsage>,
    pub redirect_delay_seconds: Option<u32>,
}

#[derive(Clone, Debug, serde::Deserialize, ToSchema, serde::Serialize)]
pub struct PaymentLinkListConstraints {
    /// Limit on the number of objects to return (default: 10, max: 100)
    #[serde(default)]
    pub limit: common_utils::types::list::PageSize,

    /// Number of records to skip (default: 0)
    #[serde(default)]
    pub offset: common_utils::types::list::PageOffset,

    /// Time range filter with start_time (mandatory) and optional end_time
    #[serde(flatten)]
    pub time_range: Option<TimeRange>,
}

#[derive(Clone, Debug, serde::Serialize, ToSchema)]
pub struct PaymentLinkListResponse {
    /// The number of payment links included in the current page
    pub size: usize,
    /// The total number of payment links matching the given filters
    pub total_count: i64,
    /// The list of payment link response objects
    pub data: Vec<RetrievePaymentLinkResponse>,
}

/// Configure a custom payment link for the particular payment
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize, PartialEq, ToSchema)]
pub struct PaymentCreatePaymentLinkConfig {
    #[serde(flatten)]
    #[schema(value_type = Option<PaymentLinkConfigRequest>)]
    /// Theme config for the particular payment
    pub theme_config: admin::PaymentLinkConfigRequest,
}

#[derive(Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize, Clone, ToSchema)]
pub struct OrderDetailsWithStringAmount {
    /// Name of the product that is being purchased
    #[schema(max_length = 255, example = "shirt")]
    pub product_name: String,
    /// The quantity of the product to be purchased
    #[schema(example = 1)]
    pub quantity: u16,
    /// The price of one unit of the item.
    pub amount: StringMajorUnit,
    /// Product Image link
    pub product_img_link: Option<String>,
}

/// Status Of the Payment Link
#[derive(PartialEq, Debug, Clone, serde::Serialize, serde::Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PaymentLinkStatus {
    Active,
    Expired,
}

#[derive(PartialEq, Debug, Clone, serde::Serialize, serde::Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[serde(untagged)]
pub enum PaymentLinkStatusWrap {
    PaymentLinkStatus(PaymentLinkStatus),
    IntentStatus(api_enums::IntentStatus),
}

#[derive(Debug, Default, serde::Deserialize, serde::Serialize, Clone, ToSchema)]
pub struct ExtendedCardInfoResponse {
    // Encrypted customer payment method data
    pub payload: String,
}

#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct ClickToPaySessionResponse {
    /// Your DPA ID with the Click to Pay service.
    #[smithy(value_type = "String")]
    pub dpa_id: String,
    /// Your DPA name, shown to the customer in Click to Pay.
    #[smithy(value_type = "String")]
    pub dpa_name: String,
    /// The locale for the Click to Pay screens.
    #[smithy(value_type = "String")]
    pub locale: String,
    /// The card networks accepted through Click to Pay.
    #[schema(value_type = Vec<CardNetwork>, example = "[Visa, Mastercard]")]
    #[smithy(value_type = "Vec<CardNetwork>")]
    pub card_brands: HashSet<api_enums::CardNetwork>,
    /// Your acquirer's BIN.
    #[smithy(value_type = "String")]
    pub acquirer_bin: String,
    /// Your merchant ID with your acquirer.
    #[smithy(value_type = "String")]
    pub acquirer_merchant_id: String,
    /// Your merchant category code.
    #[smithy(value_type = "Option<String>")]
    pub merchant_category_code: Option<String>,
    /// Your country, as a two-letter ISO country code.
    #[smithy(value_type = "String")]
    pub merchant_country_code: String,
    /// The payment amount, in major units, for example `38.02`.
    #[schema(value_type = String, example = "38.02")]
    #[smithy(value_type = "String")]
    pub transaction_amount: StringMajorUnit,
    /// The payment currency.
    #[schema(value_type = Currency)]
    #[smithy(value_type = "Currency")]
    pub transaction_currency_code: common_enums::Currency,
    /// The customer's phone number.
    #[schema(value_type = Option<String>, max_length = 255, example = "9123456789")]
    #[smithy(value_type = "Option<String>")]
    pub phone_number: Option<Secret<String>>,
    /// The customer's email address.
    #[schema(max_length = 255, value_type = Option<String>, example = "johntest@test.com")]
    #[smithy(value_type = "Option<String>")]
    pub email: Option<Email>,
    /// The country code of the customer's phone number.
    #[smithy(value_type = "Option<String>")]
    pub phone_country_code: Option<String>,
    /// provider Eg: Visa, Mastercard
    #[schema(value_type = Option<CtpServiceProvider>)]
    #[smithy(value_type = "Option<CtpServiceProvider>")]
    pub provider: Option<api_enums::CtpServiceProvider>,
    /// Your DPA client ID with the Click to Pay service.
    #[smithy(value_type = "Option<String>")]
    pub dpa_client_id: Option<String>,
}

#[cfg(feature = "v1")]
#[derive(Debug, serde::Deserialize, Clone, ToSchema)]
pub struct PaymentsEligibilityCheckRequest {
    /// The identifier for the payment
    /// Added in the payload for ApiEventMetrics, populated from the path param
    #[serde(skip)]
    pub payment_id: id_type::PaymentId,
    /// Token used for client side verification
    #[schema(value_type = String, example = "pay_U42c409qyHwOkWo3vK60_secret_el9ksDkiB8hi6j9N78yo")]
    pub client_secret: Option<Secret<String>>,
    /// The payment method to be used for the payment
    #[schema(value_type = PaymentMethod, example = "wallet")]
    pub payment_method_type: api_enums::PaymentMethod,
    /// The payment method type to be used for the payment
    #[schema(value_type = Option<PaymentMethodType>)]
    pub payment_method_subtype: Option<api_enums::PaymentMethodType>,
    /// The payment instrument data for eligibility check
    #[serde(with = "eligibility_payment_method_data_serde", default)]
    pub payment_method_data: Option<EligibilityPaymentMethodDataRequest>,
    /// The browser information for the payment
    #[schema(value_type = Option<BrowserInformation>)]
    pub browser_info: Option<BrowserInformation>,
    /// The payment token to look up the saved payment method
    /// When provided, the system will fetch the payment method data from the locker/vault.
    /// Must not be blank, and must not be sent together with `payment_method_data`.
    #[schema(value_type = String, example = "token_abc123xyz")]
    pub payment_token: Option<Secret<String>>,
}

#[cfg(feature = "v1")]
impl PaymentsEligibilityCheckRequest {
    /// Validates that exactly one of `payment_token` or `payment_method_data` is provided,
    /// and that a provided `payment_token` is not blank
    pub fn validate_payment_method_input(
        &self,
    ) -> common_utils::errors::CustomResult<(), ValidationError> {
        let has_payment_token = self.payment_token.is_some();
        let is_payment_token_blank = self
            .payment_token
            .as_ref()
            .is_some_and(|payment_token| payment_token.peek().trim().is_empty());
        let has_payment_method_data = self
            .payment_method_data
            .as_ref()
            .and_then(|pmd| pmd.payment_method_data.as_ref())
            .is_some();

        common_utils::fp_utils::when(is_payment_token_blank, || {
            Err(error_stack::report!(
                ValidationError::IncorrectValueProvided {
                    field_name: "payment_token".into(),
                }
            ))
        })?;

        common_utils::fp_utils::when(has_payment_token && has_payment_method_data, || {
            Err(error_stack::report!(ValidationError::InvalidValue {
                message: "Only one of payment_token or payment_method_data should be provided"
                    .to_string(),
            }))
        })?;

        common_utils::fp_utils::when(!has_payment_token && !has_payment_method_data, || {
            Err(error_stack::report!(
                ValidationError::MissingRequiredField {
                    field_name: "Either payment_token or payment_method_data".to_string(),
                }
            ))
        })
    }
}

/// Card data for eligibility check — only card_number is required, no CVV needed
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize, ToSchema, Eq, PartialEq)]
pub struct EligibilityCard {
    /// The card number.
    #[schema(value_type = String, example = "4242424242424242")]
    pub card_number: CardNumber,

    /// The card's expiry month.
    #[schema(value_type = Option<String>, example = "12")]
    pub card_exp_month: Option<Secret<String>>,

    /// The card's expiry year.
    #[schema(value_type = Option<String>, example = "30")]
    pub card_exp_year: Option<Secret<String>>,

    /// The card's CVC/CVV
    #[schema(value_type = Option<String>, example = "123")]
    pub card_cvc: Option<Secret<String>>,

    /// The cardholder's name.
    #[schema(value_type = Option<String>, example = "John Test")]
    pub card_holder_name: Option<Secret<String>>,

    /// The name of the issuer of card
    #[schema(example = "chase")]
    pub card_issuer: Option<String>,

    /// The card network for the card
    #[schema(value_type = Option<CardNetwork>, example = "Visa")]
    pub card_network: Option<api_enums::CardNetwork>,

    #[schema(example = "CREDIT")]
    pub card_type: Option<String>,

    #[schema(example = "INDIA")]
    pub card_issuing_country: Option<String>,

    #[schema(example = "IN")]
    pub card_issuing_country_code: Option<String>,

    #[schema(example = "JP_AMEX")]
    pub bank_code: Option<String>,

    /// The card holder's nickname.
    #[schema(value_type = Option<String>, example = "John Test")]
    pub nick_name: Option<Secret<String>>,
}

/// BIN-only input for the eligibility check. Enables BIN-level blocklist and profile-config
/// blocking without the client having to share the full card number; fingerprint-level
/// (exact-card) blocking requires the full card number via the `card` variant instead.
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize, ToSchema, Eq, PartialEq)]
pub struct EligibilityCardBin {
    /// The card BIN: the leading 6 to 10 digits of the card number
    #[schema(value_type = String, example = "42424242")]
    pub card_bin: CardBin,
}

/// Payment method data for eligibility check
#[derive(
    Debug, Clone, serde::Deserialize, serde::Serialize, ToSchema, Eq, PartialEq, SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum EligibilityPaymentMethodData {
    #[schema(title = "Card")]
    #[smithy(value_type = "EligibilityCard")]
    Card(EligibilityCard),
    #[schema(title = "Card BIN")]
    #[smithy(value_type = "EligibilityCardBin")]
    CardBin(EligibilityCardBin),
    #[schema(title = "Card redirect")]
    #[smithy(value_type = "CardRedirectData")]
    CardRedirect(CardRedirectData),
    #[schema(title = "Wallet")]
    Wallet(WalletData),
    #[schema(title = "Pay later")]
    #[smithy(value_type = "PayLaterData")]
    PayLater(PayLaterData),
    #[schema(title = "Bank redirect")]
    #[smithy(value_type = "BankRedirectData")]
    BankRedirect(BankRedirectData),
    #[schema(title = "Bank debit")]
    #[smithy(value_type = "BankDebitData")]
    BankDebit(BankDebitData),
    #[schema(title = "Bank transfer")]
    #[smithy(value_type = "BankTransferData")]
    BankTransfer(Box<BankTransferData>),
    #[schema(title = "Real-time payment")]
    #[smithy(value_type = "RealTimePaymentData")]
    RealTimePayment(Box<RealTimePaymentData>),
    #[schema(title = "Crypto")]
    #[smithy(value_type = "CryptoData")]
    Crypto(CryptoData),
    #[schema(title = "Mandate payment")]
    #[smithy(value_type = "smithy.api#Unit")]
    MandatePayment,
    #[schema(title = "Reward")]
    #[smithy(value_type = "smithy.api#Unit")]
    Reward,
    #[schema(title = "Upi")]
    #[smithy(value_type = "UpiData")]
    Upi(UpiData),
    #[schema(title = "Voucher")]
    #[smithy(value_type = "VoucherData")]
    Voucher(VoucherData),
    #[schema(title = "Gift card")]
    #[smithy(value_type = "GiftCardData")]
    GiftCard(Box<GiftCardData>),
    #[schema(title = "Card token")]
    #[smithy(value_type = "CardToken")]
    CardToken(CardToken),
    #[schema(title = "Open banking")]
    #[smithy(value_type = "OpenBankingData")]
    OpenBanking(OpenBankingData),
    #[schema(title = "Mobile payment")]
    #[smithy(value_type = "MobilePaymentData")]
    MobilePayment(MobilePaymentData),
    #[schema(title = "Network token")]
    NetworkToken(NetworkTokenData),
}

/// Custom deserializer for `Option<EligibilityPaymentMethodDataRequest>`.
/// Required to catch deserialization errors: bare #[serde(flatten)] on
/// Option<ExternallyTaggedEnum> uses FlatMapDeserializer which swallows all
/// errors and returns None, hiding malformed card data.
#[cfg(feature = "v1")]
mod eligibility_payment_method_data_serde {
    use super::*;

    pub fn deserialize<'de, D>(
        deserializer: D,
    ) -> Result<Option<EligibilityPaymentMethodDataRequest>, D::Error>
    where
        D: Deserializer<'de>,
    {
        // Intermediate struct: flatten into raw serde_json::Value so errors are
        // preserved — FlatMapDeserializer only swallows errors on typed enums,
        // not on Value.
        #[derive(serde::Deserialize, Debug)]
        struct __Inner {
            billing: Option<Address>,
            #[serde(flatten)]
            payment_method_data: Option<serde_json::Value>,
        }

        let parsed = Option::<__Inner>::deserialize(deserializer)?;

        let inner = match parsed {
            None => return Ok(None),
            Some(inner) => inner,
        };

        let payment_method_data = if let Some(value) = inner.payment_method_data {
            // Even when no payment method data is sent, flatten produces Some(Object {})
            if let serde_json::Value::Object(ref map) = value {
                if map.is_empty() {
                    None
                } else {
                    Some(
                        serde_json::from_value::<EligibilityPaymentMethodData>(value)
                            .map_err(|e| de::Error::custom(e.to_string()))?,
                    )
                }
            } else {
                return Err(de::Error::custom("Expected a map for payment_method_data"));
            }
        } else {
            None
        };

        // Return None if both billing and payment_method_data are absent
        if payment_method_data.is_none() && inner.billing.is_none() {
            return Ok(None);
        }

        Ok(Some(EligibilityPaymentMethodDataRequest {
            payment_method_data,
            billing: inner.billing,
        }))
    }
}

/// Payment method data request for eligibility check
#[derive(
    Debug, Clone, serde::Deserialize, serde::Serialize, ToSchema, Eq, PartialEq, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct EligibilityPaymentMethodDataRequest {
    #[serde(flatten)]
    #[smithy(value_type = "Option<EligibilityPaymentMethodData>")]
    pub payment_method_data: Option<EligibilityPaymentMethodData>,
    /// billing details for the payment method.
    /// This billing details will be passed to the processor as billing address.
    /// If not passed, then payment.billing will be considered
    pub billing: Option<Address>,
}

#[derive(Debug, serde::Serialize, Clone, ToSchema)]
pub struct PaymentsEligibilityCheckResponse {
    /// The identifier for the payment
    #[schema(value_type = String)]
    pub payment_id: id_type::PaymentId,
    /// Next action to be performed by the SDK
    pub sdk_next_action: SdkNextAction,
}

/// Request body for the eligibility endpoint.
/// Combines eligibility checks with external surcharge calculation in a single call.
#[cfg(feature = "v1")]
#[derive(Debug, Clone, serde::Deserialize, ToSchema)]
pub struct PaymentsEligibilityRequest {
    /// The identifier for the payment
    /// Added in the payload for ApiEventMetrics, populated from the path param
    #[serde(skip)]
    pub payment_id: id_type::PaymentId,
    /// Token used for client side verification
    #[schema(value_type = String, example = "pay_U42c409qyHwOkWo3vK60_secret_el9ksDkiB8hi6j9N78yo")]
    pub client_secret: Option<Secret<String>>,
    /// The payment method to be used for the payment
    #[schema(value_type = PaymentMethod, example = "card")]
    pub payment_method_type: api_enums::PaymentMethod,
    /// The payment method type to be used for the payment
    #[schema(value_type = Option<PaymentMethodType>)]
    pub payment_method_subtype: Option<api_enums::PaymentMethodType>,
    /// The payment instrument data for eligibility check and surcharge BIN lookup. Send either this or `payment_token`.
    #[serde(with = "eligibility_payment_method_data_serde", default)]
    pub payment_method_data: Option<EligibilityPaymentMethodDataRequest>,
    /// The browser information for the payment
    #[schema(value_type = Option<BrowserInformation>)]
    pub browser_info: Option<BrowserInformation>,
    /// The payment token to look up the saved payment method.
    /// Must not be blank, and must not be sent together with `payment_method_data`.
    #[schema(value_type = String, example = "token_abc123xyz")]
    pub payment_token: Option<Secret<String>>,
}

#[cfg(feature = "v1")]
impl From<PaymentsEligibilityRequest> for PaymentsEligibilityCheckRequest {
    fn from(req: PaymentsEligibilityRequest) -> Self {
        Self {
            payment_id: req.payment_id,
            client_secret: req.client_secret,
            payment_method_type: req.payment_method_type,
            payment_method_subtype: req.payment_method_subtype,
            payment_method_data: req.payment_method_data,
            browser_info: req.browser_info,
            payment_token: req.payment_token,
        }
    }
}

/// Response body for the eligibility endpoint.
#[cfg(feature = "v1")]
#[derive(Debug, serde::Serialize, Clone, ToSchema)]
pub struct PaymentsEligibilityResponse {
    /// The identifier for the payment
    #[schema(value_type = String)]
    pub payment_id: id_type::PaymentId,
    /// Next action to be performed by the SDK
    pub sdk_next_action: SdkNextAction,
    /// Surcharge details if an external surcharge was calculated. None if eligibility was denied
    /// or no surcharge connector is configured for this merchant.
    #[schema(value_type = Option<SurchargeDetailsResponse>)]
    pub surcharge_details: Option<payment_methods::SurchargeDetailsResponse>,
    /// Payable amount details before and after any Offer Engine discount.
    /// Present when Offer Engine eligibility is evaluated.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub amount_details: Option<EligibilityAmountDetails>,
    /// Offer Engine eligibility result: selected quote ids and all eligible offers.
    /// Present when Offer Engine eligibility is evaluated.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offer_details: Option<EligibilityOfferDetails>,
}

/// Payable amount details returned during eligibility, before and after the
/// Offer Engine discount.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, ToSchema)]
pub struct EligibilityAmountDetails {
    /// Payable amount before the Offer Engine discount, in minor units.
    #[schema(value_type = i64)]
    pub total_amount: MinorUnit,
    /// Payable amount after the uplifted offer discount, in minor units.
    #[schema(value_type = i64)]
    pub net_amount: MinorUnit,
    /// Currency of the amounts.
    #[schema(value_type = Currency, example = "USD")]
    pub currency: common_enums::Currency,
}

/// Offer Engine eligibility details returned to the client.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize, ToSchema)]
pub struct EligibilityOfferDetails {
    /// Quote ids of the uplifted (selected) offers. First launch selects one.
    #[serde(default)]
    pub uplifted_offer_quote_ids: Vec<String>,
    /// All eligible offers returned to the client.
    #[serde(default)]
    pub eligible_offers: Vec<EligibleOffer>,
}

/// A single eligible offer returned to the client during eligibility.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, ToSchema)]
pub struct EligibleOffer {
    /// Quote id the client sends back in confirm to apply this offer.
    pub offer_quote_id: String,
    /// Charge-reducing offer amount, in minor units.
    #[schema(value_type = i64)]
    pub offer_amount: MinorUnit,
    /// Currency of the offer amount.
    #[schema(value_type = Currency, example = "USD")]
    pub currency: common_enums::Currency,
    /// Offer code.
    pub code: String,
    /// Offer title, if provided.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Offer description, if provided.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// Offer selection sent in a confirm request to apply an offer.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, ToSchema)]
pub struct OfferSelection {
    /// Quote ids of the offers to apply. First launch applies a single offer.
    pub offer_quote_ids: Vec<String>,
}

/// Normalized applied-offer details exposed in payment responses.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, ToSchema)]
pub struct AppliedOffer {
    /// Offer Engine merchant id the offer was applied under.
    pub offer_engine_merchant_id: String,
    /// Offer Engine transaction id (the payment attempt id used at `/apply`).
    pub offer_engine_txn_id: String,
    /// Offer Engine offer id that was applied.
    pub offer_id: String,
    /// Charge-reducing offer amount, in minor units.
    #[schema(value_type = i64)]
    pub offer_amount: MinorUnit,
    /// Currency of the offer amount.
    #[schema(value_type = Currency, example = "USD")]
    pub currency: common_enums::Currency,
}

#[cfg(feature = "v2")]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PaymentRevenueRecoveryMetadata {
    /// Total number of billing connector + recovery retries for a payment intent.
    #[schema(value_type = u16,example = "1")]
    pub total_retry_count: u16,
    /// Flag for the payment connector's call
    pub payment_connector_transmission: Option<PaymentConnectorTransmission>,
    /// Billing Connector Id to update the invoices. Absent when the transaction is recorded without merchant connector accounts.
    #[schema(value_type = Option<String>, example = "mca_1234567890")]
    pub billing_connector_id: Option<id_type::MerchantConnectorAccountId>,
    /// Payment Connector Id to retry the payments. Absent when the transaction is recorded without merchant connector accounts.
    #[schema(value_type = Option<String>, example = "mca_1234567890")]
    pub active_attempt_payment_connector_id: Option<id_type::MerchantConnectorAccountId>,
    /// Billing Connector Payment Details
    #[schema(value_type = BillingConnectorPaymentDetails)]
    pub billing_connector_payment_details: BillingConnectorPaymentDetails,
    /// Payment Method Type
    #[schema(example = "pay_later", value_type = PaymentMethod)]
    pub payment_method_type: common_enums::PaymentMethod,
    /// PaymentMethod Subtype
    #[schema(example = "klarna", value_type = PaymentMethodType)]
    pub payment_method_subtype: common_enums::PaymentMethodType,
    /// The name of the payment connector through which the payment attempt was made.
    #[schema(example = "stripe")]
    pub connector: String,
    #[schema(value_type = BillingConnectorPaymentMethodDetails)]
    /// Extra Payment Method Details that are needed to be stored
    pub billing_connector_payment_method_details: Option<BillingConnectorPaymentMethodDetails>,
    /// Invoice Next billing time
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    pub invoice_next_billing_time: Option<PrimitiveDateTime>,
    /// Invoice Next billing time
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    pub invoice_billing_started_at_time: Option<PrimitiveDateTime>,
    /// First Payment Attempt Payment Gateway Error Code
    #[schema(value_type = Option<String>, example = "card_declined")]
    pub first_payment_attempt_pg_error_code: Option<String>,
    /// First Payment Attempt Network Error Code
    #[schema(value_type = Option<String>, example = "05")]
    pub first_payment_attempt_network_decline_code: Option<String>,
    /// First Payment Attempt Network Advice Code
    #[schema(value_type = Option<String>, example = "02")]
    pub first_payment_attempt_network_advice_code: Option<String>,
    /// Revenue Recovery A/B routing: the algorithm this invoice was assigned to.
    #[schema(value_type = Option<RevenueRecoveryABAlgorithm>, example = "adaptive_retry")]
    #[serde(default)]
    pub revenue_recovery_ab_routing: Option<common_enums::RevenueRecoveryABAlgorithm>,
    /// Recovery state of an invoice whose retries the merchant triggers.
    #[schema(value_type = Option<ExternalTriggerState>)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_trigger_state: Option<common_payments_types::ExternalTriggerState>,
    /// Standardised error code of the last failed transaction of the invoice. The result of the next transaction is counted against it in the cluster data.
    #[schema(value_type = Option<StandardisedCode>)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_failure_code: Option<common_enums::StandardisedCode>,
    /// Number of merchant-initiated hard declined transactions recorded on the invoice.
    #[schema(value_type = u16, example = "0")]
    #[serde(default)]
    pub total_hard_decline_count: u16,
}

#[cfg(feature = "v2")]
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "snake_case", tag = "type", content = "value")]
pub enum BillingConnectorPaymentMethodDetails {
    Card(BillingConnectorAdditionalCardInfo),
}

#[cfg(feature = "v2")]
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, ToSchema)]
pub struct BillingConnectorAdditionalCardInfo {
    #[schema(value_type = CardNetwork, example = "Visa")]
    /// Card Network
    pub card_network: Option<common_enums::enums::CardNetwork>,
    #[schema(value_type = Option<String>, example = "JP MORGAN CHASE")]
    /// Card Issuer
    pub card_issuer: Option<String>,
    /// Funding type of the card, `credit` or `debit`, enriched from the card bin
    #[schema(value_type = Option<String>, example = "credit")]
    pub card_type: Option<String>,
    /// Country in which the card was issued, enriched from the card bin
    #[schema(value_type = Option<String>, example = "INDIA")]
    pub card_issuing_country: Option<String>,
    /// Issuer identification number of the card, retained so that any further card details can
    /// be looked up from it later
    #[schema(value_type = Option<String>, example = "424242")]
    pub card_isin: Option<String>,
}

#[cfg(feature = "v2")]
impl BillingConnectorPaymentMethodDetails {
    pub fn get_billing_connector_card_info(&self) -> Option<&BillingConnectorAdditionalCardInfo> {
        match self {
            Self::Card(card_details) => Some(card_details),
        }
    }
}

#[cfg(feature = "v2")]
impl PaymentRevenueRecoveryMetadata {
    pub fn set_payment_transmission_field_for_api_request(
        &mut self,
        payment_connector_transmission: PaymentConnectorTransmission,
    ) {
        self.payment_connector_transmission = Some(payment_connector_transmission);
    }

    /// The connector accounts the invoice is recorded against. An invoice on external triggers has
    /// none.
    pub fn get_connector_accounts(
        &self,
    ) -> Option<common_payments_types::RecoveryConnectorAccounts> {
        // An invoice recorded against connector accounts keeps the name of the account's
        // connector, so it is always one of Hyperswitch's connectors.
        let payment_connector = self.connector.parse().ok()?;
        Some(common_payments_types::RecoveryConnectorAccounts {
            billing_connector_id: self.billing_connector_id.clone()?,
            payment_connector_id: self.active_attempt_payment_connector_id.clone()?,
            connector: payment_connector,
        })
    }

    pub fn get_connector_customer_id(&self) -> String {
        self.billing_connector_payment_details
            .connector_customer_id
            .to_owned()
    }

    /// Card network of the recovery card, from the billing-connector payment method
    /// details
    pub fn get_card_network(&self) -> Option<common_enums::enums::CardNetwork> {
        self.billing_connector_payment_method_details
            .as_ref()
            .and_then(|details| details.get_billing_connector_card_info())
            .and_then(|card| card.card_network.clone())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[cfg(feature = "v2")]
pub struct BillingConnectorPaymentDetails {
    /// Payment Processor Token to process the Revenue Recovery Payment
    pub payment_processor_token: String,
    /// Billing Connector's Customer Id
    pub connector_customer_id: String,
}

// Serialize is required because the api event requires Serialize to be implemented
#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, ToSchema)]
#[serde(deny_unknown_fields)]
#[cfg(feature = "v2")]
pub struct PaymentsAttemptRecordRequest {
    /// The amount details for the payment attempt.
    pub amount_details: PaymentAttemptAmountDetails,

    #[schema(value_type = AttemptStatus, example = "charged")]
    pub status: enums::AttemptStatus,

    /// The billing details of the payment attempt. This address will be used for invoicing.
    pub billing: Option<Address>,

    /// The shipping address for the payment attempt.
    pub shipping: Option<Address>,

    /// Error details provided by the billing processor.
    pub error: Option<RecordAttemptErrorDetails>,

    /// A description for the payment attempt.
    #[schema(example = "It's my first payment request", value_type = Option<String>)]
    pub description: Option<types::Description>,

    /// A unique identifier for a payment provided by the connector.
    pub connector_transaction_id: Option<common_utils::types::ConnectorTransactionId>,

    /// The payment method type used for payment attempt.
    #[schema(value_type = PaymentMethod, example = "bank_transfer")]
    pub payment_method_type: api_enums::PaymentMethod,

    /// What is known about the connector of the transaction, which decides how it is recorded.
    #[schema(value_type = Object)]
    pub connector_details: common_payments_types::RecoveryConnectorDetails,

    /// The payment method subtype to be used for the payment. This should match with the `payment_method_data` provided
    #[schema(value_type = PaymentMethodType, example = "apple_pay")]
    pub payment_method_subtype: api_enums::PaymentMethodType,

    /// The additional payment data to be used for the payment attempt.
    pub payment_method_data: Option<RecordAttemptPaymentMethodDataRequest>,

    /// Metadata is useful for storing additional, unstructured information on an object.
    #[schema(value_type = Option<Object>, example = r#"{ "udf1": "some-value", "udf2": "some-value" }"#)]
    pub metadata: Option<untrusted_input::SecretUntrustedJson>,

    /// Additional data that might be required by hyperswitch based on the requested features by the merchants.
    pub feature_metadata: Option<PaymentAttemptFeatureMetadata>,

    /// The time at which payment attempt was created.
    #[schema(example = "2022-09-10T10:11:12Z")]
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    pub transaction_created_at: Option<PrimitiveDateTime>,

    /// payment method token at payment processor end.
    #[schema(value_type = Option<String>, example = "1234567890")]
    pub processor_payment_method_token: Option<String>,

    /// customer id at payment connector for which mandate is attached.
    #[schema(value_type = String, example = "cust_12345")]
    pub connector_customer_id: String,

    /// Number of attempts made for invoice
    #[schema(value_type = Option<u16>, example = 1)]
    pub retry_count: Option<u16>,

    /// Next Billing time of the Invoice
    #[schema(example = "2022-09-10T10:11:12Z")]
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    pub invoice_next_billing_time: Option<PrimitiveDateTime>,

    /// Next Billing time of the Invoice
    #[schema(example = "2022-09-10T10:11:12Z")]
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    pub invoice_billing_started_at_time: Option<PrimitiveDateTime>,

    /// source where the payment was triggered by
    #[schema(value_type = TriggeredBy, example = "internal" )]
    pub triggered_by: common_enums::TriggeredBy,

    #[schema(value_type = CardNetwork, example = "Visa" )]
    /// card_network
    pub card_network: Option<common_enums::CardNetwork>,

    #[schema(example = "Chase")]
    /// Card Issuer
    pub card_issuer: Option<String>,

    /// Standardised error code of the attempt, when it failed.
    #[schema(value_type = Option<StandardisedCode>)]
    pub standardised_error_code: Option<common_enums::StandardisedCode>,

    /// Whether the attempt failed with a hard decline. Set by the recovery flow, never read from a
    /// request body.
    #[serde(skip_deserializing)]
    pub is_hard_decline: bool,
}

// Serialize is required because the api event requires Serialize to be implemented
#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, ToSchema)]
#[serde(deny_unknown_fields)]
#[cfg(feature = "v2")]
pub struct RecoveryPaymentsCreate {
    /// The amount details for the payment
    pub amount_details: AmountDetails,

    /// Unique identifier of the invoice in the merchant's billing system against which the transaction is being recorded.
    #[schema(
        value_type = String,
        min_length = 30,
        max_length = 30,
        example = "invoice_mbabizu24mvu3mela5njyh"
    )]
    pub merchant_reference_id: id_type::PaymentReferenceId,

    /// Error details of a failed transaction. Required under Schedule Only Recovery (`revenue_recovery_trigger_model` is `external_triggers`) when `transaction_status` is `failure`.
    pub error: Option<ErrorDetails>,

    /// Unique identifier assigned by Hyperswitch for the custom billing connector account. The account must belong to the profile passed in the `X-Profile-Id` header. Required under Fully Managed Recovery (`revenue_recovery_trigger_model` is `internal_triggers`), and ignored under Schedule Only Recovery (`external_triggers`).
    #[schema(value_type = Option<String>, example = "mca_1234567890")]
    pub billing_merchant_connector_id: Option<id_type::MerchantConnectorAccountId>,

    /// Unique identifier assigned by Hyperswitch for the payment connector account, such as Stripe, on which the transaction was processed. The account must belong to the profile passed in the `X-Profile-Id` header. Required under Fully Managed Recovery (`revenue_recovery_trigger_model` is `internal_triggers`), and ignored under Schedule Only Recovery (`external_triggers`).
    #[schema(value_type = Option<String>, example = "mca_1234567890")]
    pub payment_merchant_connector_id: Option<id_type::MerchantConnectorAccountId>,

    /// The merchant's own identifier for the billing connector account of the invoice. Accepted, and not used yet.
    #[schema(value_type = Option<String>, example = "billing_account_main")]
    pub merchant_reference_billing_connector_id: Option<String>,

    /// The merchant's own identifier for the payment connector account on which the transaction was processed. Accepted, and not used yet.
    #[schema(value_type = Option<String>, example = "payment_account_us")]
    pub merchant_reference_payment_connector_id: Option<String>,

    /// Payment processor on which the transaction was processed. Required under Schedule Only Recovery (`revenue_recovery_trigger_model` is `external_triggers`), and ignored under Fully Managed Recovery (`internal_triggers`), where the processor comes from `payment_merchant_connector_id`.
    #[schema(value_type = Option<RecoveryConnector>, example = "stripe")]
    pub connector: Option<common_payments_types::RecoveryConnector>,

    /// Status of the transaction reported.
    #[schema(value_type = RecoveryTransactionStatus, example = "failure")]
    pub transaction_status: common_payments_types::RecoveryTransactionStatus,

    /// Amount captured by the transaction, in the lowest denomination of the currency. It is required when `transaction_status` is `partial_charged`, where it must be greater than zero and less than the order amount. For `charged` it may be omitted, and if sent it must equal the order amount. It must not be sent for a `failure`.
    #[schema(value_type = Option<i64>, example = 6540)]
    pub amount_captured: Option<MinorUnit>,

    /// Category of the merchant initiated transactions made to recover this invoice. Defaults to `recurring`.
    #[schema(value_type = Option<MitCategory>, example = "recurring")]
    pub mit_category: Option<api_enums::MitCategory>,

    /// Set to `present` if the customer was present during the transaction. Defaults to `absent`.
    #[schema(example = "absent", default = "absent", value_type = Option<PresenceOfCustomerDuringPayment>)]
    pub customer_present: Option<common_enums::PresenceOfCustomerDuringPayment>,

    /// Indicates how the payment method is intended to be used in the future. Defaults to `off_session`.
    #[schema(value_type = Option<FutureUsage>, default = "off_session", example = "off_session")]
    pub setup_future_usage: Option<api_enums::FutureUsage>,

    /// The billing details of the transaction.
    pub billing: Option<Address>,

    /// Payer details stored with the payment intent; does not create or attach a customer.
    pub customer_details: Option<CustomerDetails>,

    /// Payment method type used for the transaction.
    #[schema(value_type = PaymentMethod, example = "wallet")]
    pub payment_method_type: common_enums::PaymentMethod,

    /// The payment method subtype used for the transaction.
    #[schema(value_type = PaymentMethodType, example = "apple_pay")]
    pub payment_method_sub_type: api_enums::PaymentMethodType,

    /// The time at which the transaction was created at the payment connector.
    #[schema(example = "2022-09-10T10:11:12Z")]
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub transaction_created_at: PrimitiveDateTime,

    /// Unique identifier of the customer at the payment connector (connector customer id), with which the payment method token used for the transaction is associated.
    #[schema(value_type = String, example = "cust_12345")]
    pub connector_customer_id: Secret<String>,

    /// Invoice billing started at billing connector's end.
    #[schema(example = "2022-09-10T10:11:12Z")]
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub billing_started_at: PrimitiveDateTime,

    /// Unique identifier of the transaction at the payment connector (connector transaction id). It is used to identify the transaction among the attempts recorded for the invoice, and together with `merchant_reference_id` it has to be unique.
    #[schema(value_type = String, example = "993672945374576J")]
    pub connector_transaction_id: String,

    /// Payment method token and card details at the payment processor's end. Required unless the
    /// customer is present and the payment is on session.
    pub payment_method_data: Option<CustomRecoveryPaymentMethodData>,

    /// Allow partial authorization for this payment
    #[schema(value_type = Option<bool>, default = false)]
    pub enable_partial_authorization: Option<primitive_wrappers::EnablePartialAuthorizationBool>,

    /// Metadata is useful for storing additional, structured information on an object.
    #[schema(value_type = Option<Object>, example = r#"{ "udf1": "some-value", "udf2": "some-value" }"#)]
    pub metadata: Option<untrusted_input::SecretUntrustedJson>,
}

#[cfg(feature = "v2")]
impl RecoveryPaymentsCreate {
    /// Who started the reported transaction, when the request says both whether the customer was
    /// present and how the payment method is set up for future use.
    pub fn get_transaction_initiator(&self) -> Option<common_enums::TransactionInitiator> {
        Some(common_enums::TransactionInitiator::new(
            self.customer_present?,
            self.setup_future_usage?,
        ))
    }
}

/// Error details for the payment
#[cfg(feature = "v2")]
#[derive(Debug, serde::Serialize, serde::Deserialize, Clone, ToSchema)]
pub struct RecordAttemptErrorDetails {
    /// error code sent by billing connector.
    pub code: String,
    /// error message sent by billing connector.
    pub message: String,
    /// This field can be returned for both approved and refused Mastercard payments.
    /// This code provides additional information about the type of transaction or the reason why the payment failed.
    /// If the payment failed, the network advice code gives guidance on if and when you can retry the payment.
    pub network_advice_code: Option<String>,
    /// For card errors resulting from a card issuer decline, a brand specific 2, 3, or 4 digit code which indicates the reason the authorization failed.
    pub network_decline_code: Option<String>,
    /// A string indicating how to proceed with an network error if payment gateway provide one. This is used to understand the network error code better.
    pub network_error_message: Option<String>,
}

#[derive(Debug, Clone, Eq, PartialEq, serde::Deserialize, ToSchema)]
pub struct NullObject;

impl Serialize for NullObject {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_none()
    }
}

/// Represents external 3DS authentication data used in the payment flow.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, ToSchema)]
pub struct ExternalThreeDsData {
    /// Contains the authentication cryptogram data (CAVV or TAVV).
    #[schema(value_type = Cryptogram)]
    pub authentication_cryptogram: Cryptogram,
    /// Directory Server Transaction ID generated during the 3DS process.
    #[schema(value_type = String)]
    pub ds_trans_id: String,
    /// The version of the 3DS protocol used (e.g., "2.1.0" or "2.2.0").
    #[schema(value_type = String)]
    pub version: SemanticVersion,
    /// Electronic Commerce Indicator (ECI) value representing the 3DS authentication result.
    #[schema(value_type = String)]
    pub eci: String,
    /// Indicates the transaction status from the 3DS authentication flow.
    #[schema(value_type = TransactionStatus)]
    pub transaction_status: common_enums::TransactionStatus,
    /// Optional exemption indicator specifying the exemption type, if any, used in this transaction.
    #[schema(value_type = Option<ExemptionIndicator>)]
    pub exemption_indicator: Option<common_enums::ExemptionIndicator>,
    /// Optional network-specific parameters that may be required by certain card networks.
    #[schema(value_type = Option<NetworkParams>)]
    pub network_params: Option<NetworkParams>,
}

/// Represents the 3DS cryptogram data returned after authentication.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Cryptogram {
    /// Cardholder Authentication Verification Value (CAVV) cryptogram.
    Cavv {
        /// The authentication cryptogram provided by the issuer or ACS.
        #[schema(value_type = Option<String>)]
        authentication_cryptogram: Secret<String>,
    },
}

/// Represents additional network-level parameters for 3DS processing.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, ToSchema)]
pub struct NetworkParams {
    /// Parameters specific to Cartes Bancaires network, if applicable.
    #[schema(value_type = Option<CartesBancairesParams>)]
    pub cartes_bancaires: Option<CartesBancairesParams>,
}

/// Represents network-specific parameters for the Cartes Bancaires 3DS process.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, ToSchema)]
pub struct CartesBancairesParams {
    /// The algorithm used to generate the CAVV value.
    #[schema(value_type = Option<CavvAlgorithm>)]
    pub cavv_algorithm: common_enums::CavvAlgorithm,
    /// Exemption indicator specific to Cartes Bancaires network (e.g., "low_value", "trusted_merchant")
    #[schema(value_type = String)]
    pub cb_exemption: String,
    /// Cartes Bancaires risk score assigned during 3DS authentication.
    #[schema(value_type = i32)]
    pub cb_score: i32,
    /// Method the issuer used during authentication.
    #[schema(value_type = Option<DecoupledAuthenticationType>)]
    pub authentication_type: Option<common_enums::DecoupledAuthenticationType>,
    /// EMV 3DS transaction status reason.
    pub transaction_status_reason: Option<String>,
}

impl PaymentsUpdateMetadataRequest {
    /// Helper function to validate that at least one of `metadata` or `feature_metadata` or `connector_metadata` is present in the request
    pub fn validate(&self) -> common_utils::errors::CustomResult<(), ValidationError> {
        let Self {
            metadata,
            feature_metadata: _,
            payment_id: _,
        } = self;

        if metadata.is_none() {
            return Err(ValidationError::MissingRequiredField {
                field_name: "metadata".to_string(),
            }
            .into());
        }
        Ok(())
    }
}

/// Represents the connector-specific metadata for Santander payments, including boleto data and related rules.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct SantanderConnectorMetadataData {
    /// Boleto-specific data and rules for Santander payments
    #[smithy(value_type = "Option<SantanderBoletoData>")]
    pub boleto: Option<SantanderBoletoData>,
}

/// Represents the specific data and rules related to Santander Boleto payments, including discounts, penalties, collection actions, payment constraints, beneficiary details, and document kind.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct SantanderBoletoData {
    // Rules for applying discounts
    #[smithy(value_type = "Option<SantanderPaymentDiscountRules>")]
    #[schema(value_type = Option<SantanderPaymentDiscountRules>)]
    pub discount_rules: Option<SantanderPaymentDiscountRules>,
    /// Rules for late payments (Interest and Fines)
    #[smithy(value_type = "Option<PenaltyRules>")]
    #[schema(value_type = Option<PenaltyRules>)]
    pub penalties: Option<PenaltyRules>,
    /// Legal or administrative actions for non-payment (Protest/Write-off)
    #[smithy(value_type = "Option<CollectionActions>")]
    #[schema(value_type = Option<CollectionActions>)]
    pub collection_actions: Option<CollectionActions>,
    /// Constraints on how the payment can be made (Partial payments/Limits)
    #[smithy(value_type = "Option<BoletoPaymentTypeConstraints>")]
    #[schema(value_type = Option<BoletoPaymentTypeConstraints>)]
    pub payment_constraints: Option<BoletoPaymentTypeConstraints>,
    #[smithy(value_type = "Option<BeneficiaryDetails>")]
    #[schema(value_type = Option<BeneficiaryDetails>)]
    pub beneficiary: Option<BeneficiaryDetails>,
    #[smithy(value_type = "Option<BoletoDocumentKind>")]
    #[schema(value_type = Option<BoletoDocumentKind>, example = "commercial_invoice")]
    pub document_kind: Option<common_enums::BoletoDocumentKind>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
/// Represents the end-recipient of a payout or fund transfer.
pub struct BeneficiaryDetails {
    /// The full legal name of the individual or entity receiving the funds.
    #[smithy(value_type = "Option<String>")]
    #[schema(value_type = Option<String>, example = "João da Silva")]
    pub name: Option<String>,
    /// The customer's unique identification number (e.g., Tax ID, SSN, Passport Number).
    /// Used by processors to verify the identity of the recipient and prevent fraud.
    /// Length of the document number depends upon the document_type.
    /// For CPF/CNPJ it is typically 11/14 digits long.
    #[smithy(value_type = "Option<String>")]
    #[schema(value_type = Option<String>, example = "9615865832")]
    pub document_number: Option<String>,
    /// The category of identification provided (e.g., Passport, National ID, CPF).
    #[smithy(value_type = "Option<DocumentKind>")]
    #[schema(value_type = Option<DocumentKind>, example = "cpf")]
    pub document_type: Option<DocumentKind>,
}

/// Represents the rules for applying discounts to a payment, such as a percentage discount or a fixed amount discount, along with any applicable grace periods.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct PenaltyRules {
    /// Fixed fee applied once after the due date (Fine)
    #[smithy(value_type = "Option<PenaltyDetail>")]
    #[schema(value_type = Option<PenaltyDetail>)]
    pub fixed_penalty: Option<PenaltyDetail>,
    /// Recurring cost applied over time (Interest)
    #[smithy(value_type = "Option<InterestDetail>")]
    #[schema(value_type = Option<InterestDetail>)]
    pub interest: Option<InterestDetail>,
}

/// Represents the rules for applying discounts to a payment, such as a percentage discount or a fixed amount discount, along with any applicable grace periods.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct InterestDetail {
    /// Percentage of Juros (Interest). Pattern: ^[0-9]{1,3}\.[0-9]{2}$
    #[schema(value_type = Option<String>, example = "5.00")]
    #[smithy(value_type = "Option<String>")]
    pub interest_percentage: Option<StringMajorUnit>,
    /// Percentage of IOF (Financial Operations Tax). Pattern: \d{3}$\.\d{5}
    /// Only provided if the agreement is "Cobra IOF na Barra ou Cadastro"
    #[schema(value_type = Option<String>, example = "32.45325")]
    #[smithy(value_type = "Option<String>")]
    pub iof_percentage: Option<StringMajorUnit>,
}

/// Represents the rules for applying discounts to a payment, such as a percentage discount or a fixed amount discount, along with any applicable grace periods.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct PenaltyDetail {
    /// The numeric value (as a string to preserve decimal precision)
    #[schema(value_type = Option<String>, example = "2.00")]
    #[smithy(value_type = "Option<String>")]
    pub value: Option<StringMajorUnit>,
    /// Grace period: Days after due date before this applies
    #[schema(example = 1)]
    #[smithy(value_type = "Option<u32>")]
    pub grace_period_days: Option<u32>,
}

/// Represents the legal or administrative actions that may be taken for non-payment, such as protest rules and automatic write-off timelines.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct CollectionActions {
    /// Logic for legal protest (official debt registration)
    #[schema(value_type = Option<ProtestRules>)]
    #[smithy(value_type = "Option<ProtestRules>")]
    pub legal_protest: Option<ProtestRules>,
    /// Days after which the bill is automatically cancelled/written off
    #[schema(value_type = Option<u32>, example = 60)]
    #[smithy(value_type = "Option<u32>")]
    pub auto_write_off_days: Option<u32>,
}

/// Which amounts the payer may pay against the Boleto: only the exact amount, any amount within a range, or several partial payments.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[serde(rename_all = "snake_case", tag = "type", content = "details")]
pub enum BoletoPaymentTypeConstraints {
    /// Only the exact nominal amount can be paid.
    #[schema(title = "Fixed amount")]
    FixedAmount,
    /// The payer may pay any amount within an allowed range.
    #[schema(title = "Flexible amount")]
    FlexibleAmount(FlexibleAmountDetails),
    /// The payer may make multiple payments, up to a specific limit.
    #[schema(title = "Installment")]
    Installment(InstallmentDetails),
}

/// The range of amounts the payer may pay against the Boleto.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
pub struct FlexibleAmountDetails {
    /// Minimum value allowed (e.g., "10.00")
    #[schema(value_type = Option<String>, example = "38.02")]
    #[smithy(value_type = "Option<String>")]
    pub min_value: Option<StringMajorUnit>,
    /// Maximum value allowed (e.g., "5000.00")
    #[schema(value_type = Option<String>, example = "38.02")]
    #[smithy(value_type = "Option<String>")]
    pub max_value: Option<StringMajorUnit>,
    /// Defines if the min/max values are percentages or flat amounts
    #[schema(value_type = Option<CalculationType>, example = "percentage")]
    #[smithy(value_type = "Option<CalculationType>")]
    pub value_type: Option<CalculationType>,
}

/// The limits on paying the Boleto in several partial payments.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
pub struct InstallmentDetails {
    /// Maximum number of partial payments allowed (Up to 99 for Santander).
    #[schema(value_type = Option<u32>, example = 99)]
    #[smithy(value_type = "Option<u32>")]
    pub max_partial_payments: Option<u32>,
    /// Defines if the min/max values are percentages or flat amounts
    #[schema(value_type = Option<CalculationType>, example = "percentage")]
    #[smithy(value_type = "Option<CalculationType>")]
    pub value_type: Option<CalculationType>,
}

/// Defines how the payment amount is calculated for penalties or discounts, either as a percentage or as a flat amount.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
#[serde(rename_all = "snake_case")]
pub enum CalculationType {
    /// The value is treated as a percentage (e.g., "2.00" represents 2%).
    /// In financial contexts, this is often used for late fees (fines) or
    /// monthly interest rates.
    Percentage,
    /// The value is treated as a fixed monetary amount in the currency's major
    /// or minor unit (e.g., "10.00" represents $10.00).
    /// Typically used for flat-fee penalties or specific rebate amounts.
    FlatAmount,
}

/// Defines the type of payment allowance for a boleto, such as whether only the exact amount is accepted, partial payments are allowed, or overpayment is permitted.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum PaymentAllowanceType {
    /// Only the exact amount is accepted
    Exact,
    /// Any amount between min and max
    Partial,
    /// Overpayment allowed (common in some B2B contexts)
    Flexible,
}

/// Defines the type of protest for non-payment, such as whether the count is based on calendar days, business days, or if the protest logic is determined by a pre-signed contract with the bank.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
#[serde(rename_all = "snake_case")]
pub enum ProtestType {
    /// No legal protest will be initiated
    Disabled,
    /// Count is based on calendar days (Standard)
    CalendarDays,
    /// Count is based on business days (Mon-Fri, excluding bank holidays)
    BusinessDays,
    /// Protest logic is handled based on the merchant's pre-signed contract/agreement with the bank
    ContractDefault,
}

/// Defines the type of discount applied to a payment, such as whether it's a fixed date discount, a daily calendar discount, or a daily business discount.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct SantanderPaymentDiscountRules {
    /// Generic label for the logic (e.g., "tier_based", "early_bird")
    #[schema(value_type = Option<DiscountType>, example = "fixed_date")]
    #[smithy(value_type = "Option<DiscountType>")]
    pub discount_type: Option<DiscountType>,
    /// The discount tiers, each with an amount and the date it's valid until.
    #[schema(value_type = Vec<DiscountTier>)]
    #[smithy(value_type = "Option<DiscountType>")]
    pub tiers: Vec<DiscountTier>,
}

/// Defines the type of discount applied to a payment, such as whether it's a fixed date discount, a daily calendar discount, or a daily business discount.
#[derive(
    Debug,
    Default,
    Clone,
    PartialEq,
    serde::Serialize,
    serde::Deserialize,
    Display,
    ToSchema,
    SmithyModel,
)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum DiscountType {
    /// No discount logic will be applied. The payment amount remains at the base value.
    #[default]
    Standard,
    /// A fixed amount reduction if paid on or before a specific date.
    FixedDate,
    /// A sliding discount calculated per calendar day until the due date.
    DailyCalendar,
    /// A sliding discount calculated per business day until the due date.
    DailyBusiness,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct DiscountTier {
    /// The discount value (e.g., "5.50").
    #[schema(value_type = Option<String>, example = "5.50")]
    #[smithy(value_type = "Option<String>")]
    pub amount: Option<StringMajorUnit>,
    /// The ISO-8601 date until which this discount is valid
    #[schema(value_type = Option<String>, example="2027-12-31")]
    #[serde(default, with = "common_utils::custom_serde::date_only_optional")]
    #[smithy(value_type = "Option<String>")]
    pub end_date: Option<PrimitiveDateTime>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
/// When to file a legal protest (official debt registration) if the Boleto isn't paid.
pub struct ProtestRules {
    /// The timing logic for when the protest should occur
    #[schema(value_type = ProtestType, example = "calendar_days")]
    #[smithy(value_type = "ProtestType")]
    pub protest_type: Option<ProtestType>,
    /// Number of days after the due date to initiate the protest
    #[schema(value_type = u32, example = 30)]
    #[smithy(value_type = "u32")]
    pub days_after_due_date: Option<u32>,
}
