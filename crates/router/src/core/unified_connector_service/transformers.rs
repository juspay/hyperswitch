use std::{collections::HashMap, str::FromStr};

use api_models::{
    payments::{
        additional_info::WalletAdditionalDataForCard, AdditionalCardInfo, AdditionalPaymentData,
        AmountInfo, ApplePayAddressParameters, ApplePayPaymentRequest, ApplePaySessionResponse,
        ApplepayPaymentMethod, ApplepaySessionTokenResponse, GooglePaySessionResponse,
        GooglePayTokenizationSpecificationType, GpayAllowedMethodsParameters,
        GpayAllowedPaymentMethods, GpayBillingAddressFormat, GpayBillingAddressParameters,
        GpayMerchantInfo, GpaySessionTokenResponse, GpayShippingAddressParameters,
        GpayTokenParameters, GpayTokenizationSpecification, GpayTransactionInfo, NextActionCall,
        PaypalFlow, PaypalSessionTokenResponse, PaypalTransactionInfo, RecipientAccount,
        RecipientBankAccount, RecipientDetails, SdkNextAction, SecretInfoToInitiateSdk,
        SessionToken, ThirdPartySdkSessionResponse,
    },
    sender::SenderDetails,
};
use common_enums::{AttemptStatus, AuthenticationType, AuthorizationStatus, RefundStatus};
use common_utils::{
    ext_traits::Encode,
    types::{self, AmountConvertor, MinorUnit, StringMajorUnitForConnector},
};
use diesel_models::{enums as storage_enums, types::OrderDetailsWithAmount};
use error_stack::{report, ResultExt};
use external_services::grpc_client::unified_connector_service::UnifiedConnectorServiceError;
#[cfg(feature = "payouts")]
use hyperswitch_domain_models::payouts::proxy;
use hyperswitch_domain_models::{
    mandates,
    mandates::{MandateData, MandateDataType},
    router_data::{AccessToken, ErrorResponse, L2L3Data, RouterData},
    router_flow_types::{
        fraud_check as frm_api,
        payments::{Authorize, Capture, PSync, PostCaptureVoid, PreAuthorizeVoid, SetupMandate},
        refunds::{Execute, RSync, VoidPostRefund},
        unified_authentication_service as uas_flows, ExternalVaultProxy, IncrementalAuthorization,
        Session,
    },
    router_request_types::{
        self, fraud_check::FraudCheckCheckoutData, AuthenticationData,
        ExternalVaultProxyPaymentsData, PaymentsAuthorizeData, PaymentsCancelData,
        PaymentsCancelPostCaptureData, PaymentsCaptureData, PaymentsIncrementalAuthorizationData,
        PaymentsPreAuthorizeCancelData, PaymentsSessionData, PaymentsSurchargeRefundCompleteData,
        PaymentsSurchargeRefundInitData, PaymentsSyncData, RefundsData, SetupMandateRequestData,
        SyncRequestType,
    },
    router_response_types::{
        fraud_check::FraudCheckResponseData, NotifyConnectorResponseData, PaymentsResponseData,
        PayoutsResponseData, RedirectForm, RefundsResponseData,
        SurchargeRefundCompleteResponseData, SurchargeRefundInitResponseData,
    },
    ApiModelToDieselModelConvertor,
};
use hyperswitch_interfaces::consts as interface_consts;
pub use hyperswitch_interfaces::{
    helpers::ForeignTryFrom,
    unified_connector_service::transformers::convert_connector_service_status_code,
};
use hyperswitch_masking::{ExposeInterface, PeekInterface, Secret};
use router_env::tracing;
use time::Duration;
use unified_connector_service_cards::{CardNumber, NetworkToken};
use unified_connector_service_client::payments::{
    self as payments_grpc,
    additional_payment_data::PaymentMethodData as AdditionalPaymentMethodData,
    client_authentication_token_data, recipient_account::AccountType as RecipientAccountType,
    recipient_bank_account::BankAccountType as RecipientBankAccountType,
    sender_details::SenderType, ConnectorState, EventServiceHandleRequest,
    EventServiceParseRequest,
};

use crate::{
    core::{
        mandate::MandateBehaviour, payments::multi_currency_processing, unified_connector_service,
    },
    types::{
        api,
        transformers::{self, ForeignFrom},
    },
};

const UPI_WAIT_SCREEN_DISPLAY_DURATION_MINUTES: i64 = 5;
const UPI_POLL_DELAY_IN_SECS: u16 = 5;
const UPI_POLL_FREQUENCY: u64 = 60;
const REDIRECT_COMPLETION_PAYMENT_METHOD_TOKEN_KEYS: [&str; 2] =
    ["payment_method_token", "payment_handle_token"];

fn build_redirect_completion_payment_method(
    connector_metadata: Option<&serde_json::Value>,
) -> Option<payments_grpc::PaymentMethod> {
    connector_metadata
        .and_then(|metadata| {
            REDIRECT_COMPLETION_PAYMENT_METHOD_TOKEN_KEYS
                .iter()
                .find_map(|key| metadata.get(*key).and_then(serde_json::Value::as_str))
        })
        .filter(|token| !token.trim().is_empty())
        .map(|token| payments_grpc::PaymentMethod {
            payment_method: Some(payments_grpc::payment_method::PaymentMethod::Token(
                payments_grpc::TokenPaymentMethodType {
                    token: Some(Secret::new(token.to_string())),
                    token_payment_method_type: None,
                },
            )),
        })
}

fn convert_currency_conversion_data(
    connector: &str,
    feature_metadata: Option<&api_models::payments::FeatureMetadata>,
) -> Result<
    Option<payments_grpc::CurrencyConversionData>,
    error_stack::Report<UnifiedConnectorServiceError>,
> {
    let supported = multi_currency_processing::is_mcp_supported(connector).map_err(|error| {
        error_stack::report!(
            UnifiedConnectorServiceError::RequestEncodingFailedWithReason(error.to_string(),)
        )
    })?;
    if !supported {
        return Ok(None);
    }
    feature_metadata
        .and_then(|metadata| metadata.multi_currency_processing.as_ref())
        .map(
            |multi_currency_processing| -> Result<
                payments_grpc::CurrencyConversionData,
                error_stack::Report<UnifiedConnectorServiceError>,
            > {
                if multi_currency_processing.amount.get_amount_as_i64() <= 0 {
                    return Err(report!(
                        UnifiedConnectorServiceError::RequestEncodingFailedWithReason(
                            "multi-currency processing settlement amount must be positive"
                                .to_string(),
                        )
                    ));
                }
                let currency =
                    <payments_grpc::Currency as transformers::ForeignTryFrom<_>>::foreign_try_from(
                        multi_currency_processing.currency,
                    )?;
                Ok(payments_grpc::CurrencyConversionData {
                    decision: payments_grpc::CurrencyConversionDecision::NotApplicable.into(),
                    quote: Some(payments_grpc::CurrencyConversionQuote {
                        merchant_order_amount: Some(payments_grpc::Money {
                            minor_amount: multi_currency_processing.amount.get_amount_as_i64(),
                            currency: currency.into(),
                        }),
                        exchange_rate: multi_currency_processing
                            .conversion_rate
                            .map(|rate| rate.to_string()),
                        exchange_rate_id: multi_currency_processing.processing_reference_id.clone(),
                        provider: multi_currency_processing.conversion_provider.clone(),
                        currency_conversion_type: Some(
                            payments_grpc::CurrencyConversionType::Mcp.into(),
                        ),
                        quoted_at: multi_currency_processing
                            .date
                            .map(|dt| dt.assume_utc().unix_timestamp()),
                        conversion_reason_code: multi_currency_processing
                            .conversion_reason_code
                            .clone(),
                        user_id: multi_currency_processing.user_id.clone(),
                        connector_quote_id: None,
                        rate_source: None,
                        markup_percentage: None,
                        markup_amount: None,
                        expires_at: None,
                    }),
                })
            },
        )
        .transpose()
}

/// Convert a settlement leg already validated by the UCS dispatch boundary.
fn convert_operation_currency_conversion_data(
    settlement: Option<&api_models::payments::MultiCurrencyProcessingAmountData>,
) -> Result<
    Option<payments_grpc::CurrencyConversionData>,
    error_stack::Report<UnifiedConnectorServiceError>,
> {
    let Some(resolved_operation_mcp) = settlement else {
        return Ok(None);
    };
    Ok(Some(payments_grpc::CurrencyConversionData {
        decision: payments_grpc::CurrencyConversionDecision::NotApplicable.into(),
        quote: Some(payments_grpc::CurrencyConversionQuote {
            merchant_order_amount: Some(payments_grpc::Money {
                minor_amount: resolved_operation_mcp.amount.get_amount_as_i64(),
                currency:
                    <payments_grpc::Currency as transformers::ForeignTryFrom<_>>::foreign_try_from(
                        resolved_operation_mcp.currency,
                    )?
                    .into(),
            }),
            currency_conversion_type: Some(payments_grpc::CurrencyConversionType::Mcp.into()),
            ..Default::default()
        }),
    }))
}

impl transformers::ForeignTryFrom<&payments_grpc::Money>
    for router_request_types::AuthoriseIntegrityObject
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(money: &payments_grpc::Money) -> Result<Self, Self::Error> {
        let grpc_currency = super::parse_grpc_enum::<payments_grpc::Currency>(money.currency)
            .attach_printable("Invalid currency received from UCS response")?;
        let currency = <common_enums::Currency as transformers::ForeignTryFrom<
            payments_grpc::Currency,
        >>::foreign_try_from(grpc_currency)?;

        Ok(Self {
            amount: MinorUnit::new(money.minor_amount),
            currency,
        })
    }
}

impl transformers::ForeignTryFrom<&payments_grpc::Money>
    for router_request_types::SyncIntegrityObject
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(money: &payments_grpc::Money) -> Result<Self, Self::Error> {
        let integrity_object =
            <router_request_types::AuthoriseIntegrityObject as transformers::ForeignTryFrom<
                &payments_grpc::Money,
            >>::foreign_try_from(money)?;

        Ok(Self {
            amount: Some(integrity_object.amount),
            currency: Some(integrity_object.currency),
        })
    }
}

impl ForeignFrom<api_models::sender::SourceOfFunds> for payments_grpc::PayoutSourceOfFunds {
    fn foreign_from(value: api_models::sender::SourceOfFunds) -> Self {
        use api_models::sender::SourceOfFunds;
        match value {
            SourceOfFunds::Credit => Self::Credit,
            SourceOfFunds::Debit => Self::Debit,
            SourceOfFunds::Prepaid => Self::Prepaid,
            SourceOfFunds::DepositAccount => Self::DepositAccount,
            SourceOfFunds::MobileMoneyAccount => Self::MobileMoneyAccount,
            SourceOfFunds::Cash => Self::Cash,
        }
    }
}

impl ForeignFrom<hyperswitch_domain_models::payment_method_data::ExternalVaultApplePay>
    for payments_grpc::WalletProxyApplePayDetails
{
    fn foreign_from(
        apple_pay: hyperswitch_domain_models::payment_method_data::ExternalVaultApplePay,
    ) -> Self {
        let card_network = apple_pay
            .card_network()
            .map(|card_network| payments_grpc::CardNetwork::foreign_from(card_network).into());
        let last4 = apple_pay.wallet_info().last4;
        Self {
            application_primary_account_number: Some(
                apple_pay.application_primary_account_number.expose().into(),
            ),
            application_expiration_month: Some(
                apple_pay.application_expiration_month.expose().into(),
            ),
            application_expiration_year: Some(
                apple_pay.application_expiration_year.expose().into(),
            ),
            online_payment_cryptogram: Some(apple_pay.online_payment_cryptogram.expose().into()),
            eci_indicator: apple_pay
                .eci_indicator
                .map(|eci_indicator| eci_indicator.expose().into()),
            device_manufacturer_identifier: apple_pay.device_manufacturer_identifier.map(
                |device_manufacturer_identifier| device_manufacturer_identifier.expose().into(),
            ),
            transaction_identifier: apple_pay.transaction_identifier,
            card_network,
            last4,
        }
    }
}

impl ForeignFrom<hyperswitch_domain_models::payment_method_data::ExternalVaultGooglePay>
    for payments_grpc::WalletProxyGooglePayDetails
{
    fn foreign_from(
        google_pay: hyperswitch_domain_models::payment_method_data::ExternalVaultGooglePay,
    ) -> Self {
        let card_network = google_pay
            .card_network()
            .map(|card_network| payments_grpc::CardNetwork::foreign_from(card_network).into());
        let last4 = google_pay.wallet_info().last4;
        Self {
            application_primary_account_number: Some(
                google_pay
                    .application_primary_account_number
                    .expose()
                    .into(),
            ),
            card_exp_month: Some(google_pay.card_exp_month.expose().into()),
            card_exp_year: Some(google_pay.card_exp_year.expose().into()),
            cryptogram: Some(google_pay.cryptogram.expose().into()),
            eci_indicator: google_pay
                .eci_indicator
                .map(|eci_indicator| eci_indicator.expose().into()),
            auth_method: google_pay
                .auth_method
                .map(|auth_method| auth_method.expose().into()),
            card_network,
            last4,
        }
    }
}

impl ForeignFrom<common_enums::PayoutFundsTransferType> for payments_grpc::PayoutFundsTransferType {
    fn foreign_from(funds_transfer_type: common_enums::PayoutFundsTransferType) -> Self {
        use common_enums::PayoutFundsTransferType as FundsTransferType;
        match funds_transfer_type {
            FundsTransferType::AccountToAccount => Self::AccountToAccount,
            FundsTransferType::FundsTransfer => Self::FundsTransfer,
            FundsTransferType::CrossBorderMoneyTransfer => Self::CrossBorderMoneyTransfer,
            FundsTransferType::PeerToPeer => Self::PeerToPeer,
            FundsTransferType::StagedDigitalWalletTransfer => Self::StagedDigitalWalletTransfer,
            FundsTransferType::FundsDisbursement => Self::FundsDisbursement,
            FundsTransferType::LoyaltyPayments => Self::LoyaltyPayments,
            FundsTransferType::PayrollAndPensionDisbursements => {
                Self::PayrollAndPensionDisbursements
            }
            FundsTransferType::OnlineGambling => Self::OnlineGambling,
            FundsTransferType::MastercardPersonToPerson => Self::MastercardPersonToPerson,
            FundsTransferType::MastercardTransferToOwnAccount => {
                Self::MastercardTransferToOwnAccount
            }
            FundsTransferType::MastercardBusinessDisbursement => {
                Self::MastercardBusinessDisbursement
            }
            FundsTransferType::MastercardBusinessToBusiness => Self::MastercardBusinessToBusiness,
            FundsTransferType::MastercardGamingRepay => Self::MastercardGamingRepay,
        }
    }
}

impl ForeignFrom<common_enums::PayoutPurpose> for payments_grpc::payout_enums::PayoutPurpose {
    fn foreign_from(purpose: common_enums::PayoutPurpose) -> Self {
        use common_enums::PayoutPurpose;
        match purpose {
            PayoutPurpose::Donations => Self::Donations,
            PayoutPurpose::Education => Self::Education,
            PayoutPurpose::EmergencyNeed => Self::EmergencyNeed,
            PayoutPurpose::Expatriation => Self::Expatriation,
            PayoutPurpose::FamilySupport => Self::FamilySupport,
            PayoutPurpose::FinancialServices => Self::FinancialServices,
            PayoutPurpose::Gifts => Self::Gifts,
            PayoutPurpose::Income => Self::Income,
            PayoutPurpose::Insurance => Self::Insurance,
            PayoutPurpose::Investment => Self::Investment,
            PayoutPurpose::ItServices => Self::ItServices,
            PayoutPurpose::Leisure => Self::Leisure,
            PayoutPurpose::LoanPayment => Self::LoanPayment,
            PayoutPurpose::MedicalTreatment => Self::MedicalTreatment,
            PayoutPurpose::Pension => Self::Pension,
            PayoutPurpose::Royalties => Self::Royalties,
            PayoutPurpose::Savings => Self::Savings,
            PayoutPurpose::TravelAndTourism => Self::TravelAndTourism,
            PayoutPurpose::Other => Self::Other,
        }
    }
}

#[cfg(feature = "payouts")]
fn payout_purpose_to_ucs(purpose: Option<common_enums::PayoutPurpose>) -> Option<i32> {
    purpose
        .map(payments_grpc::payout_enums::PayoutPurpose::foreign_from)
        .map(i32::from)
}

fn connector_purpose_of_payment(
    metadata: &api_models::payments::ConnectorMetadata,
    connector: common_enums::connector_enums::Connector,
) -> Option<String> {
    let to_snake_case_string = |value: serde_json::Value| value.as_str().map(ToString::to_string);
    match connector {
        common_enums::connector_enums::Connector::Checkout => metadata
            .checkout
            .as_ref()
            .and_then(|details| details.purpose_of_payment.clone()),
        common_enums::connector_enums::Connector::Worldpayxml => metadata
            .worldpayxml
            .as_ref()
            .and_then(|details| details.payment_purpose)
            .and_then(|purpose| {
                serde_json::to_value(purpose)
                    .ok()
                    .and_then(to_snake_case_string)
            }),
        _ => None,
    }
}

#[allow(deprecated)]
impl ForeignFrom<&api_models::payments::ConnectorMetadata>
    for payments_grpc::AdditionalConnectorDetails
{
    fn foreign_from(metadata: &api_models::payments::ConnectorMetadata) -> Self {
        let api_models::payments::ConnectorMetadata {
            checkout,
            apple_pay: _,
            airwallex: _,
            noon: _,
            braintree: _,
            adyen: _,
            peachpayments: _,
            santander: _,
            worldpayxml,
            worldpayraft,
            stripe,
            jpmorgan,
            paypal: _,
            rapyd,
        } = metadata;
        fn to_snake_case_string<T: serde::Serialize>(value: T) -> Option<String> {
            serde_json::to_value(value)
                .ok()
                .and_then(|value| value.as_str().map(ToString::to_string))
        }
        Self {
            checkout: checkout
                .as_ref()
                .map(|data| payments_grpc::CheckoutAdditionalInformation {
                    purpose_of_payment: data.purpose_of_payment.clone(),
                }),
            worldpayxml: worldpayxml.as_ref().map(|data| {
                payments_grpc::WorldpayxmlAdditionalInformation {
                    funding_transaction_type: data
                        .funding_transaction_type
                        .and_then(to_snake_case_string),
                    payment_purpose: data.payment_purpose.and_then(to_snake_case_string),
                }
            }),
            stripe: stripe
                .as_ref()
                .map(|data| payments_grpc::StripeAdditionalInformation {
                    error_on_requires_action: data.error_on_requires_action,
                }),
            request_sca_exemption: jpmorgan
                .as_ref()
                .and_then(|data| data.request_sca_exemption),
            funding_transaction_type: worldpayxml
                .as_ref()
                .and_then(|data| data.funding_transaction_type)
                .and_then(to_snake_case_string),
            error_on_requires_action: stripe
                .as_ref()
                .and_then(|data| data.error_on_requires_action),
            user_data1: worldpayraft
                .as_ref()
                .and_then(|data| data.user_data1.clone()),
            user_data2: worldpayraft
                .as_ref()
                .and_then(|data| data.user_data2.clone()),
            user_data3: worldpayraft
                .as_ref()
                .and_then(|data| data.user_data3.clone()),
            ewallet: rapyd.as_ref().and_then(|data| data.ewallet.clone()),
        }
    }
}

impl ForeignFrom<common_enums::ProductType> for payments_grpc::ProductType {
    fn foreign_from(product_type: common_enums::ProductType) -> Self {
        match product_type {
            common_enums::ProductType::Physical => Self::Physical,
            common_enums::ProductType::Digital => Self::Digital,
            common_enums::ProductType::Travel => Self::Travel,
            common_enums::ProductType::Ride => Self::Ride,
            common_enums::ProductType::Event => Self::Event,
            common_enums::ProductType::Accommodation => Self::Accommodation,
        }
    }
}

impl ForeignFrom<common_enums::TaxStatus> for payments_grpc::TaxStatus {
    fn foreign_from(tax_status: common_enums::TaxStatus) -> Self {
        match tax_status {
            common_enums::TaxStatus::Taxable => Self::Taxable,
            common_enums::TaxStatus::Exempt => Self::Exempt,
        }
    }
}

impl ForeignFrom<common_enums::CardType> for payments_grpc::CardType {
    fn foreign_from(card_type: common_enums::CardType) -> Self {
        match card_type {
            common_enums::CardType::Credit => Self::Credit,
            common_enums::CardType::Debit => Self::Debit,
            common_enums::CardType::Prepaid => Self::Prepaid,
            common_enums::CardType::Store => Self::Store,
            common_enums::CardType::ChargeCard => Self::ChargeCard,
        }
    }
}

impl ForeignFrom<common_enums::CardSegmentType> for payments_grpc::CardSegmentType {
    fn foreign_from(card_segment_type: common_enums::CardSegmentType) -> Self {
        match card_segment_type {
            common_enums::CardSegmentType::Business => Self::Business,
            common_enums::CardSegmentType::Commercial => Self::Commercial,
            common_enums::CardSegmentType::Consumer => Self::Consumer,
            common_enums::CardSegmentType::Government => Self::Government,
        }
    }
}

impl ForeignFrom<common_enums::FundingSource> for payments_grpc::FundingSource {
    fn foreign_from(funding_source: common_enums::FundingSource) -> Self {
        match funding_source {
            common_enums::FundingSource::Credit => Self::Credit,
            common_enums::FundingSource::Debit => Self::Debit,
            common_enums::FundingSource::Prepaid => Self::Prepaid,
            common_enums::FundingSource::ChargeCard => Self::ChargeCard,
            common_enums::FundingSource::DeferredDebit => Self::DeferredDebit,
        }
    }
}

/// Map a UCS FRM verdict onto Hyperswitch's fraud-check status.
///
/// Only reached on a 2xx with no `error` payload, so the status code is not an
/// input. `Error`/`Unspecified` on a success response means the provider gave
/// us nothing usable — surfaced as an error rather than silently approving or
/// holding the payment.
pub(super) fn frm_status_from_ucs_decision(
    decision: payments_grpc::FrmDecision,
) -> Result<storage_enums::FraudCheckStatus, error_stack::Report<UnifiedConnectorServiceError>> {
    match decision {
        payments_grpc::FrmDecision::Approve => Ok(storage_enums::FraudCheckStatus::Legit),
        payments_grpc::FrmDecision::Reject => Ok(storage_enums::FraudCheckStatus::Fraud),
        payments_grpc::FrmDecision::Review => Ok(storage_enums::FraudCheckStatus::ManualReview),
        payments_grpc::FrmDecision::Error | payments_grpc::FrmDecision::Unspecified => {
            Err(UnifiedConnectorServiceError::ResponseDeserializationFailed)
                .attach_printable("UCS FRM pre risk check returned no usable decision")
        }
    }
}

pub(super) fn build_ucs_order_details(
    order_details: Option<&[OrderDetailsWithAmount]>,
) -> Vec<payments_grpc::OrderDetailsWithAmount> {
    order_details
        .map(|details| {
            details
                .iter()
                .map(|detail| payments_grpc::OrderDetailsWithAmount {
                    product_name: detail.product_name.clone(),
                    quantity: u32::from(detail.quantity),
                    amount: detail.amount.get_amount_as_i64(),
                    tax_rate: detail.tax_rate,
                    total_tax_amount: detail
                        .total_tax_amount
                        .map(|amount| amount.get_amount_as_i64()),
                    requires_shipping: detail.requires_shipping,
                    product_img_link: detail.product_img_link.clone(),
                    product_id: detail.product_id.clone(),
                    category: detail.category.clone(),
                    sub_category: detail.sub_category.clone(),
                    brand: detail.brand.clone(),
                    description: detail.description.clone(),
                    unit_of_measure: detail.unit_of_measure.clone(),
                    product_type: detail.product_type.clone().map(|product_type| {
                        payments_grpc::ProductType::foreign_from(product_type).into()
                    }),
                    product_tax_code: detail.product_tax_code.clone(),
                    sku: detail.sku.clone(),
                    upc: detail.upc.clone(),
                    commodity_code: detail.commodity_code.clone(),
                    unit_discount_amount: detail
                        .unit_discount_amount
                        .map(|amount| amount.get_amount_as_i64()),
                    discount_name: detail.discount_name.clone(),
                    discount_percentage: detail
                        .discount_percentage
                        .as_ref()
                        .map(|value| value.get_percentage()),
                    discount_type: detail.discount_type.clone(),
                    product_link: None,
                    total_amount: detail.total_amount.map(|amount| amount.get_amount_as_i64()),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn build_ucs_l2_l3_data(l2_l3_data: Option<&L2L3Data>) -> Option<payments_grpc::L2l3Data> {
    let order_details = l2_l3_data
        .and_then(|data| data.get_order_details())
        .map(|details| {
            let order_details = details
                .into_iter()
                .map(OrderDetailsWithAmount::convert_from)
                .collect::<Vec<_>>();
            build_ucs_order_details(Some(order_details.as_slice()))
        })
        .unwrap_or_default();
    let merchant_order_reference_id =
        l2_l3_data.and_then(|data| data.get_merchant_order_reference_id());
    let order_date = l2_l3_data
        .and_then(|data| data.get_order_date())
        .map(|date| date.assume_utc().unix_timestamp());
    let discount_amount = l2_l3_data.and_then(|data| data.get_discount_amount());
    let shipping_cost = l2_l3_data.and_then(|data| data.get_shipping_cost());
    let duty_amount = l2_l3_data.and_then(|data| data.get_duty_amount());
    let order_commodity_code = l2_l3_data.and_then(|data| data.get_order_commodity_code());
    let shipping_amount_tax = l2_l3_data.and_then(|data| data.get_shipping_amount_tax());
    let value_added_tax_amount = l2_l3_data.and_then(|data| data.get_value_added_tax_amount());
    let value_added_tax_percent = l2_l3_data.and_then(|data| data.get_value_added_tax_percent());
    let vat_invoice_reference_number =
        l2_l3_data.and_then(|data| data.get_vat_invoice_reference_number());
    let tax_status = l2_l3_data.and_then(|data| data.get_tax_status());
    let order_tax_amount = l2_l3_data.and_then(|data| data.get_order_tax_amount());
    let customer_tax_registration_id = l2_l3_data
        .and_then(|data| data.get_customer_tax_registration_id())
        .map(|tax_id| tax_id.peek().to_owned().into());
    let merchant_tax_registration_id = l2_l3_data
        .and_then(|data| data.get_merchant_tax_registration_id())
        .map(|tax_id| tax_id.peek().to_owned().into());
    let merchant_vat_registration_id = l2_l3_data
        .and_then(|data| data.get_merchant_vat_registration_id())
        .map(|vat_id| vat_id.peek().to_owned().into());

    let order_info = l2_l3_data
        .and_then(|data| data.order_info.as_ref())
        .is_some_and(|order_info| !order_info.is_empty())
        .then_some(payments_grpc::OrderInfo {
            order_date,
            order_details,
            merchant_order_reference_id,
            discount_amount: discount_amount.map(|amount| amount.get_amount_as_i64()),
            shipping_cost: shipping_cost.map(|amount| amount.get_amount_as_i64()),
            duty_amount: duty_amount.map(|amount| amount.get_amount_as_i64()),
            order_commodity_code,
        });

    let tax_info = l2_l3_data
        .and_then(|data| data.tax_info.as_ref())
        .is_some_and(|tax_info| !tax_info.is_empty())
        .then_some(payments_grpc::TaxInfo {
            tax_status: tax_status
                .map(|tax_status| payments_grpc::TaxStatus::foreign_from(tax_status).into()),
            customer_tax_registration_id,
            merchant_tax_registration_id,
            merchant_vat_registration_id,
            shipping_amount_tax: shipping_amount_tax.map(|amount| amount.get_amount_as_i64()),
            order_tax_amount: order_tax_amount.map(|tax| tax.get_amount_as_i64()),
            value_added_tax_amount: value_added_tax_amount.map(|amount| amount.get_amount_as_i64()),
            value_added_tax_percent,
            vat_invoice_reference_number,
        });

    l2_l3_data.map(|data| payments_grpc::L2l3Data {
        order_info,
        tax_info,
        customer_info: data
            .customer_info
            .as_ref()
            .map(|customer| payments_grpc::Customer {
                id: customer
                    .customer_id
                    .as_ref()
                    .map(|id| id.get_string_repr().to_string()),
                name: customer
                    .customer_name
                    .as_ref()
                    .map(|name| name.peek().to_owned()),
                email: customer
                    .customer_email
                    .as_ref()
                    .map(|email| email.peek().to_string().into()),
                phone_number: customer.customer_phone_number.clone(),
                phone_country_code: customer.customer_phone_country_code.clone(),
                ..Default::default()
            }),
        shipping_details: data.shipping_details.as_ref().map(|address| {
            payments_grpc::Address::foreign_from(&api_models::payments::AddressDetails::from(
                address.clone(),
            ))
        }),
        billing_details: data
            .billing_details
            .as_ref()
            .map(|address| payments_grpc::Address {
                city: address.address_city.clone().map(Into::into),
                ..Default::default()
            }),
    })
}

pub fn build_upi_wait_screen_data(
) -> Result<serde_json::Value, error_stack::Report<UnifiedConnectorServiceError>> {
    let current_time = common_utils::date_time::now()
        .assume_utc()
        .unix_timestamp_nanos();

    let wait_screen_data = api_models::payments::WaitScreenInstructions {
        display_from_timestamp: current_time,
        display_to_timestamp: Some(
            current_time
                + Duration::minutes(UPI_WAIT_SCREEN_DISPLAY_DURATION_MINUTES).whole_nanoseconds(),
        ),
        poll_config: Some(api_models::payments::PollConfig {
            delay_in_secs: UPI_POLL_DELAY_IN_SECS,
            frequency: UPI_POLL_FREQUENCY,
        }),
    };

    serde_json::to_value(wait_screen_data)
        .change_context(UnifiedConnectorServiceError::ParsingFailed)
        .attach_printable("Failed to serialize WaitScreenInstructions to JSON value")
}

impl ForeignFrom<common_types::customers::DocumentKind> for payments_grpc::DocumentKind {
    fn foreign_from(document_kind: common_types::customers::DocumentKind) -> Self {
        match document_kind {
            common_types::customers::DocumentKind::Cpf => Self::Cpf,
            common_types::customers::DocumentKind::Cnpj => Self::Cnpj,
            common_types::customers::DocumentKind::Psn => Self::Psn,
            common_types::customers::DocumentKind::Other => Self::Other,
        }
    }
}

impl ForeignFrom<&api_models::customers::CustomerDocumentDetails>
    for payments_grpc::CustomerDocumentDetails
{
    fn foreign_from(details: &api_models::customers::CustomerDocumentDetails) -> Self {
        Self {
            document_type: payments_grpc::DocumentKind::foreign_from(details.document_type).into(),
            document_number: Some(details.document_number.clone()),
        }
    }
}

/// Maps the optional customer identification document on a `RouterData` to the
/// gRPC `CustomerDocumentDetails` sent to the Unified Connector Service.
/// Returns `None` when no document is present on the source data.
fn to_grpc_customer_document_details<F, Req, Res>(
    router_data: &RouterData<F, Req, Res>,
) -> Option<payments_grpc::CustomerDocumentDetails> {
    router_data
        .customer_document_details
        .as_ref()
        .map(payments_grpc::CustomerDocumentDetails::foreign_from)
}

fn format_date_of_birth(
    dob: &Secret<time::Date>,
) -> error_stack::Result<Secret<String>, UnifiedConnectorServiceError> {
    dob.peek()
        .format(&time::format_description::well_known::Iso8601::DATE)
        .map(Secret::new)
        .change_context(UnifiedConnectorServiceError::RequestEncodingFailed)
        .attach_printable("failed to format customer date of birth")
}

impl ForeignFrom<&api_models::payments::AddressDetails> for payments_grpc::Address {
    fn foreign_from(details: &api_models::payments::AddressDetails) -> Self {
        let country_alpha2_code = details
            .country
            .as_ref()
            .and_then(|c| payments_grpc::CountryAlpha2::from_str_name(&c.to_string()))
            .map(|c| c.into());

        Self {
            first_name: details.first_name.clone(),
            last_name: details.last_name.clone(),
            line1: details.line1.clone(),
            line2: details.line2.clone(),
            line3: details.line3.clone(),
            city: details.city.as_ref().map(|s| s.clone().into()),
            state: details.state.clone(),
            zip_code: details.zip.clone(),
            origin_zip: details.origin_zip.clone(),
            country_alpha2_code,
            email: None,
            phone_number: None,
            phone_country_code: None,
            state_code_iso: None,
        }
    }
}

impl transformers::ForeignTryFrom<&RecipientDetails> for payments_grpc::RecipientDetails {
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(details: &RecipientDetails) -> Result<Self, Self::Error> {
        let account = details
            .account
            .as_ref()
            .map(payments_grpc::RecipientAccount::foreign_try_from)
            .transpose()?;

        Ok(Self {
            account,
            phone_number: details.phone_number.clone(),
            tax_id: details.tax_id.clone(),
            address: details
                .address
                .as_ref()
                .map(payments_grpc::Address::foreign_from),
        })
    }
}

impl ForeignFrom<&api_models::payments::AddressDetails> for payments_grpc::SenderAddress {
    fn foreign_from(address: &api_models::payments::AddressDetails) -> Self {
        let country_alpha2_code = address
            .country
            .as_ref()
            .and_then(|c| payments_grpc::CountryAlpha2::from_str_name(&c.to_string()))
            .map(|c| c.into());

        Self {
            line1: address.line1.clone(),
            line2: address.line2.clone(),
            line3: address.line3.clone(),
            city: address.city.clone().map(Secret::new),
            state: address.state.clone(),
            zip_code: address.zip.clone(),
            country_alpha2_code,
        }
    }
}

impl transformers::ForeignTryFrom<&SenderDetails> for payments_grpc::SenderDetails {
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(details: &SenderDetails) -> Result<Self, Self::Error> {
        let sender_type = match details {
            SenderDetails::Individual(individual) => {
                SenderType::Individual(payments_grpc::IndividualSenderDetails {
                    first_name: individual.first_name.clone(),
                    last_name: individual.last_name.clone(),
                    date_of_birth: individual
                        .date_of_birth
                        .as_ref()
                        .map(format_date_of_birth)
                        .transpose()?,
                    address: individual
                        .address
                        .as_ref()
                        .map(payments_grpc::SenderAddress::foreign_from),
                    email: individual
                        .email
                        .as_ref()
                        .map(|email| email.peek().to_string().into()),
                    phone_number: individual
                        .phone
                        .as_ref()
                        .and_then(|phone| phone.number.clone()),
                    phone_country_code: individual
                        .phone
                        .as_ref()
                        .and_then(|phone| phone.country_code.clone()),
                })
            }
            SenderDetails::Corporate(corporate) => {
                SenderType::Corporate(payments_grpc::CorporateSenderDetails {
                    company_name: Some(corporate.company_name.clone()),
                    address: corporate
                        .address
                        .as_ref()
                        .map(payments_grpc::SenderAddress::foreign_from),
                    email: corporate
                        .email
                        .as_ref()
                        .map(|email| email.peek().to_string().into()),
                    phone_number: corporate
                        .phone
                        .as_ref()
                        .and_then(|phone| phone.number.clone()),
                    phone_country_code: corporate
                        .phone
                        .as_ref()
                        .and_then(|phone| phone.country_code.clone()),
                })
            }
        };

        Ok(Self {
            sender_type: Some(sender_type),
        })
    }
}

impl transformers::ForeignTryFrom<&RecipientAccount> for payments_grpc::RecipientAccount {
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(account: &RecipientAccount) -> Result<Self, Self::Error> {
        let account_type = match account {
            RecipientAccount::BankAccount(bank_account) => {
                let bank_account_type = match bank_account {
                    RecipientBankAccount::Iban { iban } => {
                        RecipientBankAccountType::Iban(payments_grpc::RecipientBankAccountIban {
                            iban: Some(iban.clone()),
                        })
                    }
                    RecipientBankAccount::RoutingNumber {
                        account_number,
                        routing_number,
                    } => RecipientBankAccountType::RoutingNumber(
                        payments_grpc::RecipientBankAccountRoutingNumber {
                            account_number: Some(account_number.clone()),
                            routing_number: Some(routing_number.clone()),
                        },
                    ),
                    RecipientBankAccount::Bic {
                        account_number,
                        bic,
                    } => RecipientBankAccountType::Bic(payments_grpc::RecipientBankAccountBic {
                        account_number: Some(account_number.clone()),
                        bic: Some(bic.clone()),
                    }),
                    RecipientBankAccount::AccountNumber { account_number } => {
                        RecipientBankAccountType::AccountNumber(
                            payments_grpc::RecipientBareAccountNumber {
                                account_number: Some(account_number.clone()),
                            },
                        )
                    }
                    RecipientBankAccount::TruncatedPan { card_isin, last4 } => {
                        RecipientBankAccountType::TruncatedPan(
                            payments_grpc::RecipientBankAccountTruncatedPan {
                                card_isin: Some(card_isin.clone()),
                                last4: Some(last4.clone()),
                            },
                        )
                    }
                };
                RecipientAccountType::BankAccount(payments_grpc::RecipientBankAccount {
                    bank_account_type: Some(bank_account_type),
                })
            }
            RecipientAccount::Card { card_number } => {
                let ucs_card_number = CardNumber::from_str(&card_number.get_card_no())
                    .change_context(UnifiedConnectorServiceError::RequestEncodingFailed)
                    .attach_printable(
                        "Failed to convert recipient card number to UCS CardNumber",
                    )?;
                RecipientAccountType::CardNumber(ucs_card_number)
            }
            RecipientAccount::Wallet { wallet_id } => {
                RecipientAccountType::WalletId(wallet_id.clone())
            }
            RecipientAccount::Email { email } => {
                RecipientAccountType::Email(Secret::new(email.peek().to_string()))
            }
            RecipientAccount::Phone { phone_number } => {
                RecipientAccountType::PhoneNumber(phone_number.clone())
            }
            RecipientAccount::SocialNetwork { social_network_id } => {
                RecipientAccountType::SocialNetworkId(social_network_id.clone())
            }
        };

        Ok(Self {
            account_type: Some(account_type),
        })
    }
}

impl transformers::ForeignTryFrom<&payments_grpc::AccessToken> for AccessToken {
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(grpc_token: &payments_grpc::AccessToken) -> Result<Self, Self::Error> {
        let token = grpc_token
            .token
            .clone()
            .ok_or(UnifiedConnectorServiceError::MissingRequiredField {
                field_name: "token".into(),
            })
            .attach_printable("Missing token in AccessToken response")?;

        Ok(Self {
            token: token.expose().into(),
            expires: grpc_token.expires_in_seconds.unwrap_or_default(),
        })
    }
}

impl ForeignFrom<&AccessToken> for ConnectorState {
    fn foreign_from(access_token: &AccessToken) -> Self {
        Self {
            access_token: Some(payments_grpc::AccessToken {
                token: Some(access_token.token.clone().expose().into()),
                expires_in_seconds: Some(access_token.expires),
                token_type: None,
            }),
            connector_customer_id: None,
        }
    }
}

impl
    transformers::ForeignTryFrom<
        &RouterData<
            api::PaymentMethodToken,
            router_request_types::PaymentMethodTokenizationData,
            PaymentsResponseData,
        >,
    > for payments_grpc::PaymentMethodServiceTokenizeRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;
    fn foreign_try_from(
        router_data: &RouterData<
            api::PaymentMethodToken,
            router_request_types::PaymentMethodTokenizationData,
            PaymentsResponseData,
        >,
    ) -> Result<Self, Self::Error> {
        let currency = payments_grpc::Currency::foreign_try_from(router_data.request.currency)?;

        // Always build payment_method using payment_method_data (which is non-optional).
        // payment_method_type is passed as optional, but payment_method must always be present
        // for UCS to process the tokenization request.
        let payment_method =
            unified_connector_service::build_unified_connector_service_payment_method(
                router_data.request.payment_method_data.clone(),
                router_data.request.payment_method_type,
                router_data.payment_method_token.as_ref(),
                router_data.connector_meta_data.as_ref(),
            )?;

        let address = payments_grpc::PaymentAddress::foreign_try_from(router_data.address.clone())?;

        let setup_future_usage = router_data
            .request
            .setup_future_usage
            .map(payments_grpc::FutureUsage::foreign_try_from)
            .transpose()?;

        let customer_acceptance = router_data
            .request
            .customer_acceptance
            .clone()
            .map(payments_grpc::CustomerAcceptance::foreign_try_from)
            .transpose()?;

        let setup_mandate_details = router_data
            .request
            .setup_mandate_details
            .as_ref()
            .map(payments_grpc::SetupMandateDetails::foreign_try_from)
            .transpose()?;

        let browser_info = router_data
            .request
            .browser_info
            .clone()
            .map(payments_grpc::BrowserInformation::foreign_try_from)
            .transpose()?;

        Ok(Self {
            split_payments: router_data
                .request
                .split_payments
                .as_ref()
                .map(payments_grpc::SplitPaymentsDetails::foreign_from),
            setup_future_usage: setup_future_usage.map(|s| s.into()),
            customer_acceptance,
            setup_mandate_details,
            merchant_payment_method_id: Some(router_data.connector_request_reference_id.clone()),
            amount: router_data
                .request
                .amount
                .map(|amount| payments_grpc::Money {
                    minor_amount: amount,
                    currency: currency.into(),
                }),
            payment_method: Some(payment_method),
            address: Some(address),
            metadata: None,
            connector_feature_data: None,
            return_url: router_data
                .request
                .router_return_url
                .clone()
                .map(ExposeInterface::expose),
            test_mode: router_data.test_mode,
            customer: Some(payments_grpc::Customer {
                first_name: None,
                last_name: None,
                salutation: None,
                name: None,
                email: None,
                id: router_data
                    .customer_id
                    .as_ref()
                    .map(|id| id.get_string_repr().to_string()),
                connector_customer_id: router_data.connector_customer.clone(),
                phone_number: None,
                phone_country_code: None,
                customer_document_details: to_grpc_customer_document_details(router_data),
                date_of_birth: router_data
                    .customer_date_of_birth
                    .as_ref()
                    .map(format_date_of_birth)
                    .transpose()?,
            }),
            state: router_data
                .access_token
                .as_ref()
                .map(ConnectorState::foreign_from),
            browser_info,
            integrity_specifications: Some(payments_grpc::IntegritySpecifications {
                allow_amount_mismatch: router_data.accept_amount_mismatch.map(|accept| *accept),
            }),
        })
    }
}

fn is_nuvei_connector(connector: &str) -> bool {
    matches!(
        common_enums::connector_enums::Connector::from_str(connector),
        Ok(common_enums::connector_enums::Connector::Nuvei)
    )
}

/// Nuvei's order-bound session token for UCS legs whose request has no `session_token` field
/// (PreAuthenticate, recurring Charge): carried in `connector_feature_data` in the UCS Nuvei
/// connector-state shape `{"session_token": ...}`. `None` for every other connector.
fn build_nuvei_session_token_feature_data(
    connector: &str,
    session_token: Option<&String>,
) -> Result<Option<Secret<String>>, error_stack::Report<UnifiedConnectorServiceError>> {
    session_token
        .filter(|_| is_nuvei_connector(connector))
        .map(|session_token| {
            serde_json::to_string(&serde_json::json!({ "session_token": session_token }))
                .change_context(UnifiedConnectorServiceError::RequestEncodingFailed)
                .map(Secret::new)
        })
        .transpose()
}

/// Nuvei 3DS: the connector state of the preceding UCS leg (Authenticate, else PreAuthenticate)
/// is still on the router data response when Authorize continues in the same call.
fn get_nuvei_previous_leg_feature_data(
    router_data: &RouterData<Authorize, PaymentsAuthorizeData, PaymentsResponseData>,
) -> Result<Option<Secret<String>>, error_stack::Report<UnifiedConnectorServiceError>> {
    if !is_nuvei_connector(&router_data.connector) {
        return Ok(None);
    }
    match &router_data.response {
        Ok(PaymentsResponseData::TransactionResponse {
            connector_metadata: Some(connector_metadata),
            ..
        }) => serde_json::to_string(connector_metadata)
            .change_context(UnifiedConnectorServiceError::RequestEncodingFailed)
            .map(|data| Some(Secret::new(data))),
        _ => Ok(None),
    }
}

impl
    transformers::ForeignTryFrom<(
        &RouterData<Authorize, PaymentsAuthorizeData, PaymentsResponseData>,
        common_enums::CallConnectorAction,
    )> for payments_grpc::PaymentServiceAuthorizeRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        (router_data, _call_connector_action): (
            &RouterData<Authorize, PaymentsAuthorizeData, PaymentsResponseData>,
            common_enums::CallConnectorAction,
        ),
    ) -> Result<Self, Self::Error> {
        let currency = payments_grpc::Currency::foreign_try_from(router_data.request.currency)?;

        let payment_method =
            unified_connector_service::build_unified_connector_service_payment_method(
                router_data.request.payment_method_data.clone(),
                router_data.request.payment_method_type,
                router_data.payment_method_token.as_ref(),
                router_data.connector_meta_data.as_ref(),
            )?;

        let address = payments_grpc::PaymentAddress::foreign_try_from(router_data.address.clone())?;

        let auth_type = payments_grpc::AuthenticationType::foreign_try_from(router_data.auth_type)?;

        let browser_info = router_data
            .request
            .browser_info
            .clone()
            .map(payments_grpc::BrowserInformation::foreign_try_from)
            .transpose()?;

        let capture_method = router_data
            .request
            .capture_method
            .map(payments_grpc::CaptureMethod::foreign_try_from)
            .transpose()?;

        let authentication_data = match router_data.request.authentication_data.clone() {
            Some(authentication_data) => Some(payments_grpc::AuthenticationData::foreign_try_from(
                authentication_data,
            )?),
            None => router_data
                .request
                .ucs_authentication_data
                .clone()
                .map(payments_grpc::AuthenticationData::foreign_try_from)
                .transpose()?,
        };
        let metadata = router_data
            .request
            .metadata
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .change_context(UnifiedConnectorServiceError::RequestEncodingFailed)?
            .map(|s| s.into());
        let setup_future_usage = router_data
            .request
            .setup_future_usage
            .map(payments_grpc::FutureUsage::foreign_try_from)
            .transpose()?;

        let customer_acceptance = router_data
            .request
            .customer_acceptance
            .clone()
            .map(payments_grpc::CustomerAcceptance::foreign_try_from)
            .transpose()?;

        let state = router_data
            .access_token
            .as_ref()
            .map(ConnectorState::foreign_from);
        let order_details = build_ucs_order_details(router_data.request.order_details.as_deref());
        let l2_l3_data = build_ucs_l2_l3_data(router_data.l2_l3_data.as_deref());
        let currency_conversion_data = convert_currency_conversion_data(
            &router_data.connector,
            router_data.request.feature_metadata.as_ref(),
        )?;

        Ok(Self {
            merchant_details: None,
            risk_assessment_data: None,
            split_settlement: None,
            split_payments: router_data
                .request
                .split_payments
                .as_ref()
                .map(payments_grpc::SplitPaymentsDetails::foreign_from),
            domain_data: None,
            mit_category: router_data
                .request
                .mit_category
                .map(payments_grpc::MitCategory::foreign_from)
                .map(|mit_category| mit_category.into()),
            surcharge_amount: None,
            amount: Some(payments_grpc::Money {
                minor_amount: router_data.request.minor_amount.get_amount_as_i64(),
                currency: currency.into(),
            }),
            payment_method: Some(payment_method),
            return_url: router_data
                .request
                .router_return_url
                .clone()
                .map(ExposeInterface::expose),
            address: Some(address),
            auth_type: auth_type.into(),
            enrolled_for_3ds: Some(router_data.request.enrolled_for_3ds),
            request_incremental_authorization: Some(
                router_data.request.request_incremental_authorization,
            ),
            customer: Some(payments_grpc::Customer {
                first_name: None,
                last_name: None,
                salutation: None,
                name: router_data
                    .request
                    .customer_name
                    .clone()
                    .map(|customer_name| customer_name.peek().to_owned()),
                email: router_data
                    .request
                    .email
                    .clone()
                    .map(|e| e.expose().expose().into()),
                id: router_data
                    .request
                    .customer_id
                    .as_ref()
                    .map(|id| id.get_string_repr().to_string()),
                connector_customer_id: router_data.connector_customer.clone(),
                phone_number: None,
                phone_country_code: None,
                customer_document_details: to_grpc_customer_document_details(router_data),
                date_of_birth: router_data
                    .customer_date_of_birth
                    .as_ref()
                    .map(format_date_of_birth)
                    .transpose()?,
            }),
            browser_info,
            session_token: router_data.session_token.clone(),
            order_tax_amount: router_data
                .request
                .order_tax_amount
                .map(|order_tax_amount| order_tax_amount.get_amount_as_i64()),
            capture_method: capture_method.map(|capture_method| capture_method.into()),
            webhook_url: router_data
                .request
                .webhook_url
                .clone()
                .map(ExposeInterface::expose),
            complete_authorize_url: router_data
                .request
                .complete_authorize_url
                .clone()
                .map(ExposeInterface::expose),
            setup_future_usage: setup_future_usage.map(|s| s.into()),
            off_session: router_data.request.off_session,
            is_stored_credential: router_data.request.is_stored_credential,
            customer_acceptance,
            order_category: router_data.request.order_category.clone(),
            payment_experience: None,
            authentication_data,
            request_extended_authorization: router_data
                .request
                .request_extended_authorization
                .map(|request_extended_authorization| request_extended_authorization.is_true()),
            merchant_order_id: router_data.request.merchant_order_reference_id.clone(),
            shipping_cost: router_data
                .request
                .shipping_cost
                .map(|shipping_cost| shipping_cost.get_amount_as_i64()),
            merchant_transaction_id: Some(router_data.connector_request_reference_id.clone()),
            metadata,
            test_mode: router_data.test_mode,
            state,
            // Forward the id minted by the UCS CreateOrder pre-call. It is stashed
            // in `request.order_id` by
            // `AuthorizeFlow::update_router_data_with_create_order_response`; leaving
            // this `None` broke every UCS connector whose Authorize needs an order
            // to already exist (e.g. paynearme's `/create_payment_method`, which
            // requires `pnm_order_identifier`).
            connector_order_id: router_data.request.order_id.clone(),
            description: router_data.description.clone(),
            setup_mandate_details: router_data
                .request
                .setup_mandate_details
                .as_ref()
                .map(payments_grpc::SetupMandateDetails::foreign_try_from)
                .transpose()?,
            statement_descriptor_name: router_data
                .request
                .billing_descriptor
                .as_ref()
                .and_then(|descriptor| descriptor.statement_descriptor.clone()),
            statement_descriptor_suffix: router_data
                .request
                .billing_descriptor
                .as_ref()
                .and_then(|descriptor| descriptor.statement_descriptor_suffix.clone()),
            order_details,
            enable_partial_authorization: router_data
                .request
                .enable_partial_authorization
                .map(|e| e.is_true()),
            billing_descriptor: router_data
                .request
                .billing_descriptor
                .as_ref()
                .map(payments_grpc::BillingDescriptor::foreign_from),
            payment_channel: router_data
                .request
                .payment_channel
                .as_ref()
                .map(payments_grpc::PaymentChannel::foreign_try_from)
                .transpose()?
                .map(|payment_channel| payment_channel.into()),
            connector_feature_data: get_nuvei_previous_leg_feature_data(router_data)?,
            locale: router_data.request.locale.clone(),
            continue_redirection_url: router_data
                .request
                .complete_authorize_url
                .clone()
                .map(ExposeInterface::expose),
            redirection_response: None,
            threeds_completion_indicator: None,
            tokenization_strategy: router_data
                .request
                .tokenization
                .map(payments_grpc::Tokenization::foreign_from)
                .map(Into::into),
            l2_l3_data,
            merchant_request_id: None,
            partner_merchant_identifier_details: router_data
                .request
                .partner_merchant_identifier_details
                .as_ref()
                .map(|details| payments_grpc::PartnerMerchantIdentifierDetails {
                    partner_details: details.partner_details.as_ref().map(|p| {
                        payments_grpc::PartnerApplicationDetails {
                            name: p.name.clone(),
                            version: p.version.clone(),
                            integrator: p.integrator.clone(),
                        }
                    }),
                    merchant_details: details.merchant_details.as_ref().map(|m| {
                        payments_grpc::MerchantApplicationDetails {
                            name: m.name.clone(),
                            version: m.version.clone(),
                        }
                    }),
                }),
            currency_conversion_data,
            is_account_funding_transaction: router_data.request.is_account_funded_transaction,
            sender_details: router_data
                .request
                .sender_details
                .as_ref()
                .map(payments_grpc::SenderDetails::foreign_try_from)
                .transpose()?,
            recipient_details: router_data
                .request
                .recipient_details
                .as_ref()
                .map(payments_grpc::RecipientDetails::foreign_try_from)
                .transpose()?,
            purpose_of_payment: router_data
                .request
                .connector_intent_metadata
                .as_ref()
                .and_then(|metadata| {
                    common_enums::connector_enums::Connector::from_str(
                        router_data.connector.as_str(),
                    )
                    .ok()
                    .and_then(|connector| connector_purpose_of_payment(metadata, connector))
                }),
            additional_connector_details: router_data
                .request
                .connector_intent_metadata
                .as_ref()
                .map(payments_grpc::AdditionalConnectorDetails::foreign_from),
            business_country: router_data.request.business_country.map(|c| c.to_string()),
            enable_avs_check: router_data.request.enable_avs_check,
            enable_account_name_verification: router_data.request.enable_account_name_verification,
            integrity_specifications: Some(payments_grpc::IntegritySpecifications {
                allow_amount_mismatch: router_data.accept_amount_mismatch.map(|accept| *accept),
            }),
            payment_expiry: None,
            client_platform: get_grpc_client_platform(router_data.header_payload.as_ref()),
        })
    }
}

impl
    transformers::ForeignTryFrom<(
        &RouterData<
            api::CompleteAuthorize,
            router_request_types::CompleteAuthorizeData,
            PaymentsResponseData,
        >,
        common_enums::CallConnectorAction,
    )> for payments_grpc::PaymentServiceAuthorizeRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        (router_data, _call_connector_action): (
            &RouterData<
                api::CompleteAuthorize,
                router_request_types::CompleteAuthorizeData,
                PaymentsResponseData,
            >,
            common_enums::CallConnectorAction,
        ),
    ) -> Result<Self, Self::Error> {
        let currency = payments_grpc::Currency::foreign_try_from(router_data.request.currency)?;

        let payment_method_data = router_data.request.payment_method_data.clone().or_else(|| {
            unified_connector_service::reconstruct_payment_method_data_for_redirect_completion(
                router_data.request.payment_method_type,
                router_data.request.email.clone(),
                router_data.request.additional_payment_method_data.as_ref(),
            )
        });

        let payment_method = payment_method_data
            .map(|payment_method_data| {
                unified_connector_service::build_unified_connector_service_payment_method(
                    payment_method_data,
                    router_data.request.payment_method_type,
                    router_data.payment_method_token.as_ref(),
                    router_data.connector_meta_data.as_ref(),
                )
            })
            .transpose()?
            // Card data is not persisted through a redirect. Connectors that return a
            // single-use payment token in connector metadata can settle with that token.
            .or_else(|| {
                build_redirect_completion_payment_method(
                    router_data.request.connector_meta.as_ref(),
                )
            });

        let address = payments_grpc::PaymentAddress::foreign_try_from(router_data.address.clone())?;

        let auth_type = payments_grpc::AuthenticationType::foreign_try_from(router_data.auth_type)?;

        let browser_info = router_data
            .request
            .browser_info
            .clone()
            .map(payments_grpc::BrowserInformation::foreign_try_from)
            .transpose()?;

        let capture_method = router_data
            .request
            .capture_method
            .map(payments_grpc::CaptureMethod::foreign_try_from)
            .transpose()?;

        // First try to get authentication_data from the request
        let authentication_data = router_data
            .request
            .authentication_data
            .clone()
            .map(payments_grpc::AuthenticationData::foreign_try_from)
            .transpose()?;

        // If not in request, try to extract from connector_meta (stored during Authorize flow)
        let authentication_data = if authentication_data.is_none() {
            router_data
                .request
                .connector_meta
                .as_ref()
                .and_then(|metadata| metadata.get("authentication_data"))
                .and_then(|value| {
                    serde_json::from_value::<router_request_types::UcsAuthenticationData>(
                        value.clone(),
                    )
                    .ok()
                })
                .map(payments_grpc::AuthenticationData::foreign_try_from)
                .transpose()?
        } else {
            authentication_data
        };

        let metadata = router_data
            .request
            .metadata
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .change_context(UnifiedConnectorServiceError::RequestEncodingFailed)?
            .map(|s| s.into());
        let setup_future_usage = router_data
            .request
            .setup_future_usage
            .map(payments_grpc::FutureUsage::foreign_try_from)
            .transpose()?;

        let customer_acceptance = router_data
            .request
            .customer_acceptance
            .clone()
            .map(payments_grpc::CustomerAcceptance::foreign_try_from)
            .transpose()?;

        let state = router_data
            .access_token
            .as_ref()
            .map(ConnectorState::foreign_from);
        let order_details = build_ucs_order_details(router_data.request.order_details.as_deref());
        let l2_l3_data = build_ucs_l2_l3_data(router_data.l2_l3_data.as_deref());

        let currency_conversion_data = convert_currency_conversion_data(
            &router_data.connector,
            router_data.request.feature_metadata.as_ref(),
        )?;

        Ok(Self {
            merchant_details: None,
            mit_category: None,
            surcharge_amount: None,
            amount: Some(payments_grpc::Money {
                minor_amount: router_data.request.minor_amount.get_amount_as_i64(),
                currency: currency.into(),
            }),
            payment_method,
            return_url: router_data
                .request
                .router_return_url
                .clone()
                .map(ExposeInterface::expose),
            address: Some(address),
            auth_type: auth_type.into(),
            enrolled_for_3ds: Some(true),
            request_incremental_authorization: Some(
                router_data.request.request_incremental_authorization,
            ),
            customer: Some(payments_grpc::Customer {
                first_name: None,
                last_name: None,
                salutation: None,
                name: None,
                email: router_data
                    .request
                    .email
                    .clone()
                    .map(|e| e.expose().expose().into()),
                id: router_data
                    .request
                    .customer_id
                    .as_ref()
                    .map(|id| id.get_string_repr().to_string()),
                connector_customer_id: router_data.connector_customer.clone(),
                phone_number: None,
                phone_country_code: None,
                customer_document_details: to_grpc_customer_document_details(router_data),
                date_of_birth: router_data
                    .customer_date_of_birth
                    .as_ref()
                    .map(format_date_of_birth)
                    .transpose()?,
            }),
            browser_info,
            session_token: router_data.session_token.clone(),
            order_tax_amount: None,
            capture_method: capture_method.map(|capture_method| capture_method.into()),
            webhook_url: None,
            complete_authorize_url: router_data
                .request
                .complete_authorize_url
                .clone()
                .map(ExposeInterface::expose),
            setup_future_usage: setup_future_usage.map(|s| s.into()),
            off_session: router_data.request.off_session,
            is_stored_credential: router_data.request.is_stored_credential,
            customer_acceptance,
            order_category: None,
            payment_experience: None,
            authentication_data,
            request_extended_authorization: None,
            merchant_order_id: router_data.request.merchant_order_reference_id.clone(),
            shipping_cost: None,
            merchant_transaction_id: Some(router_data.connector_request_reference_id.clone()),
            metadata,
            test_mode: router_data.test_mode,
            state,
            description: router_data.description.clone(),
            setup_mandate_details: router_data
                .request
                .setup_mandate_details
                .as_ref()
                .map(payments_grpc::SetupMandateDetails::foreign_try_from)
                .transpose()?,
            statement_descriptor_name: None,
            statement_descriptor_suffix: None,
            order_details,
            // Forward the connector metadata stored at Authorize (which holds the
            // Paysafe paymentHandleToken) so CompleteAuthorize can settle the handle.
            // Mirrors the PSync request builder.
            connector_feature_data: router_data
                .request
                .connector_meta
                .as_ref()
                .map(serde_json::to_string)
                .transpose()
                .change_context(UnifiedConnectorServiceError::RequestEncodingFailed)?
                .map(|s| s.into()),
            enable_partial_authorization: router_data
                .request
                .enable_partial_authorization
                .map(|e| e.is_true()),
            payment_channel: router_data
                .request
                .payment_channel
                .as_ref()
                .map(payments_grpc::PaymentChannel::foreign_try_from)
                .transpose()?
                .map(|payment_channel| payment_channel.into()),
            billing_descriptor: router_data
                .request
                .billing_descriptor
                .as_ref()
                .map(payments_grpc::BillingDescriptor::foreign_from),
            locale: None,
            continue_redirection_url: router_data
                .request
                .complete_authorize_url
                .clone()
                .map(ExposeInterface::expose),
            redirection_response: router_data
                .request
                .redirect_response
                .clone()
                .map(|redirection_response| {
                    payments_grpc::RedirectionResponse::foreign_try_from(redirection_response)
                })
                .transpose()?,
            threeds_completion_indicator: router_data
                .request
                .threeds_method_comp_ind
                .clone()
                .map(|ind| payments_grpc::ThreeDsCompletionIndicator::foreign_from(ind).into()),
            tokenization_strategy: router_data
                .request
                .tokenization
                .map(payments_grpc::Tokenization::foreign_from)
                .map(Into::into),
            l2_l3_data,
            connector_order_id: router_data
                .request
                .order_id
                .clone()
                .or_else(|| router_data.request.connector_transaction_id.clone()),
            merchant_request_id: None,
            partner_merchant_identifier_details: None,
            currency_conversion_data,
            is_account_funding_transaction: router_data.request.is_account_funded_transaction,
            sender_details: router_data
                .request
                .sender_details
                .as_ref()
                .map(payments_grpc::SenderDetails::foreign_try_from)
                .transpose()?,
            recipient_details: router_data
                .request
                .recipient_details
                .as_ref()
                .map(payments_grpc::RecipientDetails::foreign_try_from)
                .transpose()?,
            purpose_of_payment: router_data
                .request
                .connector_intent_metadata
                .as_ref()
                .and_then(|metadata| {
                    common_enums::connector_enums::Connector::from_str(
                        router_data.connector.as_str(),
                    )
                    .ok()
                    .and_then(|connector| connector_purpose_of_payment(metadata, connector))
                }),
            additional_connector_details: router_data
                .request
                .connector_intent_metadata
                .as_ref()
                .map(payments_grpc::AdditionalConnectorDetails::foreign_from),
            business_country: router_data.request.business_country.map(|c| c.to_string()),
            enable_avs_check: None,
            enable_account_name_verification: router_data.request.enable_account_name_verification,
            integrity_specifications: Some(payments_grpc::IntegritySpecifications {
                allow_amount_mismatch: router_data.accept_amount_mismatch.map(|accept| *accept),
            }),
            domain_data: None,
            risk_assessment_data: None,
            split_payments: None,
            split_settlement: None,
            payment_expiry: None,
            client_platform: get_grpc_client_platform(router_data.header_payload.as_ref()),
        })
    }
}

impl
    transformers::ForeignTryFrom<
        &RouterData<
            api::CreateOrder,
            router_request_types::CreateOrderRequestData,
            PaymentsResponseData,
        >,
    > for payments_grpc::PaymentServiceCreateOrderRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;
    fn foreign_try_from(
        router_data: &RouterData<
            api::CreateOrder,
            router_request_types::CreateOrderRequestData,
            PaymentsResponseData,
        >,
    ) -> Result<Self, Self::Error> {
        let currency = payments_grpc::Currency::foreign_try_from(router_data.request.currency)?;

        // Populate state with access token if available (same pattern as Authorize flow)
        let state = router_data
            .access_token
            .as_ref()
            .map(ConnectorState::foreign_from);

        Ok(Self {
            merchant_order_id: Some(router_data.connector_request_reference_id.clone()),
            amount: Some(payments_grpc::Money {
                minor_amount: router_data.request.minor_amount.get_amount_as_i64(),
                currency: currency.into(),
            }),
            metadata: None,
            webhook_url: None,
            return_url: router_data
                .request
                .router_return_url
                .clone()
                .map(ExposeInterface::expose),
            description: router_data.description.clone(),
            connector_feature_data: None,
            state,
            test_mode: router_data.test_mode,
            payment_method_type: router_data
                .payment_method_type
                .map(payments_grpc::PaymentMethodType::foreign_try_from)
                .transpose()?
                .map(|payment_method_type| payment_method_type.into()),
            order_details: build_ucs_order_details(router_data.request.order_details.as_deref()),
            customer: Some(payments_grpc::Customer {
                first_name: None,
                last_name: None,
                salutation: None,
                name: None,
                email: None,
                id: router_data
                    .customer_id
                    .as_ref()
                    .map(|id| id.get_string_repr().to_string()),
                connector_customer_id: router_data.connector_customer.clone(),
                phone_number: None,
                phone_country_code: None,
                customer_document_details: to_grpc_customer_document_details(router_data),
                date_of_birth: router_data
                    .customer_date_of_birth
                    .as_ref()
                    .map(format_date_of_birth)
                    .transpose()?,
            }),
            setup_future_usage: router_data
                .request
                .setup_future_usage
                .map(payments_grpc::FutureUsage::foreign_try_from)
                .transpose()?
                .map(|usage| usage.into()),
        })
    }
}

impl
    transformers::ForeignTryFrom<(
        &RouterData<
            hyperswitch_domain_models::router_flow_types::payments::CreateConnectorCustomer,
            router_request_types::ConnectorCustomerData,
            PaymentsResponseData,
        >,
        common_enums::CallConnectorAction,
    )> for payments_grpc::CustomerServiceCreateRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        (router_data, _call_connector_action): (
            &RouterData<
                hyperswitch_domain_models::router_flow_types::payments::CreateConnectorCustomer,
                router_request_types::ConnectorCustomerData,
                PaymentsResponseData,
            >,
            common_enums::CallConnectorAction,
        ),
    ) -> Result<Self, Self::Error> {
        let address = payments_grpc::PaymentAddress::foreign_try_from(router_data.address.clone())?;

        Ok(Self {
            split_payments: router_data
                .request
                .split_payments
                .as_ref()
                .map(payments_grpc::SplitPaymentsDetails::foreign_from),
            merchant_customer_id: router_data
                .customer_id
                .as_ref()
                .map(|id| id.get_string_repr().to_string()),
            customer_name: router_data
                .request
                .name
                .clone()
                .map(ExposeInterface::expose),
            email: router_data
                .request
                .email
                .clone()
                .map(|e| e.expose().expose().into()),
            phone_number: router_data.request.phone.clone(),
            address: Some(address),
            metadata: None,
            connector_feature_data: None,
            test_mode: router_data.test_mode,
        })
    }
}

impl transformers::ForeignTryFrom<&RouterData<PSync, PaymentsSyncData, PaymentsResponseData>>
    for payments_grpc::PaymentServiceGetRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        router_data: &RouterData<PSync, PaymentsSyncData, PaymentsResponseData>,
    ) -> Result<Self, Self::Error> {
        let connector_transaction_id = router_data
            .request
            .connector_transaction_id
            .get_connector_transaction_id()
            .map_err(|e| {
                tracing::debug!(
                    transaction_id_error=?e,
                    "Failed to extract connector transaction ID for UCS payment sync request"
                );
                e
            })
            .unwrap_or_default();

        let connector_order_reference_id = router_data.request.connector_reference_id.clone();

        let merchant_transaction_id = Some(router_data.connector_request_reference_id.clone());

        let currency = payments_grpc::Currency::foreign_try_from(router_data.request.currency)?;

        let capture_method = router_data
            .request
            .capture_method
            .map(payments_grpc::CaptureMethod::foreign_try_from)
            .transpose()?;

        let state = router_data
            .access_token
            .as_ref()
            .map(ConnectorState::foreign_from);

        let setup_future_usage = router_data
            .request
            .setup_future_usage
            .map(payments_grpc::FutureUsage::foreign_try_from)
            .transpose()?;

        Ok(Self {
            split_payments: router_data
                .request
                .split_payments
                .as_ref()
                .map(payments_grpc::SplitPaymentsDetails::foreign_from),
            connector_transaction_id,
            merchant_transaction_id,
            encoded_data: router_data.request.encoded_data.clone(),
            capture_method: capture_method.map(|capture_method| capture_method.into()),
            setup_future_usage: setup_future_usage.map(|s| s.into()),
            connector_order_reference_id,
            amount: Some(payments_grpc::Money {
                minor_amount: router_data.request.amount.get_amount_as_i64(),
                currency: currency.into(),
            }),
            state,
            additional_connector_details: router_data
                .request
                .connector_intent_metadata
                .as_ref()
                .map(payments_grpc::AdditionalConnectorDetails::foreign_from),
            connector_feature_data: router_data
                .request
                .connector_meta
                .as_ref()
                .map(serde_json::to_string)
                .transpose()
                .change_context(UnifiedConnectorServiceError::RequestEncodingFailed)?
                .map(|s| s.into()),
            sync_type: Some(
                payments_grpc::SyncRequestType::foreign_from(&router_data.request.sync_type).into(),
            ),
            metadata: None,
            test_mode: router_data.test_mode,
            payment_experience: router_data
                .request
                .payment_experience
                .map(payments_grpc::PaymentExperience::foreign_from)
                .map(Into::into),
            merchant_request_id: None,
            // Send the payment method type so connectors that need it on sync
            // (e.g. Adyen, to build connector_response) can populate it.
            payment_method_type: router_data
                .request
                .payment_method_type
                .map(payments_grpc::PaymentMethodType::foreign_try_from)
                .transpose()?
                .map(|payment_method_type| payment_method_type.into()),
            mandate_reference: Option::<payments_grpc::ConnectorMandateReferenceId>::foreign_from(
                router_data,
            ),

            integrity_specifications: Some(payments_grpc::IntegritySpecifications {
                allow_amount_mismatch: router_data.accept_amount_mismatch.map(|accept| *accept),
            }),
            is_overcapture_enabled: router_data
                .request
                .is_overcapture_enabled
                .map(|enabled| *enabled),
            enable_partial_authorization: router_data
                .request
                .enable_partial_authorization
                .map(|enabled| enabled.is_true()),
        })
    }
}

impl ForeignFrom<&mandates::ConnectorMandateReferenceId>
    for payments_grpc::ConnectorMandateReferenceId
{
    fn foreign_from(value: &mandates::ConnectorMandateReferenceId) -> Self {
        let (network_transaction_id, transaction_link_id) = value
            .get_additional_mandate_details()
            .map(|details| (details.network_transaction_id, details.transaction_link_id))
            .unwrap_or_default();

        Self {
            connector_mandate_id: value.get_connector_mandate_id(),
            payment_method_id: value.get_payment_method_id(),
            connector_mandate_request_reference_id: value
                .get_connector_mandate_request_reference_id(),
            mandate_metadata: value.get_mandate_metadata().map(|mandate_metadata| {
                Secret::new(serde_json::to_string(&mandate_metadata.expose()).unwrap_or_default())
            }),
            network_transaction_id,
            transaction_link_id,
        }
    }
}

impl ForeignFrom<&RouterData<PSync, PaymentsSyncData, PaymentsResponseData>>
    for Option<payments_grpc::ConnectorMandateReferenceId>
{
    fn foreign_from(
        router_data: &RouterData<PSync, PaymentsSyncData, PaymentsResponseData>,
    ) -> Self {
        let structured = router_data.request.mandate_id.as_ref().and_then(|m| {
            match m.mandate_reference_id.as_ref()? {
                mandates::MandateReferenceId::ConnectorMandateId(r) => Some(r),
                _ => None,
            }
        });
        let connector_mandate_id = structured
            .and_then(|r| r.get_connector_mandate_id())
            .or_else(|| router_data.request.connector_mandate_id.clone())
            .or_else(|| router_data.connector_mandate_request_reference_id.clone());
        let payment_method_id = structured.and_then(|r| r.get_payment_method_id());
        let connector_mandate_request_reference_id = structured
            .and_then(|r| r.get_connector_mandate_request_reference_id())
            .or_else(|| router_data.connector_mandate_request_reference_id.clone());
        let (network_transaction_id, transaction_link_id) = structured
            .and_then(|r| r.get_additional_mandate_details())
            .map(|details| (details.network_transaction_id, details.transaction_link_id))
            .unwrap_or_default();

        if connector_mandate_id.is_none()
            && payment_method_id.is_none()
            && connector_mandate_request_reference_id.is_none()
            && network_transaction_id.is_none()
            && transaction_link_id.is_none()
        {
            return None;
        }
        Some(payments_grpc::ConnectorMandateReferenceId {
            connector_mandate_id,
            payment_method_id,
            connector_mandate_request_reference_id,
            network_transaction_id,
            transaction_link_id,
            mandate_metadata: structured
                .and_then(|connector_mandate_reference_id| {
                    connector_mandate_reference_id.get_mandate_metadata()
                })
                .map(|mandate_metadata| {
                    Secret::new(
                        serde_json::to_string(&mandate_metadata.expose()).unwrap_or_default(),
                    )
                }),
        })
    }
}

impl ForeignFrom<common_enums::PaymentExperience> for payments_grpc::PaymentExperience {
    fn foreign_from(tokenization: common_enums::PaymentExperience) -> Self {
        match tokenization {
            common_enums::PaymentExperience::RedirectToUrl => Self::RedirectToUrl,
            common_enums::PaymentExperience::InvokeSdkClient => Self::InvokeSdkClient,
            common_enums::PaymentExperience::DisplayQrCode => Self::DisplayQrCode,
            common_enums::PaymentExperience::OneClick => Self::OneClick,
            common_enums::PaymentExperience::LinkWallet => Self::LinkWallet,
            common_enums::PaymentExperience::InvokePaymentApp => Self::InvokePaymentApp,
            common_enums::PaymentExperience::DisplayWaitScreen => Self::DisplayWaitScreen,
            common_enums::PaymentExperience::CollectOtp => Self::CollectOtp,
        }
    }
}

impl
    transformers::ForeignTryFrom<
        &RouterData<
            api::AuthorizeSessionToken,
            router_request_types::AuthorizeSessionTokenData,
            PaymentsResponseData,
        >,
    >
    for payments_grpc::MerchantAuthenticationServiceCreateServerSessionAuthenticationTokenRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;
    fn foreign_try_from(
        router_data: &RouterData<
            api::AuthorizeSessionToken,
            router_request_types::AuthorizeSessionTokenData,
            PaymentsResponseData,
        >,
    ) -> Result<Self, Self::Error> {
        let currency = payments_grpc::Currency::foreign_try_from(router_data.request.currency)?;

        let amount = router_data.request.amount.ok_or(report!(
            UnifiedConnectorServiceError::MissingRequiredField {
                field_name: "amount".into()
            }
        ))?;
        let address = payments_grpc::PaymentAddress::foreign_try_from(router_data.address.clone())?;

        let payment_session_context = payments_grpc::PaymentSessionContext {
            amount: Some(payments_grpc::Money {
                minor_amount: amount,
                currency: currency.into(),
            }),
            metadata: None,
            browser_info: None,
            customer: Some(payments_grpc::Customer {
                first_name: None,
                last_name: None,
                salutation: None,
                name: None,
                email: None,
                id: None,
                connector_customer_id: router_data.connector_customer.clone(),
                phone_number: None,
                phone_country_code: None,
                customer_document_details: to_grpc_customer_document_details(router_data),
                date_of_birth: router_data
                    .customer_date_of_birth
                    .as_ref()
                    .map(format_date_of_birth)
                    .transpose()?,
            }),
            address: Some(address),
        };

        Ok(Self {
            merchant_server_session_id: Some(router_data.connector_request_reference_id.clone()),
            domain_context: Some(
                payments_grpc::merchant_authentication_service_create_server_session_authentication_token_request::DomainContext::Payment(payment_session_context),
            ),
            state: None,
            connector_feature_data: None,
            test_mode: router_data.test_mode,
        })
    }
}

impl
    transformers::ForeignTryFrom<
        &RouterData<
            uas_flows::Authenticate,
            router_request_types::PaymentsAuthenticateData,
            PaymentsResponseData,
        >,
    > for payments_grpc::PaymentMethodAuthenticationServiceAuthenticateRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;
    fn foreign_try_from(
        router_data: &RouterData<
            uas_flows::Authenticate,
            router_request_types::PaymentsAuthenticateData,
            PaymentsResponseData,
        >,
    ) -> Result<Self, Self::Error> {
        let currency = payments_grpc::Currency::foreign_try_from(
            router_data.request.currency.unwrap_or_default(),
        )?;

        let payment_method = router_data
            .request
            .payment_method_data
            .clone()
            .map(|payment_method_data| {
                unified_connector_service::build_unified_connector_service_payment_method(
                    payment_method_data,
                    router_data.request.payment_method_type,
                    router_data.payment_method_token.as_ref(),
                    router_data.connector_meta_data.as_ref(),
                )
            })
            .transpose()?;

        let capture_method = router_data
            .request
            .capture_method
            .map(payments_grpc::CaptureMethod::foreign_try_from)
            .transpose()?;
        let address = payments_grpc::PaymentAddress::foreign_try_from(router_data.address.clone())?;

        // Convert ucs_authentication_data from PreAuthenticate response to gRPC format
        let authentication_data = router_data
            .request
            .authentication_data
            .clone()
            .map(payments_grpc::AuthenticationData::foreign_try_from)
            .transpose()?;

        Ok(Self {
            merchant_order_id: Some(router_data.connector_request_reference_id.clone()),
            amount: router_data
                .request
                .minor_amount
                .map(|minor_amount| payments_grpc::Money {
                    minor_amount: minor_amount.get_amount_as_i64(),
                    currency: currency.into(),
                }),
            payment_method,
            customer: Some(payments_grpc::Customer {
                first_name: None,
                last_name: None,
                salutation: None,
                name: None,
                email: router_data
                    .request
                    .email
                    .clone()
                    .map(|e| e.expose().expose().into()),
                id: None,
                connector_customer_id: router_data.connector_customer.clone(),
                phone_number: None,
                phone_country_code: None,
                customer_document_details: to_grpc_customer_document_details(router_data),
                date_of_birth: router_data
                    .customer_date_of_birth
                    .as_ref()
                    .map(format_date_of_birth)
                    .transpose()?,
            }),
            address: Some(address),
            authentication_data,
            metadata: None,
            return_url: router_data
                .request
                .router_return_url
                .clone()
                .map(ExposeInterface::expose),
            continue_redirection_url: router_data
                .request
                .complete_authorize_url
                .clone()
                .map(ExposeInterface::expose),
            state: None,
            redirection_response: router_data
                .request
                .redirect_response
                .clone()
                .map(|redirection_response| {
                    payments_grpc::RedirectionResponse::foreign_try_from(redirection_response)
                })
                .transpose()?,
            browser_info: router_data
                .request
                .browser_info
                .clone()
                .map(payments_grpc::BrowserInformation::foreign_try_from)
                .transpose()?,
            connector_feature_data: None,
            capture_method: capture_method.map(|capture_method| capture_method.into()),
            webhook_url: router_data
                .request
                .webhook_url
                .clone()
                .map(ExposeInterface::expose),
            domain_data: None,
            // UCS reads 3DS values only from these typed fields; the
            // `metadata` / `connector_feature_data` passthroughs never carry them.
            merchant_details: ucs_merchant_details(router_data.connector_meta_data.as_ref()),
            acquirer_details: None,
            device_channel: ucs_device_channel(router_data.request.device_channel.clone()),
            sdk_information: ucs_sdk_information(router_data.request.sdk_information.clone()),
            three_ds_requestor_challenge_indicator: ucs_challenge_indicator(
                router_data.request.force_3ds_challenge,
                router_data.psd2_sca_exemption_type,
            ),
            three_ds_requestor_authentication_indicator: None,
            message_category: None,
            threeds_completion_indicator: None,
            setup_future_usage: None,
            customer_acceptance: None,
            enable_partial_authorization: None,
            payment_channel: None,
            billing_descriptor: None,
            l2_l3_data: None,
        })
    }
}

/// EMVCo `deviceChannel` for the typed 3DS contract.
fn ucs_device_channel(device_channel: Option<api_models::payments::DeviceChannel>) -> Option<i32> {
    device_channel.map(|channel| {
        i32::from(match channel {
            api_models::payments::DeviceChannel::App => payments_grpc::DeviceChannel::App,
            api_models::payments::DeviceChannel::Browser => payments_grpc::DeviceChannel::Browser,
        })
    })
}

/// An EC JWK is only usable with all four members; a partial key is left out so UCS rejects it
/// as missing instead of forwarding empty members to the DS.
fn ucs_sdk_ephemeral_public_key(
    jwk: &HashMap<String, String>,
) -> Option<payments_grpc::ThreeDsSdkEphemeralPublicKey> {
    let member = |name: &str| jwk.get(name).cloned();
    Some(payments_grpc::ThreeDsSdkEphemeralPublicKey {
        kty: member("kty")?,
        crv: member("crv")?,
        x: member("x")?,
        y: member("y")?,
    })
}

/// EMVCo `sdkInformation` for the typed 3DS contract. The JWK is sent as typed members
/// rather than the untyped map the router carries internally; a malformed key is dropped
/// rather than failing the payment, since the 3DS Server rejects it with a clearer error.
fn ucs_sdk_information(
    sdk_information: Option<api_models::payments::SdkInformation>,
) -> Option<payments_grpc::ThreeDsSdkInformation> {
    sdk_information.map(|sdk| payments_grpc::ThreeDsSdkInformation {
        sdk_app_id: sdk.sdk_app_id,
        sdk_enc_data: Some(sdk.sdk_enc_data.into()),
        sdk_ephem_pub_key: ucs_sdk_ephemeral_public_key(&sdk.sdk_ephem_pub_key),
        sdk_max_timeout: u32::from(sdk.sdk_max_timeout),
        sdk_reference_number: sdk.sdk_reference_number,
        sdk_trans_id: sdk.sdk_trans_id,
        sdk_type: sdk
            .sdk_type
            .map(|sdk_type| payments_grpc::ThreeDsSdkType::foreign_from(sdk_type).into()),
        sdk_server_signed_content: None,
        device_details: sdk
            .device_details
            .map(|details| payments_grpc::ThreeDsSdkDeviceDetails {
                device_type: details.device_type,
                device_brand: details.device_brand,
                device_os: details.device_os,
                device_display: details.device_display,
            }),
    })
}

impl ForeignFrom<api_models::payments::SdkType> for payments_grpc::ThreeDsSdkType {
    fn foreign_from(sdk_type: api_models::payments::SdkType) -> Self {
        match sdk_type {
            api_models::payments::SdkType::DefaultSdk => Self::Default,
            api_models::payments::SdkType::SplitSdk => Self::Split,
            api_models::payments::SdkType::LimitedSdk => Self::Limited,
            api_models::payments::SdkType::BrowserSdk => Self::Browser,
            api_models::payments::SdkType::ShellSdk => Self::Shell,
        }
    }
}

/// EMVCo `threeDSRequestorChallengeInd`, in the same precedence as the direct Netcetera
/// connector: `force_3ds_challenge` maps to "challenge mandated" (04), otherwise a TRA
/// exemption maps to "no challenge, TRA performed" (05); absent leaves the decision to the DS/ACS.
fn ucs_challenge_indicator(
    force_3ds_challenge: Option<bool>,
    psd2_sca_exemption_type: Option<common_enums::ScaExemptionType>,
) -> Option<i32> {
    if force_3ds_challenge.unwrap_or(false) {
        Some(payments_grpc::ThreeDsRequestorChallengeIndicator::ChallengeMandated)
    } else if psd2_sca_exemption_type
        == Some(common_enums::ScaExemptionType::TransactionRiskAnalysis)
    {
        Some(payments_grpc::ThreeDsRequestorChallengeIndicator::NoChallengeTra)
    } else {
        None
    }
    .map(i32::from)
}

/// Builds the typed 3DS `merchant_details` from the authentication
/// connector's metadata (`NetceteraMetadata`).
fn ucs_merchant_details(
    connector_meta_data: Option<&common_utils::pii::SecretSerdeValue>,
) -> Option<payments_grpc::MerchantDetails> {
    let netcetera_meta = connector_meta_data.and_then(|meta| {
        serde_json::from_value::<super::connector_config::NetceteraMetadata>(meta.clone().expose())
            .ok()
    })?;

    let merchant_category_code = netcetera_meta
        .mcc
        .as_ref()
        .and_then(|mcc| mcc.get_code().ok())
        .map(u32::from);
    let merchant_country_code = netcetera_meta
        .merchant_country_code
        .as_deref()
        .and_then(ucs_country_alpha2_from_numeric);

    (merchant_category_code.is_some()
        || merchant_country_code.is_some()
        || netcetera_meta.merchant_name.is_some())
    .then_some(payments_grpc::MerchantDetails {
        merchant_id: None,
        merchant_category_code,
        merchant_name: netcetera_meta.merchant_name,
        merchant_country_code,
    })
}

/// Converts an ISO 3166-1 numeric country code (e.g. "840"), the form 3DS merchant and acquirer
/// config store it in, into the UCS `CountryAlpha2` enum value.
fn ucs_country_alpha2_from_numeric(numeric: &str) -> Option<i32> {
    numeric
        .parse::<u32>()
        .ok()
        .and_then(|numeric| common_enums::Country::from_numeric(numeric).ok())
        .map(common_enums::Country::to_alpha2)
        .and_then(|alpha2| payments_grpc::CountryAlpha2::from_str_name(&alpha2.to_string()))
        .map(i32::from)
}

/// Acquirer details for the external 3DS authenticate (AReq) call, sourced from the PSP
/// connector's metadata or the profile's card-network acquirer config.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct AcquirerMetadata {
    pub acquirer_bin: Option<String>,
    pub acquirer_merchant_id: Option<String>,
    pub acquirer_country_code: Option<String>,
}

impl AcquirerMetadata {
    pub fn is_empty(&self) -> bool {
        self.acquirer_bin.is_none()
            && self.acquirer_merchant_id.is_none()
            && self.acquirer_country_code.is_none()
    }
}

impl ForeignFrom<AcquirerMetadata> for payments_grpc::AcquirerDetails {
    fn foreign_from(acquirer: AcquirerMetadata) -> Self {
        Self {
            acquirer_bin: acquirer.acquirer_bin,
            acquirer_merchant_id: acquirer.acquirer_merchant_id,
            acquirer_country_code: acquirer
                .acquirer_country_code
                .as_deref()
                .and_then(ucs_country_alpha2_from_numeric),
        }
    }
}

// External-vault-proxy variant of the Authenticate request builder above: the proxy has no
// real card in `payment_method_data` (it lives in the external vault), so the payment method
// is built from the resolved `ExternalVaultPaymentMethodData` alias instead.
impl
    transformers::ForeignTryFrom<(
        &RouterData<
            uas_flows::Authenticate,
            router_request_types::PaymentsAuthenticateData,
            PaymentsResponseData,
        >,
        &hyperswitch_domain_models::payment_method_data::ExternalVaultPaymentMethodData,
    )> for payments_grpc::PaymentMethodAuthenticationServiceAuthenticateRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;
    fn foreign_try_from(
        (router_data, external_vault_pmd): (
            &RouterData<
                uas_flows::Authenticate,
                router_request_types::PaymentsAuthenticateData,
                PaymentsResponseData,
            >,
            &hyperswitch_domain_models::payment_method_data::ExternalVaultPaymentMethodData,
        ),
    ) -> Result<Self, Self::Error> {
        let currency = payments_grpc::Currency::foreign_try_from(
            router_data.request.currency.unwrap_or_default(),
        )?;

        let payment_method =
            unified_connector_service::build_unified_connector_service_payment_method_for_external_proxy(
                external_vault_pmd.clone(),
                router_data.request.payment_method_type,
            )?;

        let capture_method = router_data
            .request
            .capture_method
            .map(payments_grpc::CaptureMethod::foreign_try_from)
            .transpose()?;
        let address = payments_grpc::PaymentAddress::foreign_try_from(router_data.address.clone())?;

        let authentication_data = router_data
            .request
            .authentication_data
            .clone()
            .map(payments_grpc::AuthenticationData::foreign_try_from)
            .transpose()?;

        Ok(Self {
            merchant_order_id: Some(router_data.connector_request_reference_id.clone()),
            amount: router_data
                .request
                .minor_amount
                .map(|minor_amount| payments_grpc::Money {
                    minor_amount: minor_amount.get_amount_as_i64(),
                    currency: currency.into(),
                }),
            payment_method: Some(payment_method),
            customer: Some(payments_grpc::Customer {
                first_name: None,
                last_name: None,
                salutation: None,
                name: None,
                email: router_data
                    .request
                    .email
                    .clone()
                    .map(|e| e.expose().expose().into()),
                id: None,
                connector_customer_id: router_data.connector_customer.clone(),
                phone_number: None,
                phone_country_code: None,
                customer_document_details: to_grpc_customer_document_details(router_data),
                date_of_birth: router_data
                    .customer_date_of_birth
                    .as_ref()
                    .map(format_date_of_birth)
                    .transpose()?,
            }),
            address: Some(address),
            authentication_data,
            metadata: None,
            return_url: router_data
                .request
                .router_return_url
                .clone()
                .map(ExposeInterface::expose),
            continue_redirection_url: router_data
                .request
                .complete_authorize_url
                .clone()
                .map(ExposeInterface::expose),
            state: None,
            redirection_response: router_data
                .request
                .redirect_response
                .clone()
                .map(|redirection_response| {
                    payments_grpc::RedirectionResponse::foreign_try_from(redirection_response)
                })
                .transpose()?,
            browser_info: router_data
                .request
                .browser_info
                .clone()
                .map(payments_grpc::BrowserInformation::foreign_try_from)
                .transpose()?,
            connector_feature_data: None,
            capture_method: capture_method.map(|capture_method| capture_method.into()),
            webhook_url: router_data
                .request
                .webhook_url
                .clone()
                .map(ExposeInterface::expose),
            domain_data: None,
            // UCS reads 3DS values only from these typed fields; the
            // `metadata` / `connector_feature_data` passthroughs never carry them.
            merchant_details: ucs_merchant_details(router_data.connector_meta_data.as_ref()),
            acquirer_details: None,
            device_channel: ucs_device_channel(router_data.request.device_channel.clone()),
            sdk_information: ucs_sdk_information(router_data.request.sdk_information.clone()),
            three_ds_requestor_challenge_indicator: ucs_challenge_indicator(
                router_data.request.force_3ds_challenge,
                router_data.psd2_sca_exemption_type,
            ),
            three_ds_requestor_authentication_indicator: None,
            message_category: None,
            threeds_completion_indicator: None,
            setup_future_usage: None,
            customer_acceptance: None,
            enable_partial_authorization: None,
            payment_channel: None,
            billing_descriptor: None,
            l2_l3_data: None,
        })
    }
}

impl
    transformers::ForeignTryFrom<
        &RouterData<
            uas_flows::PostAuthenticate,
            router_request_types::PaymentsPostAuthenticateData,
            PaymentsResponseData,
        >,
    > for payments_grpc::PaymentMethodAuthenticationServicePostAuthenticateRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;
    fn foreign_try_from(
        router_data: &RouterData<
            uas_flows::PostAuthenticate,
            router_request_types::PaymentsPostAuthenticateData,
            PaymentsResponseData,
        >,
    ) -> Result<Self, Self::Error> {
        let currency = payments_grpc::Currency::foreign_try_from(
            router_data.request.currency.unwrap_or_default(),
        )?;

        let address = payments_grpc::PaymentAddress::foreign_try_from(router_data.address.clone())?;

        let payment_method = router_data
            .request
            .payment_method_data
            .clone()
            .map(|payment_method_data| {
                unified_connector_service::build_unified_connector_service_payment_method(
                    payment_method_data,
                    router_data.request.payment_method_type,
                    router_data.payment_method_token.as_ref(),
                    router_data.connector_meta_data.as_ref(),
                )
            })
            .transpose()?;
        let capture_method = router_data
            .request
            .capture_method
            .map(payments_grpc::CaptureMethod::foreign_try_from)
            .transpose()?;

        let state = router_data
            .access_token
            .as_ref()
            .map(ConnectorState::foreign_from);

        Ok(Self {
            merchant_order_id: Some(router_data.connector_request_reference_id.clone()),
            amount: router_data
                .request
                .minor_amount
                .map(|minor_amount| payments_grpc::Money {
                    minor_amount: minor_amount.get_amount_as_i64(),
                    currency: currency.into(),
                }),
            payment_method,
            customer: Some(payments_grpc::Customer {
                first_name: None,
                last_name: None,
                salutation: None,
                name: None,
                email: router_data
                    .request
                    .email
                    .clone()
                    .map(|e| e.expose().expose().into()),
                id: None,
                connector_customer_id: router_data.connector_customer.clone(),
                phone_number: None,
                phone_country_code: None,
                customer_document_details: to_grpc_customer_document_details(router_data),
                date_of_birth: router_data
                    .customer_date_of_birth
                    .as_ref()
                    .map(format_date_of_birth)
                    .transpose()?,
            }),
            address: Some(address),
            authentication_data: None,
            metadata: None,
            return_url: None,
            continue_redirection_url: None,
            state,
            redirection_response: router_data
                .request
                .redirect_response
                .clone()
                .map(|redirection_response| {
                    payments_grpc::RedirectionResponse::foreign_try_from(redirection_response)
                })
                .transpose()?,
            browser_info: router_data
                .request
                .browser_info
                .clone()
                .map(payments_grpc::BrowserInformation::foreign_try_from)
                .transpose()?,
            connector_feature_data: None,
            connector_order_reference_id: router_data
                .request
                .order_id
                .clone()
                .or_else(|| router_data.request.connector_transaction_id.clone()),
            capture_method: capture_method.map(|capture_method| capture_method.into()),
        })
    }
}

// External-vault-proxy variant of the PostAuthenticate request builder above: builds the
// payment method from the resolved `ExternalVaultPaymentMethodData` alias instead of a real
// `payment_method_data`.
impl
    transformers::ForeignTryFrom<(
        &RouterData<
            uas_flows::PostAuthenticate,
            router_request_types::PaymentsPostAuthenticateData,
            PaymentsResponseData,
        >,
        &hyperswitch_domain_models::payment_method_data::ExternalVaultPaymentMethodData,
    )> for payments_grpc::PaymentMethodAuthenticationServicePostAuthenticateRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;
    fn foreign_try_from(
        (router_data, external_vault_pmd): (
            &RouterData<
                uas_flows::PostAuthenticate,
                router_request_types::PaymentsPostAuthenticateData,
                PaymentsResponseData,
            >,
            &hyperswitch_domain_models::payment_method_data::ExternalVaultPaymentMethodData,
        ),
    ) -> Result<Self, Self::Error> {
        let currency = payments_grpc::Currency::foreign_try_from(
            router_data.request.currency.unwrap_or_default(),
        )?;

        let address = payments_grpc::PaymentAddress::foreign_try_from(router_data.address.clone())?;

        let payment_method =
            unified_connector_service::build_unified_connector_service_payment_method_for_external_proxy(
                external_vault_pmd.clone(),
                router_data.request.payment_method_type,
            )?;

        let capture_method = router_data
            .request
            .capture_method
            .map(payments_grpc::CaptureMethod::foreign_try_from)
            .transpose()?;

        Ok(Self {
            merchant_order_id: Some(router_data.connector_request_reference_id.clone()),
            amount: router_data
                .request
                .minor_amount
                .map(|minor_amount| payments_grpc::Money {
                    minor_amount: minor_amount.get_amount_as_i64(),
                    currency: currency.into(),
                }),
            payment_method: Some(payment_method),
            customer: Some(payments_grpc::Customer {
                first_name: None,
                last_name: None,
                salutation: None,
                name: None,
                email: router_data
                    .request
                    .email
                    .clone()
                    .map(|e| e.expose().expose().into()),
                id: None,
                connector_customer_id: router_data.connector_customer.clone(),
                phone_number: None,
                phone_country_code: None,
                customer_document_details: to_grpc_customer_document_details(router_data),
                date_of_birth: router_data
                    .customer_date_of_birth
                    .as_ref()
                    .map(format_date_of_birth)
                    .transpose()?,
            }),
            address: Some(address),
            authentication_data: None,
            metadata: None,
            return_url: None,
            continue_redirection_url: None,
            state: router_data
                .access_token
                .as_ref()
                .map(ConnectorState::foreign_from),
            redirection_response: router_data
                .request
                .redirect_response
                .clone()
                .map(|redirection_response| {
                    payments_grpc::RedirectionResponse::foreign_try_from(redirection_response)
                })
                .transpose()?,
            browser_info: router_data
                .request
                .browser_info
                .clone()
                .map(payments_grpc::BrowserInformation::foreign_try_from)
                .transpose()?,
            connector_feature_data: None,
            connector_order_reference_id: router_data
                .request
                .order_id
                .clone()
                .or_else(|| router_data.request.connector_transaction_id.clone()),
            capture_method: capture_method.map(|capture_method| capture_method.into()),
        })
    }
}

impl
    transformers::ForeignTryFrom<
        &RouterData<
            uas_flows::PreAuthenticate,
            router_request_types::PaymentsPreAuthenticateData,
            PaymentsResponseData,
        >,
    > for payments_grpc::PaymentMethodAuthenticationServicePreAuthenticateRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;
    fn foreign_try_from(
        router_data: &RouterData<
            uas_flows::PreAuthenticate,
            router_request_types::PaymentsPreAuthenticateData,
            PaymentsResponseData,
        >,
    ) -> Result<Self, Self::Error> {
        let currency = payments_grpc::Currency::foreign_try_from(
            router_data.request.currency.unwrap_or_default(),
        )?;

        let payment_method =
            unified_connector_service::build_unified_connector_service_payment_method(
                router_data.request.payment_method_data.clone(),
                router_data.request.payment_method_type,
                router_data.payment_method_token.as_ref(),
                router_data.connector_meta_data.as_ref(),
            )?;

        let capture_method = router_data
            .request
            .capture_method
            .map(payments_grpc::CaptureMethod::foreign_try_from)
            .transpose()?;

        let address = payments_grpc::PaymentAddress::foreign_try_from(router_data.address.clone())?;
        let metadata = router_data
            .request
            .metadata
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .change_context(UnifiedConnectorServiceError::RequestEncodingFailed)?
            .map(|s| s.into());
        let state = router_data
            .access_token
            .as_ref()
            .map(ConnectorState::foreign_from);

        Ok(Self {
            merchant_order_id: Some(router_data.connector_request_reference_id.clone()),
            amount: Some(payments_grpc::Money {
                minor_amount: router_data.request.minor_amount.get_amount_as_i64(),
                currency: currency.into(),
            }),
            payment_method: Some(payment_method),
            customer: Some(payments_grpc::Customer {
                first_name: None,
                last_name: None,
                salutation: None,
                name: router_data
                    .request
                    .customer_name
                    .clone()
                    .map(|customer_name| customer_name.peek().to_owned()),
                email: router_data
                    .request
                    .email
                    .clone()
                    .map(|e| e.expose().expose().into()),
                id: None,
                connector_customer_id: router_data.connector_customer.clone(),
                phone_number: None,
                phone_country_code: None,
                customer_document_details: to_grpc_customer_document_details(router_data),
                date_of_birth: router_data
                    .customer_date_of_birth
                    .as_ref()
                    .map(format_date_of_birth)
                    .transpose()?,
            }),
            address: Some(address),
            enrolled_for_3ds: router_data.request.enrolled_for_3ds,
            metadata,
            return_url: router_data
                .request
                .router_return_url
                .clone()
                .map(ExposeInterface::expose),
            continue_redirection_url: router_data
                .request
                .complete_authorize_url
                .clone()
                .map(ExposeInterface::expose),
            state,
            browser_info: router_data
                .request
                .browser_info
                .clone()
                .map(payments_grpc::BrowserInformation::foreign_try_from)
                .transpose()?,
            connector_feature_data: build_nuvei_session_token_feature_data(
                &router_data.connector,
                router_data.session_token.as_ref(),
            )?,
            capture_method: capture_method.map(|capture_method| capture_method.into()),
            description: router_data.description.clone(),
            merchant_transaction_id: None,
            // Forward the order created by the preceding CreateOrder leg. Elavon PG's
            // hosted-payment-page 3DS opens its payment session against that Order resource.
            // This is the live path for card 3DS; setting only the external-vault variant
            // below silently leaves the field None and the connector rejects the session.
            connector_order_id: router_data.request.order_id.clone(),
            test_mode: router_data.test_mode,
            session_token: None,
        })
    }
}

// External-vault-proxy variant of the PreAuthenticate request builder above: builds the
// payment method from the resolved `ExternalVaultPaymentMethodData` alias instead of a real
// `payment_method_data`.
impl
    transformers::ForeignTryFrom<(
        &RouterData<
            uas_flows::PreAuthenticate,
            router_request_types::PaymentsPreAuthenticateData,
            PaymentsResponseData,
        >,
        &hyperswitch_domain_models::payment_method_data::ExternalVaultPaymentMethodData,
    )> for payments_grpc::PaymentMethodAuthenticationServicePreAuthenticateRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;
    fn foreign_try_from(
        (router_data, external_vault_pmd): (
            &RouterData<
                uas_flows::PreAuthenticate,
                router_request_types::PaymentsPreAuthenticateData,
                PaymentsResponseData,
            >,
            &hyperswitch_domain_models::payment_method_data::ExternalVaultPaymentMethodData,
        ),
    ) -> Result<Self, Self::Error> {
        let currency = payments_grpc::Currency::foreign_try_from(
            router_data.request.currency.unwrap_or_default(),
        )?;

        let payment_method =
            unified_connector_service::build_unified_connector_service_payment_method_for_external_proxy(
                external_vault_pmd.clone(),
                router_data.request.payment_method_type,
            )?;

        let capture_method = router_data
            .request
            .capture_method
            .map(payments_grpc::CaptureMethod::foreign_try_from)
            .transpose()?;

        let address = payments_grpc::PaymentAddress::foreign_try_from(router_data.address.clone())?;
        let metadata = router_data
            .request
            .metadata
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .change_context(UnifiedConnectorServiceError::RequestEncodingFailed)?
            .map(|s| s.into());

        Ok(Self {
            merchant_order_id: Some(router_data.connector_request_reference_id.clone()),
            amount: Some(payments_grpc::Money {
                minor_amount: router_data.request.minor_amount.get_amount_as_i64(),
                currency: currency.into(),
            }),
            payment_method: Some(payment_method),
            customer: Some(payments_grpc::Customer {
                first_name: None,
                last_name: None,
                salutation: None,
                name: router_data
                    .request
                    .customer_name
                    .clone()
                    .map(|customer_name| customer_name.peek().to_owned()),
                email: router_data
                    .request
                    .email
                    .clone()
                    .map(|e| e.expose().expose().into()),
                id: None,
                connector_customer_id: router_data.connector_customer.clone(),
                phone_number: None,
                phone_country_code: None,
                customer_document_details: to_grpc_customer_document_details(router_data),
                date_of_birth: router_data
                    .customer_date_of_birth
                    .as_ref()
                    .map(format_date_of_birth)
                    .transpose()?,
            }),
            address: Some(address),
            enrolled_for_3ds: router_data.request.enrolled_for_3ds,
            metadata,
            return_url: router_data
                .request
                .router_return_url
                .clone()
                .map(ExposeInterface::expose),
            continue_redirection_url: router_data
                .request
                .complete_authorize_url
                .clone()
                .map(ExposeInterface::expose),
            state: None,
            browser_info: router_data
                .request
                .browser_info
                .clone()
                .map(payments_grpc::BrowserInformation::foreign_try_from)
                .transpose()?,
            connector_feature_data: build_nuvei_session_token_feature_data(
                &router_data.connector,
                router_data.session_token.as_ref(),
            )?,
            capture_method: capture_method.map(|capture_method| capture_method.into()),
            description: router_data.description.clone(),
            merchant_transaction_id: Some(router_data.connector_request_reference_id.clone()),
            // Forward the order created by the preceding CreateOrder leg. Elavon PG's
            // hosted-payment-page 3DS opens its payment session against that Order resource.
            connector_order_id: router_data.request.order_id.clone(),
            test_mode: router_data.test_mode,
            session_token: None,
        })
    }
}

/// Maps the `X-Client-Platform` header value to Prism's `ClientPlatform`. Connectors such as Rapid
/// Connect use it to tell in-app wallet payments from web ones. `Unknown` is not sent.
fn client_platform_to_grpc(
    client_platform: &common_enums::ClientPlatform,
) -> Option<payments_grpc::ClientPlatform> {
    match client_platform {
        common_enums::ClientPlatform::Web => Some(payments_grpc::ClientPlatform::Web),
        common_enums::ClientPlatform::Ios => Some(payments_grpc::ClientPlatform::Ios),
        common_enums::ClientPlatform::Android => Some(payments_grpc::ClientPlatform::Android),
        common_enums::ClientPlatform::Unknown => None,
    }
}

/// `client_platform` for the Prism Authorize and SetupRecurring requests, from the request's
/// `X-Client-Platform` header. Left unset when the header is missing or `Unknown`.
pub(crate) fn get_grpc_client_platform(
    header_payload: Option<&hyperswitch_domain_models::payments::HeaderPayload>,
) -> Option<i32> {
    header_payload
        .and_then(|header_payload| header_payload.x_client_platform.as_ref())
        .and_then(client_platform_to_grpc)
        .map(i32::from)
}

/// Details of the original authorization that follow-up requests send back to Prism.
struct OriginalAuthorizationDetails<'a> {
    network_transaction_id: Option<&'a String>,
    network_transaction_link_id: Option<&'a String>,
    additional_payment_method_data: Option<&'a AdditionalPaymentData>,
    setup_future_usage: Option<storage_enums::FutureUsage>,
    customer_acceptance: Option<&'a common_types::payments::CustomerAcceptance>,
    mit_category: Option<common_enums::MitCategory>,
    off_session: Option<bool>,
    is_stored_credential: Option<bool>,
}

/// Original authorization data that capture, void, reverse and refund send back to Prism; `None` when empty.
fn build_original_authorization_data(
    details: OriginalAuthorizationDetails<'_>,
) -> Result<
    Option<payments_grpc::OriginalAuthorizationData>,
    error_stack::Report<UnifiedConnectorServiceError>,
> {
    use transformers::ForeignTryFrom;

    let OriginalAuthorizationDetails {
        network_transaction_id,
        network_transaction_link_id,
        additional_payment_method_data,
        setup_future_usage,
        customer_acceptance,
        mit_category,
        off_session,
        is_stored_credential,
    } = details;

    let original_authorization_data = payments_grpc::OriginalAuthorizationData {
        network_transaction_id: network_transaction_id.cloned(),
        network_transaction_link_id: network_transaction_link_id.cloned(),
        additional_payment_data: additional_payment_method_data
            .cloned()
            .map(payments_grpc::AdditionalPaymentData::foreign_from),
        setup_future_usage: setup_future_usage
            .map(payments_grpc::FutureUsage::foreign_try_from)
            .transpose()?
            .map(|future_usage| future_usage.into()),
        customer_acceptance: customer_acceptance
            .cloned()
            .map(payments_grpc::CustomerAcceptance::foreign_try_from)
            .transpose()?,
        mit_category: mit_category
            .map(|mit_category| payments_grpc::MitCategory::foreign_from(mit_category).into()),
        off_session,
        is_stored_credential,
    };

    Ok(
        (original_authorization_data != payments_grpc::OriginalAuthorizationData::default())
            .then_some(original_authorization_data),
    )
}

impl transformers::ForeignTryFrom<&RouterData<Capture, PaymentsCaptureData, PaymentsResponseData>>
    for payments_grpc::PaymentServiceCaptureRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        router_data: &RouterData<Capture, PaymentsCaptureData, PaymentsResponseData>,
    ) -> Result<Self, Self::Error> {
        let connector_transaction_id = router_data.request.connector_transaction_id.clone();

        let currency = payments_grpc::Currency::foreign_try_from(router_data.request.currency)?;

        let browser_info = router_data
            .request
            .browser_info
            .clone()
            .map(payments_grpc::BrowserInformation::foreign_try_from)
            .transpose()?;

        let capture_method = router_data
            .request
            .capture_method
            .map(payments_grpc::CaptureMethod::foreign_try_from)
            .transpose()?;

        let state = router_data
            .access_token
            .as_ref()
            .map(ConnectorState::foreign_from);

        let payment_method = router_data
            .request
            .payment_method_data
            .clone()
            .map(|payment_method_data| {
                unified_connector_service::build_unified_connector_service_payment_method(
                    payment_method_data,
                    router_data.payment_method_type,
                    router_data.payment_method_token.as_ref(),
                    router_data.connector_meta_data.as_ref(),
                )
            })
            .transpose()?;
        let settlement = multi_currency_processing::resolve_operation_multi_currency_processing(
            &router_data.connector,
            router_data.request.payment_feature_metadata.as_ref(),
            router_data
                .request
                .feature_metadata
                .as_ref()
                .and_then(|metadata| metadata.multi_currency_processing.as_ref()),
        )
        .map_err(|error| {
            report!(
                UnifiedConnectorServiceError::RequestEncodingFailedWithReason(error.to_string())
            )
        })
        .attach_printable("Invalid MCP data for UCS capture request")?;
        let currency_conversion_data = convert_operation_currency_conversion_data(settlement)?;

        let original_authorization_data =
            build_original_authorization_data(OriginalAuthorizationDetails {
                network_transaction_id: router_data.request.network_transaction_id.as_ref(),
                network_transaction_link_id: router_data
                    .request
                    .network_transaction_link_id
                    .as_ref(),
                additional_payment_method_data: router_data
                    .request
                    .additional_payment_method_data
                    .as_ref(),
                setup_future_usage: router_data.request.setup_future_usage,
                customer_acceptance: router_data.request.customer_acceptance.as_ref(),
                mit_category: router_data.request.mit_category,
                off_session: router_data.request.off_session,
                is_stored_credential: router_data.request.is_stored_credential,
            })?;

        Ok(Self {
            split_settlement: None,
            domain_data: None,
            payment_method,
            connector_transaction_id,
            merchant_capture_id: Some(router_data.connector_request_reference_id.clone()),
            original_authorization_data,
            amount_to_capture: Some(payments_grpc::Money {
                minor_amount: router_data
                    .request
                    .minor_amount_to_capture
                    .get_amount_as_i64(),
                currency: currency.into(),
            }),
            total_authorized_amount: Some(payments_grpc::Money {
                minor_amount: router_data.request.minor_payment_amount.get_amount_as_i64(),
                currency: currency.into(),
            }),
            capture_method: capture_method.map(|capture_method| capture_method.into()),
            metadata: router_data
                .request
                .metadata
                .as_ref()
                .map(serde_json::to_string)
                .transpose()
                .change_context(UnifiedConnectorServiceError::RequestEncodingFailed)?
                .map(|s| s.into()),
            browser_info,
            multiple_capture_data: router_data.request.multiple_capture_data.as_ref().map(
                |multiple_capture_request_data| payments_grpc::MultipleCaptureRequestData {
                    capture_sequence: multiple_capture_request_data.capture_sequence.into(),
                    capture_reference: multiple_capture_request_data.capture_reference.clone(),
                },
            ),
            state,
            connector_feature_data: router_data
                .request
                .connector_meta
                .as_ref()
                .map(serde_json::to_string)
                .transpose()
                .change_context(UnifiedConnectorServiceError::RequestEncodingFailed)?
                .map(|s| s.into()),
            test_mode: router_data.test_mode,
            merchant_order_id: router_data.request.merchant_order_reference_id.clone(),
            merchant_request_id: None,
            split_payments: router_data
                .request
                .split_payments
                .as_ref()
                .map(payments_grpc::SplitPaymentsDetails::foreign_from),
            order_tax_amount: router_data.request.order_tax_amount.map(|amount| {
                payments_grpc::Money {
                    minor_amount: amount.get_amount_as_i64(),
                    currency: currency.into(),
                }
            }),
            currency_conversion_data,
            integrity_specifications: Some(payments_grpc::IntegritySpecifications {
                allow_amount_mismatch: router_data.accept_amount_mismatch.map(|accept| *accept),
            }),
            is_overcapture_enabled: router_data
                .request
                .is_overcapture_enabled
                .map(|enabled| *enabled),
        })
    }
}

impl
    transformers::ForeignTryFrom<
        &RouterData<
            api::CompleteAuthorize,
            crate::types::CompleteAuthorizeData,
            PaymentsResponseData,
        >,
    > for payments_grpc::PaymentServiceAuthorizeRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        router_data: &RouterData<
            api::CompleteAuthorize,
            crate::types::CompleteAuthorizeData,
            PaymentsResponseData,
        >,
    ) -> Result<Self, Self::Error> {
        let currency = payments_grpc::Currency::foreign_try_from(router_data.request.currency)?;

        let payment_method = router_data
            .request
            .payment_method_data
            .clone()
            .map(|payment_method_data| {
                unified_connector_service::build_unified_connector_service_payment_method(
                    payment_method_data,
                    router_data.request.payment_method_type,
                    router_data.payment_method_token.as_ref(),
                    router_data.connector_meta_data.as_ref(),
                )
            })
            .transpose()?;

        let address = payments_grpc::PaymentAddress::foreign_try_from(router_data.address.clone())?;

        let auth_type =
            payments_grpc::AuthenticationType::foreign_try_from(AuthenticationType::NoThreeDs)?;

        let browser_info = router_data
            .request
            .browser_info
            .clone()
            .map(payments_grpc::BrowserInformation::foreign_try_from)
            .transpose()?;

        let capture_method = router_data
            .request
            .capture_method
            .map(payments_grpc::CaptureMethod::foreign_try_from)
            .transpose()?;

        let metadata = router_data
            .request
            .metadata
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .change_context(UnifiedConnectorServiceError::RequestEncodingFailed)?
            .map(|s| s.into());
        let authentication_data = router_data
            .request
            .authentication_data
            .clone()
            .map(payments_grpc::AuthenticationData::foreign_try_from)
            .transpose()?;

        let currency_conversion_data = convert_currency_conversion_data(
            &router_data.connector,
            router_data.request.feature_metadata.as_ref(),
        )?;

        Ok(Self {
            merchant_details: None,
            risk_assessment_data: None,
            split_settlement: None,
            split_payments: None,
            domain_data: None,
            mit_category: None,
            surcharge_amount: None,
            amount: Some(payments_grpc::Money {
                minor_amount: router_data.request.minor_amount.get_amount_as_i64(),
                currency: currency.into(),
            }),
            billing_descriptor: None,
            payment_method,
            return_url: router_data
                .request
                .complete_authorize_url
                .clone()
                .map(ExposeInterface::expose),
            address: Some(address),
            auth_type: auth_type.into(),
            enrolled_for_3ds: Some(false),
            request_incremental_authorization: Some(false),
            customer: Some(payments_grpc::Customer {
                first_name: None,
                last_name: None,
                salutation: None,
                name: None,
                email: router_data
                    .request
                    .email
                    .clone()
                    .map(|e| e.expose().expose().into()),
                id: None,
                connector_customer_id: router_data.connector_customer.clone(),
                phone_number: None,
                phone_country_code: None,
                customer_document_details: to_grpc_customer_document_details(router_data),
                date_of_birth: router_data
                    .customer_date_of_birth
                    .as_ref()
                    .map(format_date_of_birth)
                    .transpose()?,
            }),
            browser_info,
            locale: None,
            session_token: None,
            order_tax_amount: None,
            capture_method: capture_method.map(|capture_method| capture_method.into()),
            webhook_url: None, // CompleteAuthorize doesn't have webhook_url
            complete_authorize_url: router_data
                .request
                .complete_authorize_url
                .clone()
                .map(ExposeInterface::expose),
            setup_future_usage: router_data
                .request
                .setup_future_usage
                .map(payments_grpc::FutureUsage::foreign_try_from)
                .transpose()?
                .map(|s| s.into()),
            off_session: router_data.request.off_session,
            is_stored_credential: router_data.request.is_stored_credential,
            customer_acceptance: router_data
                .request
                .customer_acceptance
                .clone()
                .map(payments_grpc::CustomerAcceptance::foreign_try_from)
                .transpose()?,
            order_category: None,
            payment_experience: None,
            authentication_data,
            request_extended_authorization: None,
            merchant_order_id: router_data.request.merchant_order_reference_id.clone(),
            shipping_cost: None,
            merchant_transaction_id: Some(router_data.connector_request_reference_id.clone()),
            metadata,
            test_mode: router_data.test_mode,
            state: None,
            description: None,
            setup_mandate_details: None,
            statement_descriptor_name: None,
            statement_descriptor_suffix: None,
            order_details: vec![],
            connector_feature_data: None,
            enable_partial_authorization: None,
            payment_channel: None,
            tokenization_strategy: router_data
                .request
                .tokenization
                .map(payments_grpc::Tokenization::foreign_from)
                .map(Into::into),
            threeds_completion_indicator: None,
            redirection_response: None,
            continue_redirection_url: None,
            connector_order_id: router_data
                .request
                .order_id
                .clone()
                .or_else(|| router_data.request.connector_transaction_id.clone()),
            l2_l3_data: build_ucs_l2_l3_data(router_data.l2_l3_data.as_deref()),
            merchant_request_id: None,
            partner_merchant_identifier_details: None,
            currency_conversion_data,
            is_account_funding_transaction: router_data.request.is_account_funded_transaction,
            sender_details: router_data
                .request
                .sender_details
                .as_ref()
                .map(payments_grpc::SenderDetails::foreign_try_from)
                .transpose()?,
            recipient_details: router_data
                .request
                .recipient_details
                .as_ref()
                .map(payments_grpc::RecipientDetails::foreign_try_from)
                .transpose()?,
            purpose_of_payment: router_data
                .request
                .connector_intent_metadata
                .as_ref()
                .and_then(|metadata| {
                    common_enums::connector_enums::Connector::from_str(
                        router_data.connector.as_str(),
                    )
                    .ok()
                    .and_then(|connector| connector_purpose_of_payment(metadata, connector))
                }),
            additional_connector_details: router_data
                .request
                .connector_intent_metadata
                .as_ref()
                .map(payments_grpc::AdditionalConnectorDetails::foreign_from),
            business_country: router_data.request.business_country.map(|c| c.to_string()),
            enable_avs_check: None,
            enable_account_name_verification: router_data.request.enable_account_name_verification,
            integrity_specifications: Some(payments_grpc::IntegritySpecifications {
                allow_amount_mismatch: router_data.accept_amount_mismatch.map(|accept| *accept),
            }),
            payment_expiry: None,
            client_platform: get_grpc_client_platform(router_data.header_payload.as_ref()),
        })
    }
}

impl
    transformers::ForeignTryFrom<
        &RouterData<Authorize, PaymentsAuthorizeData, PaymentsResponseData>,
    > for payments_grpc::PaymentServiceAuthorizeRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        router_data: &RouterData<Authorize, PaymentsAuthorizeData, PaymentsResponseData>,
    ) -> Result<Self, Self::Error> {
        let currency = payments_grpc::Currency::foreign_try_from(router_data.request.currency)?;

        let payment_method =
            unified_connector_service::build_unified_connector_service_payment_method(
                router_data.request.payment_method_data.clone(),
                router_data.request.payment_method_type,
                router_data.payment_method_token.as_ref(),
                router_data.connector_meta_data.as_ref(),
            )?;

        let address = payments_grpc::PaymentAddress::foreign_try_from(router_data.address.clone())?;

        let auth_type = payments_grpc::AuthenticationType::foreign_try_from(router_data.auth_type)?;

        let browser_info = router_data
            .request
            .browser_info
            .clone()
            .map(payments_grpc::BrowserInformation::foreign_try_from)
            .transpose()?;

        let capture_method = router_data
            .request
            .capture_method
            .map(payments_grpc::CaptureMethod::foreign_try_from)
            .transpose()?;

        let authentication_data = router_data
            .request
            .authentication_data
            .clone()
            .map(payments_grpc::AuthenticationData::foreign_try_from)
            .transpose()?;
        let metadata = router_data
            .request
            .metadata
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .change_context(UnifiedConnectorServiceError::RequestEncodingFailed)?
            .map(|s| s.into());
        let setup_future_usage = router_data
            .request
            .setup_future_usage
            .map(payments_grpc::FutureUsage::foreign_try_from)
            .transpose()?;

        let customer_acceptance = router_data
            .request
            .customer_acceptance
            .clone()
            .map(payments_grpc::CustomerAcceptance::foreign_try_from)
            .transpose()?;

        let state = router_data
            .access_token
            .as_ref()
            .map(ConnectorState::foreign_from);
        let order_details = build_ucs_order_details(router_data.request.order_details.as_deref());
        let l2_l3_data = build_ucs_l2_l3_data(router_data.l2_l3_data.as_deref());
        let currency_conversion_data = convert_currency_conversion_data(
            &router_data.connector,
            router_data.request.feature_metadata.as_ref(),
        )?;

        Ok(Self {
            merchant_details: None,
            risk_assessment_data: None,
            split_settlement: None,
            split_payments: router_data
                .request
                .split_payments
                .as_ref()
                .map(payments_grpc::SplitPaymentsDetails::foreign_from),
            domain_data: None,
            mit_category: None,
            surcharge_amount: None,
            amount: Some(payments_grpc::Money {
                minor_amount: router_data.request.minor_amount.get_amount_as_i64(),
                currency: currency.into(),
            }),
            payment_method: Some(payment_method),
            return_url: router_data
                .request
                .router_return_url
                .clone()
                .map(ExposeInterface::expose),
            address: Some(address),
            auth_type: auth_type.into(),
            enrolled_for_3ds: Some(router_data.request.enrolled_for_3ds),
            request_incremental_authorization: Some(
                router_data.request.request_incremental_authorization,
            ),
            browser_info,
            session_token: None,
            order_tax_amount: router_data
                .request
                .order_tax_amount
                .map(|order_tax_amount| order_tax_amount.get_amount_as_i64()),
            customer: Some(payments_grpc::Customer {
                first_name: None,
                last_name: None,
                salutation: None,
                name: router_data
                    .request
                    .customer_name
                    .clone()
                    .map(|customer_name| customer_name.peek().to_owned()),
                email: router_data
                    .request
                    .email
                    .clone()
                    .map(|e| e.expose().expose().into()),
                id: router_data
                    .request
                    .customer_id
                    .as_ref()
                    .map(|id| id.get_string_repr().to_string()),
                connector_customer_id: router_data.connector_customer.clone(),
                phone_number: None,
                phone_country_code: None,
                customer_document_details: to_grpc_customer_document_details(router_data),
                date_of_birth: router_data
                    .customer_date_of_birth
                    .as_ref()
                    .map(format_date_of_birth)
                    .transpose()?,
            }),
            capture_method: capture_method.map(|capture_method| capture_method.into()),
            webhook_url: router_data
                .request
                .webhook_url
                .clone()
                .map(ExposeInterface::expose),
            complete_authorize_url: router_data
                .request
                .complete_authorize_url
                .clone()
                .map(ExposeInterface::expose),
            setup_future_usage: setup_future_usage.map(|s| s.into()),
            off_session: router_data.request.off_session,
            is_stored_credential: router_data.request.is_stored_credential,
            customer_acceptance,
            order_category: router_data.request.order_category.clone(),
            payment_experience: None,
            authentication_data,
            request_extended_authorization: router_data
                .request
                .request_extended_authorization
                .map(|request_extended_authorization| request_extended_authorization.is_true()),
            merchant_order_id: router_data.request.merchant_order_reference_id.clone(),
            shipping_cost: router_data
                .request
                .shipping_cost
                .map(|shipping_cost| shipping_cost.get_amount_as_i64()),
            merchant_transaction_id: Some(router_data.connector_request_reference_id.clone()),
            metadata,
            test_mode: router_data.test_mode,
            state,
            description: router_data.description.clone(),
            setup_mandate_details: router_data
                .request
                .setup_mandate_details
                .as_ref()
                .map(payments_grpc::SetupMandateDetails::foreign_try_from)
                .transpose()?,
            statement_descriptor_name: router_data
                .request
                .billing_descriptor
                .as_ref()
                .and_then(|descriptor| descriptor.statement_descriptor.clone()),
            statement_descriptor_suffix: router_data
                .request
                .billing_descriptor
                .as_ref()
                .and_then(|descriptor| descriptor.statement_descriptor_suffix.clone()),
            order_details,
            connector_feature_data: None,
            enable_partial_authorization: router_data
                .request
                .enable_partial_authorization
                .map(|e| e.is_true()),
            billing_descriptor: router_data
                .request
                .billing_descriptor
                .as_ref()
                .map(payments_grpc::BillingDescriptor::foreign_from),
            payment_channel: router_data
                .request
                .payment_channel
                .as_ref()
                .map(payments_grpc::PaymentChannel::foreign_try_from)
                .transpose()?
                .map(|payment_channel| payment_channel.into()),
            locale: router_data.request.locale.clone(),
            tokenization_strategy: router_data
                .request
                .tokenization
                .map(payments_grpc::Tokenization::foreign_from)
                .map(Into::into),
            threeds_completion_indicator: None,
            redirection_response: None,
            continue_redirection_url: None,
            connector_order_id: None,
            l2_l3_data,
            merchant_request_id: None,
            partner_merchant_identifier_details: None,
            currency_conversion_data,
            is_account_funding_transaction: router_data.request.is_account_funded_transaction,
            sender_details: router_data
                .request
                .sender_details
                .as_ref()
                .map(payments_grpc::SenderDetails::foreign_try_from)
                .transpose()?,
            recipient_details: router_data
                .request
                .recipient_details
                .as_ref()
                .map(payments_grpc::RecipientDetails::foreign_try_from)
                .transpose()?,
            purpose_of_payment: router_data
                .request
                .connector_intent_metadata
                .as_ref()
                .and_then(|metadata| {
                    common_enums::connector_enums::Connector::from_str(
                        router_data.connector.as_str(),
                    )
                    .ok()
                    .and_then(|connector| connector_purpose_of_payment(metadata, connector))
                }),
            additional_connector_details: router_data
                .request
                .connector_intent_metadata
                .as_ref()
                .map(payments_grpc::AdditionalConnectorDetails::foreign_from),
            business_country: router_data.request.business_country.map(|c| c.to_string()),
            enable_avs_check: router_data.request.enable_avs_check,
            enable_account_name_verification: router_data.request.enable_account_name_verification,
            integrity_specifications: Some(payments_grpc::IntegritySpecifications {
                allow_amount_mismatch: router_data.accept_amount_mismatch.map(|accept| *accept),
            }),
            payment_expiry: None,
            client_platform: get_grpc_client_platform(router_data.header_payload.as_ref()),
        })
    }
}

impl
    transformers::ForeignTryFrom<
        &RouterData<ExternalVaultProxy, ExternalVaultProxyPaymentsData, PaymentsResponseData>,
    > for payments_grpc::PaymentServiceAuthorizeRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        router_data: &RouterData<
            ExternalVaultProxy,
            ExternalVaultProxyPaymentsData,
            PaymentsResponseData,
        >,
    ) -> Result<Self, Self::Error> {
        let currency = payments_grpc::Currency::foreign_try_from(router_data.request.currency)?;

        let payment_method = Some(
            unified_connector_service::build_unified_connector_service_payment_method_for_external_proxy(
                router_data.request.payment_method_data.clone(),
                router_data.request.payment_method_type,
            )?
        );

        let address = payments_grpc::PaymentAddress::foreign_try_from(router_data.address.clone())?;

        let auth_type = payments_grpc::AuthenticationType::foreign_try_from(router_data.auth_type)?;

        let browser_info = router_data
            .request
            .browser_info
            .clone()
            .map(payments_grpc::BrowserInformation::foreign_try_from)
            .transpose()?;

        let capture_method = router_data
            .request
            .capture_method
            .map(payments_grpc::CaptureMethod::foreign_try_from)
            .transpose()?;

        let authentication_data = router_data
            .request
            .authentication_data
            .clone()
            .map(payments_grpc::AuthenticationData::foreign_try_from)
            .transpose()?;

        let setup_future_usage = router_data
            .request
            .setup_future_usage
            .map(payments_grpc::FutureUsage::foreign_try_from)
            .transpose()?;

        let customer_acceptance = router_data
            .request
            .customer_acceptance
            .clone()
            .map(payments_grpc::CustomerAcceptance::foreign_try_from)
            .transpose()?;

        Ok(Self {
            merchant_details: None,
            risk_assessment_data: None,
            is_account_funding_transaction: None,
            sender_details: None,
            recipient_details: None,
            business_country: None,
            split_settlement: None,
            split_payments: router_data
                .request
                .split_payments
                .as_ref()
                .map(payments_grpc::SplitPaymentsDetails::foreign_from),
            domain_data: None,
            mit_category: None,
            surcharge_amount: None,
            amount: Some(payments_grpc::Money {
                minor_amount: router_data.request.minor_amount.get_amount_as_i64(),
                currency: currency.into(),
            }),
            billing_descriptor: None,
            payment_method,
            return_url: router_data
                .request
                .router_return_url
                .clone()
                .map(ExposeInterface::expose),
            address: Some(address),
            auth_type: auth_type.into(),
            enrolled_for_3ds: Some(router_data.request.enrolled_for_3ds),
            request_incremental_authorization: Some(
                router_data.request.request_incremental_authorization,
            ),
            customer: Some(payments_grpc::Customer {
                first_name: None,
                last_name: None,
                salutation: None,
                name: router_data
                    .request
                    .customer_name
                    .clone()
                    .map(|customer_name| customer_name.peek().to_owned()),
                email: router_data
                    .request
                    .email
                    .clone()
                    .map(|e| e.expose().expose().into()),
                id: router_data
                    .request
                    .customer_id
                    .as_ref()
                    .map(|id| id.get_string_repr().to_string()),
                connector_customer_id: router_data.connector_customer.clone(),
                phone_number: None,
                phone_country_code: None,
                customer_document_details: to_grpc_customer_document_details(router_data),
                date_of_birth: router_data
                    .customer_date_of_birth
                    .as_ref()
                    .map(format_date_of_birth)
                    .transpose()?,
            }),
            browser_info,
            locale: None,
            session_token: None,
            order_tax_amount: router_data
                .request
                .order_tax_amount
                .map(|order_tax_amount| order_tax_amount.get_amount_as_i64()),
            capture_method: capture_method.map(|capture_method| capture_method.into()),
            webhook_url: router_data
                .request
                .webhook_url
                .clone()
                .map(ExposeInterface::expose),
            complete_authorize_url: router_data
                .request
                .complete_authorize_url
                .clone()
                .map(ExposeInterface::expose),
            setup_future_usage: setup_future_usage.map(|s| s.into()),
            off_session: router_data.request.off_session,
            is_stored_credential: None,
            customer_acceptance,
            order_category: router_data.request.order_category.clone(),
            payment_experience: None,
            authentication_data,
            request_extended_authorization: router_data
                .request
                .request_extended_authorization
                .map(|request_extended_authorization| request_extended_authorization.is_true()),
            merchant_order_id: router_data
                .request
                .merchant_order_reference_id
                .as_ref()
                .map(|merchant_order_reference_id| {
                    merchant_order_reference_id.get_string_repr().to_string()
                }),
            shipping_cost: router_data
                .request
                .shipping_cost
                .map(|shipping_cost| shipping_cost.get_amount_as_i64()),
            merchant_transaction_id: Some(router_data.connector_request_reference_id.clone()),
            metadata: router_data
                .request
                .metadata
                .as_ref()
                .map(serde_json::to_string)
                .transpose()
                .change_context(UnifiedConnectorServiceError::RequestEncodingFailed)?
                .map(|s| s.into()),
            test_mode: router_data.test_mode,
            state: router_data
                .access_token
                .as_ref()
                .map(ConnectorState::foreign_from),
            description: router_data.description.clone(),
            setup_mandate_details: router_data
                .request
                .setup_mandate_details
                .as_ref()
                .map(payments_grpc::SetupMandateDetails::foreign_try_from)
                .transpose()?,
            statement_descriptor_name: router_data.request.statement_descriptor.clone(),
            statement_descriptor_suffix: router_data.request.statement_descriptor_suffix.clone(),
            order_details: vec![],
            connector_feature_data: None,
            enable_partial_authorization: None,
            payment_channel: None,
            tokenization_strategy: None,
            threeds_completion_indicator: None,
            redirection_response: None,
            continue_redirection_url: None,
            connector_order_id: None,
            l2_l3_data: build_ucs_l2_l3_data(router_data.l2_l3_data.as_deref()),
            merchant_request_id: None,
            partner_merchant_identifier_details: None,
            // TODO: Populate currency_conversion_data when Dynamic Currency Conversion (DCC) is implemented
            currency_conversion_data: None,
            purpose_of_payment: None,
            additional_connector_details: router_data
                .request
                .connector_intent_metadata
                .as_ref()
                .map(payments_grpc::AdditionalConnectorDetails::foreign_from),
            enable_avs_check: None,
            enable_account_name_verification: None,
            integrity_specifications: Some(payments_grpc::IntegritySpecifications {
                allow_amount_mismatch: router_data.accept_amount_mismatch.map(|accept| *accept),
            }),
            payment_expiry: None,
            client_platform: get_grpc_client_platform(router_data.header_payload.as_ref()),
        })
    }
}

impl
    transformers::ForeignTryFrom<
        &RouterData<SetupMandate, SetupMandateRequestData, PaymentsResponseData>,
    > for payments_grpc::PaymentServiceSetupRecurringRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        router_data: &RouterData<SetupMandate, SetupMandateRequestData, PaymentsResponseData>,
    ) -> Result<Self, Self::Error> {
        let currency = payments_grpc::Currency::foreign_try_from(router_data.request.currency)?;
        let payment_method =
            unified_connector_service::build_unified_connector_service_payment_method(
                router_data.request.payment_method_data.clone(),
                router_data.request.payment_method_type,
                router_data.payment_method_token.as_ref(),
                router_data.connector_meta_data.as_ref(),
            )?;

        let address = payments_grpc::PaymentAddress::foreign_try_from(router_data.address.clone())?;

        let auth_type = payments_grpc::AuthenticationType::foreign_try_from(router_data.auth_type)?;
        let browser_info = router_data
            .request
            .browser_info
            .clone()
            .map(payments_grpc::BrowserInformation::foreign_try_from)
            .transpose()?;
        let setup_future_usage = router_data
            .request
            .setup_future_usage
            .map(payments_grpc::FutureUsage::foreign_try_from)
            .transpose()?;

        // If this is the deprecated mandate_id flow, take customer_acceptance
        // from setup_mandate_details. Otherwise, take it from request.customer_acceptance.
        let customer_acceptance = match router_data.request.get_setup_mandate_details() {
            Some(mandate_data) => mandate_data
                .customer_acceptance
                .clone()
                .map(payments_grpc::CustomerAcceptance::foreign_try_from)
                .transpose(),
            None => router_data
                .request
                .customer_acceptance
                .clone()
                .map(payments_grpc::CustomerAcceptance::foreign_try_from)
                .transpose(),
        }?;

        let state = router_data
            .access_token
            .as_ref()
            .map(ConnectorState::foreign_from);

        let capture_method = router_data
            .request
            .capture_method
            .map(payments_grpc::CaptureMethod::foreign_try_from)
            .transpose()?;

        Ok(Self {
            // Stripe's setup_intents needs this for on_behalf_of on a destination charge,
            // and echoes the charge details back as mandate_reference.mandate_metadata.
            split_payments: router_data
                .request
                .split_payments
                .as_ref()
                .map(payments_grpc::SplitPaymentsDetails::foreign_from),
            test_mode: router_data.test_mode,
            capture_method: capture_method.map(|capture_method| capture_method.into()),
            mit_category: router_data
                .request
                .mit_category
                .map(payments_grpc::MitCategory::foreign_from)
                .map(i32::from),
            merchant_recurring_payment_id: router_data.connector_request_reference_id.clone(),
            amount: Some(payments_grpc::Money {
                minor_amount: router_data.request.minor_amount.get_amount_as_i64(),
                currency: currency.into(),
            }),
            payment_method: Some(payment_method),
            customer: Some(payments_grpc::Customer {
                first_name: None,
                last_name: None,
                salutation: None,
                name: router_data
                    .request
                    .customer_name
                    .clone()
                    .map(|customer_name| customer_name.peek().to_owned()),
                email: router_data
                    .request
                    .email
                    .clone()
                    .map(|e| e.expose().expose().into()),
                id: router_data
                    .request
                    .customer_id
                    .as_ref()
                    .map(|id| id.get_string_repr().to_string()),
                connector_customer_id: router_data.connector_customer.clone(),
                phone_number: None,
                phone_country_code: None,
                customer_document_details: to_grpc_customer_document_details(router_data),
                date_of_birth: router_data
                    .customer_date_of_birth
                    .as_ref()
                    .map(format_date_of_birth)
                    .transpose()?,
            }),
            address: Some(address),
            auth_type: auth_type.into(),
            enrolled_for_3ds: false,
            authentication_data: router_data
                .request
                .authentication_data
                .clone()
                .map(payments_grpc::AuthenticationData::foreign_try_from)
                .transpose()?,
            metadata: router_data
                .request
                .metadata
                .as_ref()
                .map(serde_json::to_string)
                .transpose()
                .change_context(UnifiedConnectorServiceError::RequestEncodingFailed)?
                .map(|s| s.into()),
            return_url: router_data
                .request
                .router_return_url
                .clone()
                .map(ExposeInterface::expose),
            webhook_url: router_data
                .request
                .webhook_url
                .clone()
                .map(ExposeInterface::expose),
            complete_authorize_url: router_data
                .request
                .complete_authorize_url
                .clone()
                .map(ExposeInterface::expose),
            session_token: router_data.session_token.clone(),
            order_tax_amount: None,
            order_category: router_data
                .request
                .connector_intent_metadata
                .as_ref()
                .and_then(|cm| cm.noon.as_ref())
                .and_then(|noon| noon.order_category.clone()),
            merchant_order_id: None,
            shipping_cost: router_data
                .request
                .shipping_cost
                .map(|cost| cost.get_amount_as_i64()),
            setup_future_usage: setup_future_usage.map(|s| s.into()),
            off_session: router_data.request.off_session,
            is_stored_credential: router_data.request.is_stored_credential,
            request_incremental_authorization: router_data
                .request
                .request_incremental_authorization,
            request_extended_authorization: None,
            customer_acceptance,
            browser_info,
            payment_experience: None,
            state,
            order_id: router_data.request.order_id.clone(),
            connector_feature_data: None,
            enable_partial_authorization: router_data
                .request
                .enable_partial_authorization
                .map(|e| e.is_true()),
            billing_descriptor: router_data
                .request
                .billing_descriptor
                .as_ref()
                .map(payments_grpc::BillingDescriptor::foreign_from),
            payment_channel: router_data
                .request
                .payment_channel
                .as_ref()
                .map(payments_grpc::PaymentChannel::foreign_try_from)
                .transpose()?
                .map(|payment_channel| payment_channel.into()),
            locale: None,
            connector_testing_data: router_data
                .request
                .connector_testing_data
                .as_ref()
                .map(|data| Secret::new(data.peek().to_string())),
            l2_l3_data: build_ucs_l2_l3_data(router_data.l2_l3_data.as_deref()),
            setup_mandate_details: router_data
                .request
                .setup_mandate_details
                .as_ref()
                .map(payments_grpc::SetupMandateDetails::foreign_try_from)
                .transpose()?,
            partner_merchant_identifier_details: router_data
                .request
                .partner_merchant_identifier_details
                .as_ref()
                .map(|details| payments_grpc::PartnerMerchantIdentifierDetails {
                    partner_details: details.partner_details.as_ref().map(|p| {
                        payments_grpc::PartnerApplicationDetails {
                            name: p.name.clone(),
                            version: p.version.clone(),
                            integrator: p.integrator.clone(),
                        }
                    }),
                    merchant_details: details.merchant_details.as_ref().map(|m| {
                        payments_grpc::MerchantApplicationDetails {
                            name: m.name.clone(),
                            version: m.version.clone(),
                        }
                    }),
                }),
            is_account_funding_transaction: router_data.request.is_account_funded_transaction,
            sender_details: router_data
                .request
                .sender_details
                .as_ref()
                .map(payments_grpc::SenderDetails::foreign_try_from)
                .transpose()?,
            recipient_details: router_data
                .request
                .recipient_details
                .as_ref()
                .map(payments_grpc::RecipientDetails::foreign_try_from)
                .transpose()?,
            purpose_of_payment: router_data
                .request
                .connector_intent_metadata
                .as_ref()
                .and_then(|metadata| {
                    common_enums::connector_enums::Connector::from_str(
                        router_data.connector.as_str(),
                    )
                    .ok()
                    .and_then(|connector| connector_purpose_of_payment(metadata, connector))
                }),
            additional_connector_details: router_data
                .request
                .connector_intent_metadata
                .as_ref()
                .map(payments_grpc::AdditionalConnectorDetails::foreign_from),
            enable_account_name_verification: router_data.request.enable_account_name_verification,
            client_platform: get_grpc_client_platform(router_data.header_payload.as_ref()),
            enable_avs_check: router_data.request.enable_avs_check,
        })
    }
}

fn build_original_payment_authorized_amount(
    recurring_data: Option<&hyperswitch_domain_models::router_data::RecurringMandatePaymentData>,
) -> Result<Option<payments_grpc::Money>, error_stack::Report<UnifiedConnectorServiceError>> {
    recurring_data
        .and_then(|data| {
            data.original_payment_authorized_amount
                .zip(data.original_payment_authorized_currency)
        })
        .map(|(minor_amount, currency)| {
            Ok(payments_grpc::Money {
                minor_amount,
                currency: <payments_grpc::Currency as transformers::ForeignTryFrom<
                    common_enums::Currency,
                >>::foreign_try_from(currency)?
                .into(),
            })
        })
        .transpose()
}

/// An MIT against a card held in an external vault. `PaymentServiceAuthorizeRequest` carries no
/// mandate reference, so it would drop the network transaction ID; the recurring charge request is
/// the MIT shape.
impl
    transformers::ForeignTryFrom<
        &RouterData<ExternalVaultProxy, ExternalVaultProxyPaymentsData, PaymentsResponseData>,
    > for payments_grpc::RecurringPaymentServiceChargeRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        router_data: &RouterData<
            ExternalVaultProxy,
            ExternalVaultProxyPaymentsData,
            PaymentsResponseData,
        >,
    ) -> Result<Self, Self::Error> {
        let currency = payments_grpc::Currency::foreign_try_from(router_data.request.currency)?;
        let browser_info = router_data
            .request
            .browser_info
            .clone()
            .map(payments_grpc::BrowserInformation::foreign_try_from)
            .transpose()?;
        let capture_method = router_data
            .request
            .capture_method
            .map(payments_grpc::CaptureMethod::foreign_try_from)
            .transpose()?;
        let payment_method_type = router_data
            .request
            .payment_method_type
            .map(payments_grpc::PaymentMethodType::foreign_try_from)
            .transpose()?
            .map(|payment_method_type| payment_method_type.into());
        let address = payments_grpc::PaymentAddress::foreign_try_from(router_data.address.clone())?;
        let state = router_data
            .access_token
            .as_ref()
            .map(ConnectorState::foreign_from);
        let auth_type = payments_grpc::AuthenticationType::foreign_try_from(router_data.auth_type)
            .attach_printable("Failed to convert authentication type")?;
        let authentication_data = router_data
            .request
            .authentication_data
            .clone()
            .map(payments_grpc::AuthenticationData::foreign_try_from)
            .transpose()?;
        let additional_payment_data = router_data
            .request
            .additional_payment_method_data
            .clone()
            .map(payments_grpc::AdditionalPaymentData::foreign_from);

        // The MIT shape: the vault alias with no CVC, which UCS routes to the vault-token
        // holder so the alias is substituted at the proxy. The network transaction ID rides on
        // `connector_recurring_payment_id` below, not on the payment method.
        let payment_method = Some(
            unified_connector_service::build_unified_connector_service_payment_method_for_external_proxy_mit(
                router_data.request.payment_method_data.clone(),
                router_data.request.payment_method_type,
            )?,
        );

        // The whole point of this request: carry the network transaction ID that authorizes the
        // MIT. Only a network mandate reference is meaningful for a vault alias — there is no
        // connector mandate, because the card was never stored at the connector.
        let connector_recurring_payment_id = match &router_data.request.mandate_id {
            Some(mandate_ids) => match &mandate_ids.mandate_reference_id {
                Some(mandates::MandateReferenceId::NetworkMandateId(network_mandate_id)) => {
                    Some(payments_grpc::MandateReference {
                        mandate_id_type: Some(
                            payments_grpc::mandate_reference::MandateIdType::NetworkMandateId(
                                payments_grpc::NetworkMandateId {
                                    network_transaction_id: network_mandate_id
                                        .network_transaction_id
                                        .clone(),
                                    transaction_link_id: network_mandate_id
                                        .transaction_link_id
                                        .clone(),
                                },
                            ),
                        ),
                    })
                }
                Some(mandates::MandateReferenceId::ConnectorMandateId(_))
                | Some(mandates::MandateReferenceId::NetworkTokenWithNTI(_))
                | Some(mandates::MandateReferenceId::CardWithLimitedData(_))
                | None => None,
            },
            None => None,
        };

        Ok(Self {
            merchant_charge_id: Some(router_data.connector_request_reference_id.clone()),
            connector_recurring_payment_id,
            payment_method,
            amount: Some(payments_grpc::Money {
                minor_amount: router_data.request.minor_amount.get_amount_as_i64(),
                currency: currency.into(),
            }),
            original_payment_authorized_amount: None,
            merchant_order_id: router_data
                .request
                .merchant_order_reference_id
                .as_ref()
                .map(|reference_id| reference_id.get_string_repr().to_owned()),
            metadata: router_data
                .request
                .metadata
                .as_ref()
                .map(serde_json::to_string)
                .transpose()
                .change_context(UnifiedConnectorServiceError::RequestEncodingFailed)?
                .map(|metadata| metadata.into()),
            webhook_url: router_data
                .request
                .webhook_url
                .clone()
                .map(ExposeInterface::expose),
            capture_method: capture_method.map(|capture_method| capture_method.into()),
            email: router_data
                .request
                .email
                .clone()
                .map(|email| email.expose().expose().into()),
            browser_info,
            test_mode: router_data.test_mode,
            payment_method_type,
            state,
            return_url: router_data
                .request
                .router_return_url
                .clone()
                .map(ExposeInterface::expose),
            description: router_data.description.clone(),
            connector_customer_id: router_data.connector_customer.clone(),
            address: Some(address),
            off_session: router_data.request.off_session,
            shipping_cost: router_data
                .request
                .shipping_cost
                .map(|shipping_cost| shipping_cost.get_amount_as_i64()),
            authentication_data,
            connector_testing_data: router_data
                .request
                .connector_testing_data
                .as_ref()
                .map(|data| Secret::new(data.peek().to_string())),
            merchant_account_id: router_data
                .request
                .merchant_account_id
                .as_ref()
                .map(|merchant_account_id| Secret::new(merchant_account_id.clone().expose())),
            merchant_configured_currency: router_data
                .request
                .merchant_config_currency
                .map(payments_grpc::Currency::foreign_try_from)
                .transpose()?
                .map(|currency| currency.into()),
            customer_document_details: to_grpc_customer_document_details(router_data),
            customer: Some(payments_grpc::Customer {
                first_name: None,
                last_name: None,
                salutation: None,
                name: router_data
                    .request
                    .customer_name
                    .clone()
                    .map(|customer_name| customer_name.peek().to_owned()),
                email: router_data
                    .request
                    .email
                    .clone()
                    .map(|email| email.expose().expose().into()),
                id: router_data
                    .customer_id
                    .as_ref()
                    .map(|id| id.get_string_repr().to_string()),
                connector_customer_id: router_data.connector_customer.clone(),
                phone_number: None,
                phone_country_code: None,
                customer_document_details: to_grpc_customer_document_details(router_data),
                date_of_birth: router_data
                    .customer_date_of_birth
                    .as_ref()
                    .map(format_date_of_birth)
                    .transpose()?,
            }),
            additional_payment_data,
            auth_type: Some(auth_type.into()),
            complete_authorize_url: router_data
                .request
                .complete_authorize_url
                .clone()
                .map(ExposeInterface::expose),
            split_payments: router_data
                .request
                .split_payments
                .as_ref()
                .map(payments_grpc::SplitPaymentsDetails::foreign_from),
            // Not carried on the external vault proxy request.
            split_settlement: None,
            enable_partial_authorization: None,
            billing_descriptor: None,
            mit_category: None,
            connector_feature_data: None,
            locale: None,
            l2_l3_data: None,
            partner_merchant_identifier_details: None,
            payment_channel: None,
            is_account_funding_transaction: None,
            sender_details: None,
            recipient_details: None,
            additional_connector_details: None,
            session_token: None,
            currency_conversion_data: None,
            purpose_of_payment: None,
            integrity_specifications: Some(payments_grpc::IntegritySpecifications {
                allow_amount_mismatch: router_data.accept_amount_mismatch.map(|accept| *accept),
            }),
        })
    }
}

// Processor-token expiry is carried internally in additional_mandate_details.
// Map it to UCS's existing AdditionalCardInfo fields to avoid duplicating expiry details. Explicit token expiry overrides stored card expiry.
fn merge_processor_token_expiry(
    additional_payment_data: &mut Option<payments_grpc::AdditionalPaymentData>,
    details: api_models::mandates::ProcessorPaymentTokenDetails,
) -> Result<(), error_stack::Report<UnifiedConnectorServiceError>> {
    if details.card_exp_month.is_some() || details.card_exp_year.is_some() {
        let payment_data = additional_payment_data.get_or_insert_with(Default::default);
        match payment_data
            .payment_method_data
            .get_or_insert_with(|| AdditionalPaymentMethodData::Card(Default::default()))
        {
            AdditionalPaymentMethodData::Card(card) => {
                if let Some(month) = details.card_exp_month {
                    card.card_exp_month = Some(month);
                }
                if let Some(year) = details.card_exp_year {
                    card.card_exp_year = Some(year);
                }
                Ok(())
            }
            AdditionalPaymentMethodData::Wallet(_) => Err(
                UnifiedConnectorServiceError::RequestEncodingFailedWithReason(
                "Processor token card expiry cannot be combined with wallet additional payment data"
                    .to_string(),
                )
                .into(),
            ),
        }
    } else {
        Ok(())
    }
}

impl
    transformers::ForeignTryFrom<
        &RouterData<Authorize, PaymentsAuthorizeData, PaymentsResponseData>,
    > for payments_grpc::RecurringPaymentServiceChargeRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        router_data: &RouterData<Authorize, PaymentsAuthorizeData, PaymentsResponseData>,
    ) -> Result<Self, Self::Error> {
        let currency = payments_grpc::Currency::foreign_try_from(router_data.request.currency)?;
        let browser_info = router_data
            .request
            .browser_info
            .clone()
            .map(payments_grpc::BrowserInformation::foreign_try_from)
            .transpose()?;
        let capture_method = router_data
            .request
            .capture_method
            .map(payments_grpc::CaptureMethod::foreign_try_from)
            .transpose()?;

        // MIT/recurring charges do not resend the payment method, so the subtype of the saved
        // payment method comes from the stored mandate via `recurring_mandate_payment_data`.
        let payment_method_type = router_data
            .request
            .payment_method_type
            .or_else(|| {
                router_data
                    .recurring_mandate_payment_data
                    .as_ref()
                    .and_then(|data| data.payment_method_type)
            })
            .map(payments_grpc::PaymentMethodType::foreign_try_from)
            .transpose()?
            .map(|pm_type| pm_type.into());

        let address = payments_grpc::PaymentAddress::foreign_try_from(router_data.address.clone())?;
        let connector_recurring_payment_id = match &router_data.request.mandate_id {
            Some(mandate) => match &mandate.mandate_reference_id {
                Some(mandates::MandateReferenceId::ConnectorMandateId(connector_mandate_id)) => {
                    Some(payments_grpc::MandateReference {
                        mandate_id_type: Some(
                            payments_grpc::mandate_reference::MandateIdType::ConnectorMandateId(
                                payments_grpc::ConnectorMandateReferenceId::foreign_from(
                                    connector_mandate_id,
                                ),
                            ),
                        ),
                    })
                }
                Some(mandates::MandateReferenceId::NetworkMandateId(network_mandate_id)) => {
                    Some(payments_grpc::MandateReference {
                        mandate_id_type: Some(
                            payments_grpc::mandate_reference::MandateIdType::NetworkMandateId(
                                payments_grpc::NetworkMandateId {
                                    network_transaction_id: network_mandate_id
                                        .network_transaction_id
                                        .clone(),
                                    transaction_link_id: network_mandate_id
                                        .transaction_link_id
                                        .clone(),
                                },
                            ),
                        ),
                    })
                }
                Some(mandates::MandateReferenceId::NetworkTokenWithNTI(network_token_with_nti)) => {
                    Some(payments_grpc::MandateReference {
                        mandate_id_type: Some(
                            payments_grpc::mandate_reference::MandateIdType::NetworkTokenWithNti(
                                payments_grpc::NetworkTokenWithNti {
                                    network_transaction_id: network_token_with_nti
                                        .network_transaction_id
                                        .clone(),
                                    token_exp_month: network_token_with_nti
                                        .token_exp_month
                                        .clone()
                                        .map(|exp| exp.expose().into()),
                                    token_exp_year: network_token_with_nti
                                        .token_exp_year
                                        .clone()
                                        .map(|exp| exp.expose().into()),
                                    transaction_link_id: network_token_with_nti
                                        .transaction_link_id
                                        .clone(),
                                },
                            ),
                        ),
                    })
                }
                _ => {
                    return Err(UnifiedConnectorServiceError::MissingRequiredField {
                        field_name: "connector_mandate_id".into(),
                    }
                    .into())
                }
            },
            None => {
                return Err(UnifiedConnectorServiceError::MissingRequiredField {
                    field_name: "connector_mandate_id".into(),
                }
                .into())
            }
        };

        let state = router_data
            .access_token
            .as_ref()
            .map(ConnectorState::foreign_from);

        let payment_method_data = match router_data.request.payment_method_data.clone() {
            hyperswitch_domain_models::payment_method_data::PaymentMethodData::MandatePayment => {
                None
            }
            payment_method_data => Some(payment_method_data),
        };
        let payment_method = payment_method_data
            .map(|payment_method_data| {
                unified_connector_service::build_unified_connector_service_payment_method(
                    payment_method_data,
                    router_data.request.payment_method_type,
                    router_data.payment_method_token.as_ref(),
                    router_data.connector_meta_data.as_ref(),
                )
            })
            .transpose()?;

        let authentication_data = router_data
            .request
            .authentication_data
            .clone()
            .map(payments_grpc::AuthenticationData::foreign_try_from)
            .transpose()?;

        let mut additional_payment_data = router_data
            .request
            .additional_payment_method_data
            .clone()
            .map(|additional_payment_data| {
                payments_grpc::AdditionalPaymentData::foreign_from(additional_payment_data)
            });

        if let Some(mandates::MandateReferenceId::ConnectorMandateId(reference)) = router_data
            .request
            .mandate_id
            .as_ref()
            .and_then(|mandate| mandate.mandate_reference_id.as_ref())
        {
            if let Some(details) = reference.get_additional_mandate_details() {
                merge_processor_token_expiry(&mut additional_payment_data, details)?;
            }
        }

        let auth_type = payments_grpc::AuthenticationType::foreign_try_from(router_data.auth_type)
            .attach_printable("Failed to convert authentication type")?;

        let original_payment_authorized_amount = build_original_payment_authorized_amount(
            router_data.recurring_mandate_payment_data.as_ref(),
        )?;

        let currency_conversion_data = convert_currency_conversion_data(
            &router_data.connector,
            router_data.request.feature_metadata.as_ref(),
        )?;

        Ok(Self {
            split_settlement: None,
            split_payments: router_data
                .request
                .split_payments
                .as_ref()
                .map(payments_grpc::SplitPaymentsDetails::foreign_from),
            merchant_charge_id: Some(router_data.connector_request_reference_id.clone()),
            payment_method,
            connector_recurring_payment_id,
            amount: Some(payments_grpc::Money {
                minor_amount: router_data.request.minor_amount.get_amount_as_i64(),
                currency: currency.into(),
            }),
            original_payment_authorized_amount,
            merchant_order_id: router_data.request.merchant_order_reference_id.clone(),
            metadata: router_data
                .request
                .metadata
                .as_ref()
                .map(serde_json::to_string)
                .transpose()
                .change_context(UnifiedConnectorServiceError::RequestEncodingFailed)?
                .map(|s| s.into()),
            webhook_url: router_data
                .request
                .webhook_url
                .clone()
                .map(ExposeInterface::expose),
            capture_method: capture_method.map(|capture_method| capture_method.into()),
            email: router_data
                .request
                .email
                .clone()
                .map(|e| e.expose().expose().into()),
            browser_info,
            test_mode: router_data.test_mode,
            payment_method_type,
            state,
            return_url: router_data
                .request
                .router_return_url
                .clone()
                .map(ExposeInterface::expose),
            description: router_data.description.clone(),
            connector_customer_id: router_data.connector_customer.clone(),
            address: Some(address),
            off_session: router_data.request.off_session,
            enable_partial_authorization: router_data
                .request
                .enable_partial_authorization
                .map(|e| e.is_true()),
            billing_descriptor: router_data
                .request
                .billing_descriptor
                .as_ref()
                .map(payments_grpc::BillingDescriptor::foreign_from),
            mit_category: router_data
                .request
                .mit_category
                .map(|mit_category| payments_grpc::MitCategory::foreign_from(mit_category).into()),
            shipping_cost: router_data
                .request
                .shipping_cost
                .map(|shipping_cost| shipping_cost.get_amount_as_i64()),
            authentication_data,
            connector_feature_data: build_nuvei_session_token_feature_data(
                &router_data.connector,
                router_data.session_token.as_ref(),
            )?,
            locale: router_data.request.locale.clone(),
            connector_testing_data: router_data
                .request
                .connector_testing_data
                .as_ref()
                .map(|data| Secret::new(data.peek().to_string())),
            merchant_account_id: router_data
                .request
                .merchant_account_id
                .as_ref()
                .map(|merchant_account_id| Secret::new(merchant_account_id.clone().expose())),
            merchant_configured_currency: router_data
                .request
                .merchant_config_currency
                .map(payments_grpc::Currency::foreign_try_from)
                .transpose()?
                .map(|currency| currency.into()),
            l2_l3_data: build_ucs_l2_l3_data(router_data.l2_l3_data.as_deref()),
            customer_document_details: to_grpc_customer_document_details(router_data),
            customer: Some(payments_grpc::Customer {
                first_name: None,
                last_name: None,
                salutation: None,
                name: router_data
                    .request
                    .customer_name
                    .clone()
                    .map(|customer_name| customer_name.peek().to_owned()),
                email: router_data
                    .request
                    .email
                    .clone()
                    .map(|e| e.expose().expose().into()),
                id: router_data
                    .customer_id
                    .as_ref()
                    .map(|id| id.get_string_repr().to_string()),
                connector_customer_id: router_data.connector_customer.clone(),
                phone_number: None,
                phone_country_code: None,
                customer_document_details: to_grpc_customer_document_details(router_data),
                date_of_birth: router_data
                    .customer_date_of_birth
                    .as_ref()
                    .map(format_date_of_birth)
                    .transpose()?,
            }),
            additional_payment_data,
            partner_merchant_identifier_details: router_data
                .request
                .partner_merchant_identifier_details
                .as_ref()
                .map(|details| payments_grpc::PartnerMerchantIdentifierDetails {
                    partner_details: details.partner_details.as_ref().map(|p| {
                        payments_grpc::PartnerApplicationDetails {
                            name: p.name.clone(),
                            version: p.version.clone(),
                            integrator: p.integrator.clone(),
                        }
                    }),
                    merchant_details: details.merchant_details.as_ref().map(|m| {
                        payments_grpc::MerchantApplicationDetails {
                            name: m.name.clone(),
                            version: m.version.clone(),
                        }
                    }),
                }),
            auth_type: Some(auth_type.into()),
            // Provide the HS complete-authorize URL so a wallet MIT that needs buyer
            // re-approval returns to HS (→ CompleteAuthorize) rather than the merchant URL.
            complete_authorize_url: router_data
                .request
                .complete_authorize_url
                .clone()
                .map(ExposeInterface::expose),
            payment_channel: router_data
                .request
                .payment_channel
                .as_ref()
                .map(payments_grpc::PaymentChannel::foreign_try_from)
                .transpose()?
                .map(|payment_channel| payment_channel.into()),
            is_account_funding_transaction: router_data.request.is_account_funded_transaction,
            sender_details: router_data
                .request
                .sender_details
                .as_ref()
                .map(payments_grpc::SenderDetails::foreign_try_from)
                .transpose()?,
            recipient_details: router_data
                .request
                .recipient_details
                .as_ref()
                .map(payments_grpc::RecipientDetails::foreign_try_from)
                .transpose()?,
            purpose_of_payment: router_data
                .request
                .connector_intent_metadata
                .as_ref()
                .and_then(|metadata| {
                    common_enums::connector_enums::Connector::from_str(
                        router_data.connector.as_str(),
                    )
                    .ok()
                    .and_then(|connector| connector_purpose_of_payment(metadata, connector))
                }),
            additional_connector_details: router_data
                .request
                .connector_intent_metadata
                .as_ref()
                .map(payments_grpc::AdditionalConnectorDetails::foreign_from),
            session_token: None,
            currency_conversion_data,
            integrity_specifications: Some(payments_grpc::IntegritySpecifications {
                allow_amount_mismatch: router_data.accept_amount_mismatch.map(|accept| *accept),
            }),
        })
    }
}

impl transformers::ForeignTryFrom<&RouterData<Session, PaymentsSessionData, PaymentsResponseData>>
    for payments_grpc::MerchantAuthenticationServiceCreateClientAuthenticationTokenRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        router_data: &RouterData<Session, PaymentsSessionData, PaymentsResponseData>,
    ) -> Result<Self, Self::Error> {
        let currency = payments_grpc::Currency::foreign_try_from(router_data.request.currency)?;

        let country = router_data
            .request
            .country
            .as_ref()
            .and_then(|c| payments_grpc::CountryAlpha2::from_str_name(&c.to_string()))
            .map(|country| country.into());

        let payment_sdk_session_context = payments_grpc::PaymentClientAuthenticationContext {
            amount: Some(payments_grpc::Money {
                minor_amount: router_data.request.minor_amount.get_amount_as_i64(),
                currency: currency.into(),
            }),
            order_tax_amount: router_data
                .request
                .order_tax_amount
                .map(|order_tax_amount| order_tax_amount.get_amount_as_i64()),
            shipping_cost: router_data
                .request
                .shipping_cost
                .map(|shipping_cost| shipping_cost.get_amount_as_i64()),
            payment_method_type: router_data
                .payment_method_type
                .map(payments_grpc::PaymentMethodType::foreign_try_from)
                .transpose()?
                .map(|payment_method_type| payment_method_type.into()),
            country_alpha2_code: country,
            customer: Some(payments_grpc::Customer {
                first_name: None,
                last_name: None,
                salutation: None,
                name: router_data
                    .request
                    .customer_name
                    .clone()
                    .map(|customer_name| customer_name.peek().to_owned()),
                email: router_data
                    .request
                    .email
                    .clone()
                    .map(|e| e.expose().expose().into()),
                id: router_data
                    .customer_id
                    .as_ref()
                    .map(|id| id.get_string_repr().to_string()),
                connector_customer_id: router_data.connector_customer.clone(),
                phone_number: None,
                phone_country_code: None,
                customer_document_details: to_grpc_customer_document_details(router_data),
                date_of_birth: router_data
                    .customer_date_of_birth
                    .as_ref()
                    .map(format_date_of_birth)
                    .transpose()?,
            }),
            return_url: None,
            metadata: None,
        };

        Ok(Self {
            merchant_client_session_id: router_data.connector_request_reference_id.clone(),
            connector_feature_data: None,
            test_mode: router_data.test_mode,
            domain_context: Some(
                payments_grpc::merchant_authentication_service_create_client_authentication_token_request::DomainContext::Payment(payment_sdk_session_context),
            ),
            permissions: None,
        })
    }
}

impl
    transformers::ForeignTryFrom<
        &RouterData<
            IncrementalAuthorization,
            PaymentsIncrementalAuthorizationData,
            PaymentsResponseData,
        >,
    > for payments_grpc::PaymentServiceIncrementalAuthorizationRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        router_data: &RouterData<
            IncrementalAuthorization,
            PaymentsIncrementalAuthorizationData,
            PaymentsResponseData,
        >,
    ) -> Result<Self, Self::Error> {
        let currency = payments_grpc::Currency::foreign_try_from(router_data.request.currency)?;

        let state = router_data
            .access_token
            .as_ref()
            .map(ConnectorState::foreign_from);

        let payment_method = router_data
            .request
            .payment_method_data
            .clone()
            .map(|payment_method_data| {
                unified_connector_service::build_unified_connector_service_payment_method(
                    payment_method_data,
                    router_data.payment_method_type,
                    router_data.payment_method_token.as_ref(),
                    router_data.connector_meta_data.as_ref(),
                )
            })
            .transpose()?;

        Ok(Self {
            test_mode: router_data.test_mode,
            amount: Some(payments_grpc::Money {
                minor_amount: router_data.request.total_amount,
                currency: currency.into(),
            }),
            connector_transaction_id: router_data.request.connector_transaction_id.clone(),
            merchant_authorization_id: Some(router_data.connector_request_reference_id.clone()),
            additional_amount: Some(payments_grpc::Money {
                minor_amount: router_data.request.additional_amount,
                currency: currency.into(),
            }),
            network_transaction_id: None,
            reason: router_data.request.reason.clone(),
            connector_feature_data: router_data
                .request
                .connector_meta
                .as_ref()
                .map(serde_json::to_string)
                .transpose()
                .change_context(UnifiedConnectorServiceError::RequestEncodingFailed)?
                .map(|s| s.into()),
            state,
            payment_method,
        })
    }
}

impl
    transformers::ForeignTryFrom<(
        payments_grpc::PaymentMethodAuthenticationServicePreAuthenticateResponse,
        AttemptStatus,
    )> for Result<(PaymentsResponseData, AttemptStatus), ErrorResponse>
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;
    fn foreign_try_from(
        (response, prev_status): (
            payments_grpc::PaymentMethodAuthenticationServicePreAuthenticateResponse,
            AttemptStatus,
        ),
    ) -> Result<Self, Self::Error> {
        let connector_transaction_id = response
            .connector_transaction_id
            .as_ref()
            .map(|id| router_request_types::ResponseId::ConnectorTransactionId(id.clone()))
            .unwrap_or(router_request_types::ResponseId::NoResponseId);

        let redirection_data = response
            .redirection_data
            .clone()
            .map(RedirectForm::foreign_try_from)
            .transpose()?;

        let status_code = convert_connector_service_status_code(response.status_code)?;

        let response = if let Some(error_info) = response.error.as_ref() {
            let attempt_status = match response.status() {
                payments_grpc::PaymentStatus::Unspecified => None,
                _ => Some(AttemptStatus::foreign_try_from((
                    response.status(),
                    prev_status,
                ))?),
            };

            Err(ErrorResponse {
                code: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.code.clone())
                    .ok_or(
                        error_stack::Report::new(
                            UnifiedConnectorServiceError::ResponseDeserializationFailed,
                        )
                        .attach_printable("Missing error code in UCS response ErrorInfo"),
                    )?,
                message: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.message.clone())
                    .ok_or(
                        error_stack::Report::new(
                            UnifiedConnectorServiceError::ResponseDeserializationFailed,
                        )
                        .attach_printable("Missing error message in UCS response ErrorInfo"),
                    )?,
                reason: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.reason.clone()),
                status_code,
                attempt_status,
                connector_transaction_id: connector_transaction_id.get_optional_response_id(),
                connector_response_reference_id: response.merchant_order_id.clone(),
                network_decline_code: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.decline_code.clone())
                }),
                network_advice_code: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.advice_code.clone())
                }),
                network_error_message: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.error_message.clone())
                }),
                connector_metadata: None,
            })
        } else {
            let status = AttemptStatus::foreign_try_from((response.status(), prev_status))?;

            let authentication_data = response.authentication_data.and_then(|auth_data| {
                router_request_types::UcsAuthenticationData::foreign_try_from(auth_data)
                    .ok()
                    .map(Box::new)
            });

            Ok((
                PaymentsResponseData::TransactionResponse {
                    resource_id: connector_transaction_id,
                    redirection_data: Box::new(redirection_data),
                    mandate_reference: Box::new(None),
                    connector_metadata: response.connector_feature_data.clone().and_then(
                        |secret| {
                            let exposed = secret.expose();
                            serde_json::from_str(&exposed)
                                .map_err(|e| {
                                    tracing::warn!(
                                        serialization_error = ?e,
                                        metadata = ?response.connector_feature_data,
                                        "Failed to parse connector_metadata as JSON value"
                                    );
                                    e
                                })
                                .ok()
                        },
                    ),
                    network_txn_id: response.network_transaction_id.clone(),
                    network_txn_link_id: None,
                    connector_response_reference_id: response.merchant_order_id.clone(),
                    payment_account_reference: None,
                    incremental_authorization_allowed: None,
                    authentication_data,
                    charges: None,
                },
                status,
            ))
        };

        Ok(response)
    }
}

impl
    transformers::ForeignTryFrom<(
        payments_grpc::PaymentServiceAuthorizeResponse,
        AttemptStatus,
    )> for Result<(PaymentsResponseData, AttemptStatus), ErrorResponse>
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        (response, prev_status): (
            payments_grpc::PaymentServiceAuthorizeResponse,
            AttemptStatus,
        ),
    ) -> Result<Self, Self::Error> {
        let connector_transaction_id = response
            .connector_transaction_id
            .as_ref()
            .map(|id| router_request_types::ResponseId::ConnectorTransactionId(id.clone()))
            .unwrap_or(router_request_types::ResponseId::NoResponseId);

        let (mut connector_metadata, redirection_data) = match response.redirection_data.clone() {
            Some(redirection_data) => match redirection_data.form_type {
                Some(ref form_type) => match form_type {
                    payments_grpc::redirect_form::FormType::Uri(uri) => {
                        let sdk_uri_info = api_models::payments::SdkUpiUriInformation {
                            sdk_uri: uri.uri.clone(),
                        };
                        (
                            Some(
                                sdk_uri_info
                                    .encode_to_value()
                                    .change_context(UnifiedConnectorServiceError::ParsingFailed)
                                    .attach_printable(
                                        "Failed to serialize SdkUpiUriInformation to JSON value",
                                    )?,
                            ),
                            None,
                        )
                    }
                    _ => (
                        None,
                        Some(RedirectForm::foreign_try_from(redirection_data)).transpose()?,
                    ),
                },
                None => (None, None),
            },
            None => (None, None),
        };

        // Parse connector_metadata from Secret<String> to serde_json::Value
        let parsed_connector_metadata: Option<serde_json::Value> =
            response.connector_feature_data.clone().and_then(|secret| {
                let exposed = secret.expose();
                serde_json::from_str(&exposed)
                    .map_err(|e| {
                        tracing::warn!(
                            serialization_error = ?e,
                            metadata = ?response.connector_feature_data,
                            "Failed to parse connector_metadata as JSON"
                        );
                        e
                    })
                    .ok()
            });

        connector_metadata = if parsed_connector_metadata
            .as_ref()
            .and_then(|meta| meta.get("nextActionData"))
            .and_then(|next_action_data| next_action_data.as_str())
            .filter(|&next_action_data| next_action_data == "WaitScreenInstructions")
            .is_some()
        {
            let wait_screen_metadata = build_upi_wait_screen_data()?;

            let mut metadata_map = connector_metadata
                .as_ref()
                .and_then(|meta| meta.as_object())
                .cloned()
                .unwrap_or_else(serde_json::Map::new);

            metadata_map.insert("WaitScreenInstructions".to_string(), wait_screen_metadata);

            // For UPI Intent/QR, also preserve URI information from redirection data
            if let Some(redirection_data) = response.redirection_data.as_ref() {
                if let Some(payments_grpc::redirect_form::FormType::Uri(uri)) =
                    &redirection_data.form_type
                {
                    let sdk_uri_info = api_models::payments::SdkUpiUriInformation {
                        sdk_uri: uri.uri.clone(),
                    };
                    let uri_data = sdk_uri_info
                        .encode_to_value()
                        .change_context(UnifiedConnectorServiceError::ParsingFailed)
                        .attach_printable(
                            "Failed to serialize SdkUpiUriInformation to JSON value",
                        )?;
                    metadata_map.insert("SdkUpiUriInformation".to_string(), uri_data);
                }
            }

            Some(serde_json::Value::Object(metadata_map))
        } else {
            connector_metadata
        };

        // Extract connector_metadata from response if present and not already set
        connector_metadata = match (connector_metadata, response.connector_feature_data.clone()) {
            (None, Some(_secret)) => parsed_connector_metadata,
            (existing, _) => existing, // keep the existing value if already Some or response is None
        };

        let status_code = convert_connector_service_status_code(response.status_code)?;

        let response = if let Some(error_info) = response.error.as_ref() {
            let attempt_status = match response.status() {
                payments_grpc::PaymentStatus::Unspecified => None,
                _ => Some(AttemptStatus::foreign_try_from((
                    response.status(),
                    prev_status,
                ))?),
            };

            Err(ErrorResponse {
                code: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.code.clone())
                    .ok_or(
                        error_stack::Report::new(
                            UnifiedConnectorServiceError::ResponseDeserializationFailed,
                        )
                        .attach_printable("Missing error code in UCS response ErrorInfo"),
                    )?,
                message: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.message.clone())
                    .ok_or(
                        error_stack::Report::new(
                            UnifiedConnectorServiceError::ResponseDeserializationFailed,
                        )
                        .attach_printable("Missing error message in UCS response ErrorInfo"),
                    )?,
                reason: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.reason.clone()),
                status_code,
                attempt_status,
                connector_transaction_id: connector_transaction_id.get_optional_response_id(),
                connector_response_reference_id: response.connector_reference_id.clone(),
                network_decline_code: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.decline_code.clone())
                }),
                network_advice_code: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.advice_code.clone())
                }),
                network_error_message: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.error_message.clone())
                }),
                connector_metadata: None,
            })
        } else {
            let status = AttemptStatus::foreign_try_from((response.status(), prev_status))?;

            Ok((
                PaymentsResponseData::TransactionResponse {
                    resource_id: connector_transaction_id,
                    redirection_data: Box::new(redirection_data),
                    mandate_reference: Box::new(response.mandate_reference_details.map(hyperswitch_domain_models::router_response_types::MandateReference::foreign_try_from).transpose()?),
                    connector_metadata,
                    network_txn_id: response.network_transaction_id.clone(),
                    network_txn_link_id: response.network_txn_link_id.clone(),
                    connector_response_reference_id: response.connector_reference_id.clone(),
                    payment_account_reference: response.payment_account_reference,
                    incremental_authorization_allowed: response.incremental_authorization_allowed,
                    authentication_data: None,
                    charges: response.splits.map(common_types::payments::ConnectorChargeResponseData::foreign_try_from).transpose()?,
                },
                status,
            ))
        };

        Ok(response)
    }
}

impl transformers::ForeignTryFrom<(payments_grpc::PaymentServiceCaptureResponse, AttemptStatus)>
    for Result<(PaymentsResponseData, AttemptStatus), ErrorResponse>
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        (response, prev_status): (payments_grpc::PaymentServiceCaptureResponse, AttemptStatus),
    ) -> Result<Self, Self::Error> {
        let status_code = convert_connector_service_status_code(response.status_code)?;

        let connector_transaction_id = router_request_types::ResponseId::ConnectorTransactionId(
            response.connector_transaction_id.clone(),
        );

        // Extract connector_metadata from response if present
        let connector_metadata = response.connector_feature_data.clone().and_then(|secret| {
            let connector_metadata = secret.expose();
            serde_json::from_str(&connector_metadata)
                .map_err(|e| {
                    tracing::warn!(
                        serialization_error = ?e,
                        metadata = ?response.connector_feature_data,
                        "Failed to serialize connector_metadata from UCS capture response"
                    );
                    e
                })
                .ok()
        });

        let response = if let Some(error_info) = response.error.as_ref() {
            let attempt_status = match response.status() {
                payments_grpc::PaymentStatus::Unspecified => None,
                _ => Some(AttemptStatus::foreign_try_from((
                    response.status(),
                    prev_status,
                ))?),
            };

            Err(ErrorResponse {
                code: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.code.clone())
                    .ok_or(
                        error_stack::Report::new(
                            UnifiedConnectorServiceError::ResponseDeserializationFailed,
                        )
                        .attach_printable("Missing error code in UCS response ErrorInfo"),
                    )?,
                message: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.message.clone())
                    .ok_or(
                        error_stack::Report::new(
                            UnifiedConnectorServiceError::ResponseDeserializationFailed,
                        )
                        .attach_printable("Missing error message in UCS response ErrorInfo"),
                    )?,
                reason: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.reason.clone()),
                status_code,
                attempt_status,
                connector_transaction_id: connector_transaction_id.get_optional_response_id(),
                connector_response_reference_id: response.connector_reference_id.clone(),
                network_decline_code: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.decline_code.clone())
                }),
                network_advice_code: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.advice_code.clone())
                }),
                network_error_message: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.error_message.clone())
                }),
                connector_metadata: None,
            })
        } else {
            let status = AttemptStatus::foreign_try_from((response.status(), prev_status))?;
            Ok((
                PaymentsResponseData::TransactionResponse {
                    resource_id: connector_transaction_id,
                    redirection_data: Box::new(None),
                    mandate_reference: Box::new(response.mandate_reference_details.map(hyperswitch_domain_models::router_response_types::MandateReference::foreign_try_from).transpose()?),
                    connector_metadata,
                    network_txn_id: None,
                    network_txn_link_id: None,
                    connector_response_reference_id: response.connector_reference_id.clone(),
                    payment_account_reference: response.payment_account_reference,
                    incremental_authorization_allowed: response.incremental_authorization_allowed,
                    authentication_data: None,
                    charges: response.splits.map(common_types::payments::ConnectorChargeResponseData::foreign_try_from).transpose()?,
                },
                status,
            ))
        };
        Ok(response)
    }
}

impl transformers::ForeignTryFrom<payments_grpc::CustomerServiceCreateResponse>
    for Result<PaymentsResponseData, ErrorResponse>
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        response: payments_grpc::CustomerServiceCreateResponse,
    ) -> Result<Self, Self::Error> {
        let status_code = convert_connector_service_status_code(response.status_code)?;

        let response = if let Some(error_info) = response.error.as_ref() {
            router_env::logger::error!("UCS create connector customer failed");

            Err(ErrorResponse {
                code: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.code.clone())
                    .ok_or(
                        error_stack::Report::new(
                            UnifiedConnectorServiceError::ResponseDeserializationFailed,
                        )
                        .attach_printable("Missing error code in UCS response ErrorInfo"),
                    )?,
                message: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.message.clone())
                    .ok_or(
                        error_stack::Report::new(
                            UnifiedConnectorServiceError::ResponseDeserializationFailed,
                        )
                        .attach_printable("Missing error message in UCS response ErrorInfo"),
                    )?,
                reason: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.reason.clone()),
                status_code,
                attempt_status: None,
                connector_transaction_id: None,
                connector_response_reference_id: None,
                network_decline_code: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.decline_code.clone())
                }),
                network_advice_code: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.advice_code.clone())
                }),
                network_error_message: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.error_message.clone())
                }),
                connector_metadata: None,
            })
        } else {
            use hyperswitch_domain_models::router_response_types::ConnectorCustomerResponseData;
            Ok(PaymentsResponseData::ConnectorCustomerResponse(
                ConnectorCustomerResponseData::new_with_customer_id(response.connector_customer_id),
            ))
        };

        Ok(response)
    }
}

impl
    transformers::ForeignTryFrom<(
        payments_grpc::PaymentServiceSetupRecurringResponse,
        AttemptStatus,
    )> for Result<(PaymentsResponseData, AttemptStatus), ErrorResponse>
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        (response, prev_status): (
            payments_grpc::PaymentServiceSetupRecurringResponse,
            AttemptStatus,
        ),
    ) -> Result<Self, Self::Error> {
        let connector_transaction_id = response
            .connector_recurring_payment_id
            .as_ref()
            .map(|id| router_request_types::ResponseId::ConnectorTransactionId(id.clone()))
            .unwrap_or(router_request_types::ResponseId::NoResponseId);

        let connector_response_reference_id =
            Some(response.merchant_recurring_payment_id.clone()).filter(|id| !id.is_empty());

        let status_code = convert_connector_service_status_code(response.status_code)?;

        let response = if let Some(error_info) = response.error.as_ref() {
            let attempt_status = match response.status() {
                payments_grpc::PaymentStatus::Unspecified => None,
                _ => Some(AttemptStatus::foreign_try_from((
                    response.status(),
                    prev_status,
                ))?),
            };

            Err(ErrorResponse {
                code: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.code.clone())
                    .ok_or(
                        error_stack::Report::new(
                            UnifiedConnectorServiceError::ResponseDeserializationFailed,
                        )
                        .attach_printable("Missing error code in UCS response ErrorInfo"),
                    )?,
                message: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.message.clone())
                    .ok_or(
                        error_stack::Report::new(
                            UnifiedConnectorServiceError::ResponseDeserializationFailed,
                        )
                        .attach_printable("Missing error message in UCS response ErrorInfo"),
                    )?,
                reason: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.reason.clone()),
                status_code,
                attempt_status,
                connector_transaction_id: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.connector_transaction_id.clone())
                    .or_else(|| connector_transaction_id.get_optional_response_id()),
                connector_response_reference_id: connector_response_reference_id.clone(),
                network_decline_code: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.decline_code.clone())
                }),
                network_advice_code: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.advice_code.clone())
                }),
                network_error_message: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.error_message.clone())
                }),
                connector_metadata: None,
            })
        } else {
            let status = AttemptStatus::foreign_try_from((response.status(), prev_status))?;

            // Extract connector_metadata from response if present
            let connector_metadata = response.connector_feature_data.clone().and_then(|secret| {
                let connector_metadata = secret.expose();
                serde_json::from_str(&connector_metadata)
                    .map_err(|e| {
                        tracing::warn!(
                            serialization_error=?e,
                            metadata=?response.connector_feature_data,
                            "Failed to serialize connector_metadata from UCS register response"
                        );
                        e
                    })
                    .ok()
            });

            Ok((
                PaymentsResponseData::TransactionResponse {
                    resource_id: connector_transaction_id,
                    redirection_data: Box::new(
                        response
                            .redirection_data
                            .clone()
                            .map(RedirectForm::foreign_try_from)
                            .transpose()?,
                    ),
                    mandate_reference: Box::new(response.mandate_reference_details.map(hyperswitch_domain_models::router_response_types::MandateReference::foreign_try_from).transpose()?),
                    connector_metadata,
                    network_txn_id: response.network_transaction_id,
                    network_txn_link_id: response.network_txn_link_id,
                    connector_response_reference_id,
                    payment_account_reference: response.payment_account_reference,
                    incremental_authorization_allowed: response.incremental_authorization_allowed,
                    authentication_data: None,
                    charges: response.splits.map(common_types::payments::ConnectorChargeResponseData::foreign_try_from).transpose()?,
                },
                status,
            ))
        };

        Ok(response)
    }
}

impl
    transformers::ForeignTryFrom<(
        payments_grpc::RecurringPaymentServiceChargeResponse,
        AttemptStatus,
    )> for Result<(PaymentsResponseData, AttemptStatus), ErrorResponse>
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        (response, prev_status): (
            payments_grpc::RecurringPaymentServiceChargeResponse,
            AttemptStatus,
        ),
    ) -> Result<Self, Self::Error> {
        let connector_transaction_id = response
            .connector_transaction_id
            .as_ref()
            .map(|id| router_request_types::ResponseId::ConnectorTransactionId(id.clone()))
            .unwrap_or(router_request_types::ResponseId::NoResponseId);

        let status_code = convert_connector_service_status_code(response.status_code)?;

        // Extract connector_metadata from response if present
        let connector_metadata = response.connector_feature_data.clone().and_then(|secret| {
            let connector_metadata = secret.expose();
            serde_json::from_str(&connector_metadata)
                .map_err(|e| {
                    tracing::warn!(
                        serialization_error=?e,
                        metadata=?response.connector_feature_data,
                        "Failed to serialize connector_metadata from UCS repeat payment response"
                    );
                    e
                })
                .ok()
        });

        let response = if let Some(error_info) = response.error.as_ref() {
            let attempt_status = match response.status() {
                payments_grpc::PaymentStatus::Unspecified => None,
                _ => Some(AttemptStatus::foreign_try_from((
                    response.status(),
                    prev_status,
                ))?),
            };

            Err(ErrorResponse {
                code: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.code.clone())
                    .ok_or(
                        error_stack::Report::new(
                            UnifiedConnectorServiceError::ResponseDeserializationFailed,
                        )
                        .attach_printable("Missing error code in UCS response ErrorInfo"),
                    )?,
                message: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.message.clone())
                    .ok_or(
                        error_stack::Report::new(
                            UnifiedConnectorServiceError::ResponseDeserializationFailed,
                        )
                        .attach_printable("Missing error message in UCS response ErrorInfo"),
                    )?,
                reason: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.reason.clone()),
                status_code,
                attempt_status,
                connector_transaction_id: connector_transaction_id.get_optional_response_id(),
                connector_response_reference_id: response.merchant_charge_id.clone(),
                network_decline_code: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.decline_code.clone())
                }),
                network_advice_code: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.advice_code.clone())
                }),
                network_error_message: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.error_message.clone())
                }),
                connector_metadata: None,
            })
        } else {
            let status = AttemptStatus::foreign_try_from((response.status(), prev_status))?;

            Ok((
                PaymentsResponseData::TransactionResponse {
                    resource_id: connector_transaction_id,
                    redirection_data: Box::new(
                        response
                            .redirection_data
                            .clone()
                            .map(RedirectForm::foreign_try_from)
                            .transpose()?,
                    ),
                    mandate_reference: Box::new(response.mandate_reference_details.map(hyperswitch_domain_models::router_response_types::MandateReference::foreign_try_from).transpose()?),
                    connector_metadata,
                    network_txn_id: response.network_transaction_id.clone(),
                    network_txn_link_id: response.network_txn_link_id.clone(),
                    connector_response_reference_id: response.merchant_charge_id.clone(),
                    payment_account_reference: response.payment_account_reference,
                    incremental_authorization_allowed: response.incremental_authorization_allowed,
                    authentication_data: None,
                    charges: response.splits.map(common_types::payments::ConnectorChargeResponseData::foreign_try_from).transpose()?,
                },
                status,
            ))
        };

        Ok(response)
    }
}

impl
    transformers::ForeignTryFrom<
        payments_grpc::MerchantAuthenticationServiceCreateServerAuthenticationTokenResponse,
    > for Result<AccessToken, ErrorResponse>
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        response: payments_grpc::MerchantAuthenticationServiceCreateServerAuthenticationTokenResponse,
    ) -> Result<Self, Self::Error> {
        let status_code = convert_connector_service_status_code(response.status_code)?;

        let response = if let Some(error_info) = response.error.as_ref() {
            router_env::logger::error!("UCS create access token failed");

            Err(ErrorResponse {
                code: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.code.clone())
                    .ok_or(
                        error_stack::Report::new(
                            UnifiedConnectorServiceError::ResponseDeserializationFailed,
                        )
                        .attach_printable("Missing error code in UCS response ErrorInfo"),
                    )?,
                message: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.message.clone())
                    .ok_or(
                        error_stack::Report::new(
                            UnifiedConnectorServiceError::ResponseDeserializationFailed,
                        )
                        .attach_printable("Missing error message in UCS response ErrorInfo"),
                    )?,
                reason: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.reason.clone()),
                status_code,
                attempt_status: None,
                connector_transaction_id: None,
                connector_response_reference_id: response.merchant_access_token_id.clone(),
                network_decline_code: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.decline_code.clone())
                }),
                network_advice_code: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.advice_code.clone())
                }),
                network_error_message: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.error_message.clone())
                }),
                connector_metadata: None,
            })
        } else {
            let token = response
                .access_token
                .ok_or(UnifiedConnectorServiceError::MissingRequiredField {
                    field_name: "access_token".into(),
                })
                .attach_printable("Missing access_token in CreateAccessToken response")?;

            Ok(AccessToken {
                token: token.expose().into(),
                expires: response.expires_in_seconds.unwrap_or_default(),
            })
        };

        Ok(response)
    }
}

impl transformers::ForeignTryFrom<common_enums::Currency> for payments_grpc::Currency {
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(currency: common_enums::Currency) -> Result<Self, Self::Error> {
        Self::from_str_name(&currency.to_string()).ok_or_else(|| {
            UnifiedConnectorServiceError::RequestEncodingFailedWithReason(
                "Failed to parse currency".to_string(),
            )
            .into()
        })
    }
}

impl transformers::ForeignTryFrom<payments_grpc::Currency> for common_enums::Currency {
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(currency: payments_grpc::Currency) -> Result<Self, Self::Error> {
        let currency_str = currency.as_str_name();
        Self::from_str(currency_str).change_context(UnifiedConnectorServiceError::ParsingFailed)
    }
}

impl transformers::ForeignTryFrom<payments_grpc::CountryAlpha2> for common_enums::CountryAlpha2 {
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(country: payments_grpc::CountryAlpha2) -> Result<Self, Self::Error> {
        let country_str = country.as_str_name();
        Self::from_str(country_str).change_context(UnifiedConnectorServiceError::ParsingFailed)
    }
}

impl transformers::ForeignTryFrom<common_enums::PaymentMethodType>
    for payments_grpc::PaymentMethodType
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(value: common_enums::PaymentMethodType) -> Result<Self, Self::Error> {
        match value {
            common_enums::PaymentMethodType::Ach => Ok(Self::Ach),
            common_enums::PaymentMethodType::Affirm => Ok(Self::Affirm),
            common_enums::PaymentMethodType::AfterpayClearpay => Ok(Self::AfterpayClearpay),
            common_enums::PaymentMethodType::Alfamart => Ok(Self::Alfamart),
            common_enums::PaymentMethodType::AliPay => Ok(Self::AliPay),
            common_enums::PaymentMethodType::AliPayHk => Ok(Self::AliPayHk),
            common_enums::PaymentMethodType::Alma => Ok(Self::Alma),
            common_enums::PaymentMethodType::AmazonPay => Ok(Self::AmazonPay),
            common_enums::PaymentMethodType::ApplePay => Ok(Self::ApplePay),
            common_enums::PaymentMethodType::Atome => Ok(Self::Atome),
            common_enums::PaymentMethodType::Bacs => Ok(Self::Bacs),
            common_enums::PaymentMethodType::BancontactCard => Ok(Self::BancontactCard),
            common_enums::PaymentMethodType::Becs => Ok(Self::Becs),
            common_enums::PaymentMethodType::Benefit => Ok(Self::Benefit),
            common_enums::PaymentMethodType::Bizum => Ok(Self::Bizum),
            common_enums::PaymentMethodType::Blik => Ok(Self::Blik),
            common_enums::PaymentMethodType::Boleto => Ok(Self::Boleto),
            common_enums::PaymentMethodType::BcaBankTransfer => Ok(Self::BcaBankTransfer),
            common_enums::PaymentMethodType::BniVa => Ok(Self::BniVa),
            common_enums::PaymentMethodType::BriVa => Ok(Self::BriVa),
            #[cfg(feature = "v2")]
            common_enums::PaymentMethodType::Card => Ok(Self::Credit),
            common_enums::PaymentMethodType::CardRedirect => Ok(Self::CardRedirect),
            common_enums::PaymentMethodType::CimbVa => Ok(Self::CimbVa),
            common_enums::PaymentMethodType::ClassicReward => Ok(Self::ClassicReward),
            common_enums::PaymentMethodType::Credit => Ok(Self::Credit),
            common_enums::PaymentMethodType::CryptoCurrency => Ok(Self::CryptoCurrency),
            common_enums::PaymentMethodType::Cashapp => Ok(Self::Cashapp),
            common_enums::PaymentMethodType::Dana => Ok(Self::Dana),
            common_enums::PaymentMethodType::DanamonVa => Ok(Self::DanamonVa),
            common_enums::PaymentMethodType::Debit => Ok(Self::Debit),
            common_enums::PaymentMethodType::DuitNow => Ok(Self::DuitNow),
            common_enums::PaymentMethodType::Efecty => Ok(Self::Efecty),
            common_enums::PaymentMethodType::Eft => Ok(Self::Eft),
            common_enums::PaymentMethodType::Eps => Ok(Self::Eps),
            common_enums::PaymentMethodType::Fps => Ok(Self::Fps),
            common_enums::PaymentMethodType::Evoucher => Ok(Self::Evoucher),
            common_enums::PaymentMethodType::Giropay => Ok(Self::Giropay),
            common_enums::PaymentMethodType::Givex => Ok(Self::Givex),
            common_enums::PaymentMethodType::GooglePay => Ok(Self::GooglePay),
            common_enums::PaymentMethodType::GoPay => Ok(Self::GoPay),
            common_enums::PaymentMethodType::Gcash => Ok(Self::Gcash),
            common_enums::PaymentMethodType::Ideal => Ok(Self::Ideal),
            common_enums::PaymentMethodType::Interac => Ok(Self::Interac),
            common_enums::PaymentMethodType::Indomaret => Ok(Self::Indomaret),
            common_enums::PaymentMethodType::KakaoPay => Ok(Self::KakaoPay),
            common_enums::PaymentMethodType::LocalBankRedirect => Ok(Self::LocalBankRedirect),
            common_enums::PaymentMethodType::MandiriVa => Ok(Self::MandiriVa),
            common_enums::PaymentMethodType::Knet => Ok(Self::Knet),
            common_enums::PaymentMethodType::MbWay => Ok(Self::MbWay),
            common_enums::PaymentMethodType::MobilePay => Ok(Self::MobilePay),
            common_enums::PaymentMethodType::Momo => Ok(Self::Momo),
            common_enums::PaymentMethodType::MomoAtm => Ok(Self::MomoAtm),
            common_enums::PaymentMethodType::Multibanco => Ok(Self::Multibanco),
            common_enums::PaymentMethodType::OnlineBankingThailand => {
                Ok(Self::OnlineBankingThailand)
            }
            common_enums::PaymentMethodType::OnlineBankingCzechRepublic => {
                Ok(Self::OnlineBankingCzechRepublic)
            }
            common_enums::PaymentMethodType::OnlineBankingFinland => Ok(Self::OnlineBankingFinland),
            common_enums::PaymentMethodType::OnlineBankingFpx => Ok(Self::OnlineBankingFpx),
            common_enums::PaymentMethodType::OnlineBankingPoland => Ok(Self::OnlineBankingPoland),
            common_enums::PaymentMethodType::OnlineBankingSlovakia => {
                Ok(Self::OnlineBankingSlovakia)
            }
            common_enums::PaymentMethodType::Oxxo => Ok(Self::Oxxo),
            common_enums::PaymentMethodType::PagoEfectivo => Ok(Self::PagoEfectivo),
            common_enums::PaymentMethodType::PermataBankTransfer => Ok(Self::PermataBankTransfer),
            common_enums::PaymentMethodType::OpenBankingUk => Ok(Self::OpenBankingUk),
            common_enums::PaymentMethodType::PayBright => Ok(Self::PayBright),
            common_enums::PaymentMethodType::Paze => Ok(Self::Paze),
            common_enums::PaymentMethodType::Pix => Ok(Self::Pix),
            common_enums::PaymentMethodType::PaySafeCard => Ok(Self::PaySafeCard),
            common_enums::PaymentMethodType::Przelewy24 => Ok(Self::Przelewy24),
            common_enums::PaymentMethodType::PromptPay => Ok(Self::PromptPay),
            common_enums::PaymentMethodType::Pse => Ok(Self::Pse),
            common_enums::PaymentMethodType::RedCompra => Ok(Self::RedCompra),
            common_enums::PaymentMethodType::RedPagos => Ok(Self::RedPagos),
            common_enums::PaymentMethodType::SamsungPay => Ok(Self::SamsungPay),
            common_enums::PaymentMethodType::Sepa => Ok(Self::Sepa),
            common_enums::PaymentMethodType::SepaBankTransfer => Ok(Self::SepaBankTransfer),
            common_enums::PaymentMethodType::Sofort => Ok(Self::Sofort),
            common_enums::PaymentMethodType::Swish => Ok(Self::Swish),
            common_enums::PaymentMethodType::TouchNGo => Ok(Self::TouchNGo),
            common_enums::PaymentMethodType::Trustly => Ok(Self::TrustlyBankRedirect),
            common_enums::PaymentMethodType::Twint => Ok(Self::Twint),
            common_enums::PaymentMethodType::UpiCollect => Ok(Self::UpiCollect),
            common_enums::PaymentMethodType::UpiIntent => Ok(Self::UpiIntent),
            common_enums::PaymentMethodType::UpiQr => Ok(Self::UpiQr),
            common_enums::PaymentMethodType::Vipps => Ok(Self::Vipps),
            common_enums::PaymentMethodType::VietQr => Ok(Self::VietQr),
            common_enums::PaymentMethodType::Venmo => Ok(Self::Venmo),
            common_enums::PaymentMethodType::Walley => Ok(Self::Walley),
            common_enums::PaymentMethodType::WeChatPay => Ok(Self::WeChatPay),
            common_enums::PaymentMethodType::SevenEleven => Ok(Self::SevenEleven),
            common_enums::PaymentMethodType::Lawson => Ok(Self::Lawson),
            common_enums::PaymentMethodType::MiniStop => Ok(Self::MiniStop),
            common_enums::PaymentMethodType::FamilyMart => Ok(Self::FamilyMart),
            common_enums::PaymentMethodType::Seicomart => Ok(Self::Seicomart),
            common_enums::PaymentMethodType::PayEasy => Ok(Self::PayEasy),
            common_enums::PaymentMethodType::LocalBankTransfer => Ok(Self::LocalBankTransfer),
            common_enums::PaymentMethodType::OpenBankingPIS => Ok(Self::OpenBankingPis),
            common_enums::PaymentMethodType::DirectCarrierBilling => Ok(Self::DirectCarrierBilling),
            common_enums::PaymentMethodType::InstantBankTransfer => Ok(Self::InstantBankTransfer),
            common_enums::PaymentMethodType::InstantBankTransferFinland => {
                Ok(Self::InstantBankTransferFinland)
            }
            common_enums::PaymentMethodType::InstantBankTransferPoland => {
                Ok(Self::InstantBankTransferPoland)
            }
            common_enums::PaymentMethodType::Paypal => Ok(Self::PayPal),
            common_enums::PaymentMethodType::RevolutPay => Ok(Self::RevolutPay),
            common_enums::PaymentMethodType::NetworkToken => Ok(Self::NetworkToken),
            common_enums::PaymentMethodType::OpenBanking => Ok(Self::OpenBanking),
            common_enums::PaymentMethodType::Skrill => Ok(Self::Skrill),
            common_enums::PaymentMethodType::Klarna => Ok(Self::KlarnaBnpl),
            common_enums::PaymentMethodType::BhnCardNetwork => Ok(Self::BhnCardNetwork),
            common_enums::PaymentMethodType::Bluecode => Ok(Self::Bluecode),
            common_enums::PaymentMethodType::Breadpay => Ok(Self::Breadpay),
            common_enums::PaymentMethodType::EftDebitOrder => Ok(Self::EftDebitOrder),
            common_enums::PaymentMethodType::Flexiti => Ok(Self::Flexiti),
            common_enums::PaymentMethodType::IndonesianBankTransfer => {
                Ok(Self::IndonesianBankTransfer)
            }
            common_enums::PaymentMethodType::Mifinity => Ok(Self::MifinityWallet),
            common_enums::PaymentMethodType::Payjustnow => Ok(Self::Payjustnow),
            common_enums::PaymentMethodType::Paysera => Ok(Self::Paysera),
            common_enums::PaymentMethodType::Payshap => Ok(Self::Payshap),
            common_enums::PaymentMethodType::PayshapProxy => Ok(Self::PayshapProxy),
            common_enums::PaymentMethodType::Ted => Ok(Self::Ted),
            common_enums::PaymentMethodType::PixAutomaticoPush => Ok(Self::PixAutomaticoPush),
            common_enums::PaymentMethodType::PixAutomaticoQr => Ok(Self::PixAutomaticoQr),
            common_enums::PaymentMethodType::PixEmv => Ok(Self::PixEmv),
            common_enums::PaymentMethodType::PixKey => Ok(Self::PixKey),
            common_enums::PaymentMethodType::PixQr => Ok(Self::PixQr),
            common_enums::PaymentMethodType::Qris => Ok(Self::Qris),
            common_enums::PaymentMethodType::SepaGuarenteedDebit => Ok(Self::SepaGuaranteedDebit),
            common_enums::PaymentMethodType::Neteller => Ok(Self::Neteller),
            common_enums::PaymentMethodType::Wero => Err(error_stack::report!(
                UnifiedConnectorServiceError::NotImplemented("Wero".to_string())
            )),
            common_enums::PaymentMethodType::Tes => Ok(Self::Tes),
        }
    }
}

impl ForeignFrom<common_enums::CardNetwork> for payments_grpc::CardNetwork {
    fn foreign_from(card_network: common_enums::CardNetwork) -> Self {
        match card_network {
            common_enums::CardNetwork::Visa => Self::Visa,
            common_enums::CardNetwork::Mastercard => Self::Mastercard,
            common_enums::CardNetwork::JCB => Self::Jcb,
            common_enums::CardNetwork::DinersClub => Self::Diners,
            common_enums::CardNetwork::Discover => Self::Discover,
            common_enums::CardNetwork::CartesBancaires => Self::CartesBancaires,
            common_enums::CardNetwork::UnionPay => Self::Unionpay,
            common_enums::CardNetwork::RuPay => Self::Rupay,
            common_enums::CardNetwork::Maestro => Self::Maestro,
            common_enums::CardNetwork::AmericanExpress => Self::Amex,
            common_enums::CardNetwork::Interac => Self::InteracCard,
            common_enums::CardNetwork::Star => Self::Star,
            common_enums::CardNetwork::Pulse => Self::Pulse,
            common_enums::CardNetwork::Accel => Self::Accel,
            common_enums::CardNetwork::Nyce => Self::Nyce,
            common_enums::CardNetwork::Prop => Self::Prop,
            common_enums::CardNetwork::PrivateLabel => Self::PrivateLabel,
            common_enums::CardNetwork::Dinacard => Self::Dinacard,
            common_enums::CardNetwork::AirPlus => Self::AirPlus,
            common_enums::CardNetwork::Aurore => Self::Aurore,
            common_enums::CardNetwork::EftposAustralia => Self::EftposAustralia,
            common_enums::CardNetwork::GeCapital => Self::GeCapital,
            common_enums::CardNetwork::Uatp => Self::Uatp,
        }
    }
}

impl transformers::ForeignTryFrom<payments_grpc::CardNetwork> for common_enums::CardNetwork {
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(card_network: payments_grpc::CardNetwork) -> Result<Self, Self::Error> {
        match card_network {
            payments_grpc::CardNetwork::Visa => Ok(Self::Visa),
            payments_grpc::CardNetwork::Mastercard => Ok(Self::Mastercard),
            payments_grpc::CardNetwork::Amex => Ok(Self::AmericanExpress),
            payments_grpc::CardNetwork::Discover => Ok(Self::Discover),
            payments_grpc::CardNetwork::Jcb => Ok(Self::JCB),
            payments_grpc::CardNetwork::Diners => Ok(Self::DinersClub),
            payments_grpc::CardNetwork::Unionpay => Ok(Self::UnionPay),
            payments_grpc::CardNetwork::Maestro => Ok(Self::Maestro),
            payments_grpc::CardNetwork::CartesBancaires => Ok(Self::CartesBancaires),
            payments_grpc::CardNetwork::Rupay => Ok(Self::RuPay),
            payments_grpc::CardNetwork::InteracCard => Ok(Self::Interac),
            payments_grpc::CardNetwork::Star => Ok(Self::Star),
            payments_grpc::CardNetwork::Pulse => Ok(Self::Pulse),
            payments_grpc::CardNetwork::Accel => Ok(Self::Accel),
            payments_grpc::CardNetwork::Nyce => Ok(Self::Nyce),
            payments_grpc::CardNetwork::Prop => Ok(Self::Prop),
            payments_grpc::CardNetwork::PrivateLabel => Ok(Self::PrivateLabel),
            payments_grpc::CardNetwork::Dinacard => Ok(Self::Dinacard),
            payments_grpc::CardNetwork::AirPlus => Ok(Self::AirPlus),
            payments_grpc::CardNetwork::Aurore => Ok(Self::Aurore),
            payments_grpc::CardNetwork::EftposAustralia => Ok(Self::EftposAustralia),
            payments_grpc::CardNetwork::GeCapital => Ok(Self::GeCapital),
            payments_grpc::CardNetwork::Uatp => Ok(Self::Uatp),
            // MyDebit and Elo are not yet represented in Hyperswitch's card network enum.
            payments_grpc::CardNetwork::Unspecified
            | payments_grpc::CardNetwork::Mydebit
            | payments_grpc::CardNetwork::Elo => {
                Err(UnifiedConnectorServiceError::ResponseDeserializationFailed)?
            }
        }
    }
}

impl transformers::ForeignTryFrom<hyperswitch_domain_models::payment_method_data::UpiSource>
    for payments_grpc::UpiSource
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        upi_source: hyperswitch_domain_models::payment_method_data::UpiSource,
    ) -> Result<Self, Self::Error> {
        match upi_source {
            hyperswitch_domain_models::payment_method_data::UpiSource::UpiCc => Ok(Self::UpiCc),
            hyperswitch_domain_models::payment_method_data::UpiSource::UpiCl => Ok(Self::UpiCl),
            hyperswitch_domain_models::payment_method_data::UpiSource::UpiAccount => {
                Ok(Self::UpiAccount)
            }
            hyperswitch_domain_models::payment_method_data::UpiSource::UpiCcCl => Ok(Self::UpiCcCl),
            hyperswitch_domain_models::payment_method_data::UpiSource::UpiPpi => Ok(Self::UpiPpi),
            hyperswitch_domain_models::payment_method_data::UpiSource::UpiVoucher => {
                Ok(Self::UpiVoucher)
            }
        }
    }
}

/// The MIT counterpart of the `NetworkTokenData` conversion: no cryptogram, since an MIT has no
/// cardholder present and authorizes on the network transaction ID.
#[cfg(feature = "v1")]
impl
    transformers::ForeignTryFrom<
        hyperswitch_domain_models::payment_method_data::NetworkTokenDetailsForNetworkTransactionId,
    > for payments_grpc::NetworkTokenData
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        token_nti_data: hyperswitch_domain_models::payment_method_data::NetworkTokenDetailsForNetworkTransactionId,
    ) -> Result<Self, Self::Error> {
        let card_network = token_nti_data
            .card_network
            .clone()
            .map(payments_grpc::CardNetwork::foreign_from);

        Ok(Self {
            token_number: Some(
                NetworkToken::from_str(&token_nti_data.network_token.get_card_no())
                    .change_context(
                        UnifiedConnectorServiceError::RequestEncodingFailedWithReason(
                            "Failed to parse network token number".to_string(),
                        ),
                    )?,
            ),
            token_exp_month: Some(token_nti_data.token_exp_month.expose().into()),
            token_exp_year: Some(token_nti_data.token_exp_year.expose().into()),
            token_cryptogram: None,
            card_issuer: token_nti_data.card_issuer.clone(),
            card_network: card_network.map(|card_network| card_network.into()),
            card_type: token_nti_data.card_type.clone(),
            card_issuing_country: token_nti_data.card_issuing_country.clone(),
            bank_code: token_nti_data.bank_code.clone(),
            card_holder_name: token_nti_data
                .card_holder_name
                .map(|name| name.expose().into()),
            nick_name: token_nti_data.nick_name.map(|n| n.expose().into()),
            eci: token_nti_data.eci,
        })
    }
}

impl transformers::ForeignTryFrom<hyperswitch_domain_models::payment_method_data::NetworkTokenData>
    for payments_grpc::NetworkTokenData
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        network_token_data: hyperswitch_domain_models::payment_method_data::NetworkTokenData,
    ) -> Result<Self, Self::Error> {
        let card_network = network_token_data
            .card_network
            .clone()
            .map(payments_grpc::CardNetwork::foreign_from);

        #[cfg(feature = "v1")]
        let network_token = Self {
            token_number: Some(
                NetworkToken::from_str(&network_token_data.token_number.get_card_no())
                    .change_context(
                        UnifiedConnectorServiceError::RequestEncodingFailedWithReason(
                            "Failed to parse token number".to_string(),
                        ),
                    )?,
            ),
            token_exp_month: Some(network_token_data.token_exp_month.expose().into()),
            token_exp_year: Some(network_token_data.token_exp_year.expose().into()),
            token_cryptogram: network_token_data
                .token_cryptogram
                .map(|cryptogram| cryptogram.expose().into()),
            card_issuer: network_token_data.card_issuer.clone(),
            card_network: card_network.map(|card_network| card_network.into()),
            card_type: network_token_data.card_type.clone(),
            card_issuing_country: network_token_data.card_issuing_country.clone(),
            bank_code: network_token_data.bank_code.clone(),
            card_holder_name: network_token_data
                .card_holder_name
                .map(|name| name.expose().into()),
            nick_name: network_token_data.nick_name.map(|n| n.expose().into()),
            eci: network_token_data.eci,
        };

        #[cfg(feature = "v2")]
        let network_token = Self {
            token_number: Some(
                NetworkToken::from_str(&network_token_data.network_token.get_card_no())
                    .change_context(
                        UnifiedConnectorServiceError::RequestEncodingFailedWithReason(
                            "Failed to parse network token number".to_string(),
                        ),
                    )?,
            ),
            token_exp_month: Some(network_token_data.network_token_exp_month.expose().into()),
            token_exp_year: Some(network_token_data.network_token_exp_year.expose().into()),
            token_cryptogram: network_token_data
                .cryptogram
                .map(|cryptogram| cryptogram.expose().into()),
            card_issuer: network_token_data.card_issuer.clone(),
            card_network: card_network.map(|card_network| card_network.into()),
            card_type: network_token_data
                .card_type
                .clone()
                .map(|ct| ct.to_string()),
            card_issuing_country: network_token_data
                .card_issuing_country
                .map(|cic| cic.to_string()),
            bank_code: network_token_data.bank_code.clone(),
            card_holder_name: network_token_data
                .card_holder_name
                .map(|name| name.expose().into()),
            nick_name: network_token_data.nick_name.map(|n| n.expose().into()),
            eci: network_token_data.eci,
        };

        Ok(network_token)
    }
}

impl
    transformers::ForeignTryFrom<
        hyperswitch_domain_models::payment_method_data::CardDetailsForNetworkTransactionId,
    > for payments_grpc::CardDetailsForNetworkTransactionId
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        card_nti_data: hyperswitch_domain_models::payment_method_data::CardDetailsForNetworkTransactionId,
    ) -> Result<Self, Self::Error> {
        let card_network = card_nti_data
            .card_network
            .clone()
            .map(payments_grpc::CardNetwork::foreign_from);

        let card_details_for_nti = Self {
            card_number: Some(
                CardNumber::from_str(&card_nti_data.card_number.get_card_no()).change_context(
                    UnifiedConnectorServiceError::RequestEncodingFailedWithReason(
                        "Failed to parse card number".to_string(),
                    ),
                )?,
            ),
            card_exp_month: Some(card_nti_data.card_exp_month.expose().into()),
            card_exp_year: Some(card_nti_data.card_exp_year.expose().into()),
            card_issuer: card_nti_data.card_issuer.clone(),
            card_network: card_network.map(|card_network| card_network.into()),
            card_type: card_nti_data.card_type.clone(),
            card_issuing_country: card_nti_data.card_issuing_country.clone(),
            bank_code: card_nti_data.bank_code.clone(),
            nick_name: card_nti_data.nick_name.map(|n| n.expose().into()),
            card_holder_name: card_nti_data
                .card_holder_name
                .map(|name| name.expose().into()),
        };

        Ok(card_details_for_nti)
    }
}

/// The vault-alias counterpart of the `CardDetailsForNetworkTransactionId` conversion. Infallible:
/// the alias is already a string, so unlike a PAN there is nothing to parse.
impl ForeignFrom<hyperswitch_domain_models::payment_method_data::ExternalVaultCard>
    for payments_grpc::ProxyCardDetailsForNetworkTransactionId
{
    fn foreign_from(
        external_vault_card: hyperswitch_domain_models::payment_method_data::ExternalVaultCard,
    ) -> Self {
        let card_network = external_vault_card
            .card_network
            .clone()
            .map(payments_grpc::CardNetwork::foreign_from);

        Self {
            card_number: Some(external_vault_card.card_number.expose().into()),
            card_exp_month: Some(external_vault_card.card_exp_month.expose().into()),
            card_exp_year: Some(external_vault_card.card_exp_year.expose().into()),
            card_issuer: external_vault_card.card_issuer.clone(),
            card_network: card_network.map(|card_network| card_network.into()),
            card_type: external_vault_card.card_type.clone(),
            card_issuing_country_alpha2: external_vault_card.card_issuing_country.clone(),
            bank_code: external_vault_card.bank_code.clone(),
            nick_name: external_vault_card
                .nick_name
                .map(|nick_name| nick_name.expose().into()),
            card_holder_name: external_vault_card
                .card_holder_name
                .map(|card_holder_name| card_holder_name.expose().into()),
        }
    }
}

impl ForeignFrom<common_types::payments::TokenSource> for payments_grpc::TokenSource {
    fn foreign_from(token_source: common_types::payments::TokenSource) -> Self {
        match token_source {
            common_types::payments::TokenSource::GooglePay => Self::Googlepay,
            common_types::payments::TokenSource::ApplePay => Self::Applepay,
        }
    }
}

impl
    transformers::ForeignTryFrom<
        hyperswitch_domain_models::payment_method_data::DecryptedWalletTokenDetailsForNetworkTransactionId,
    > for payments_grpc::DecryptedWalletTokenDetailsForNetworkTransactionId
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        wallet_token_data: hyperswitch_domain_models::payment_method_data::DecryptedWalletTokenDetailsForNetworkTransactionId,
    ) -> Result<Self, Self::Error> {
        let card_network = wallet_token_data
            .card_network
            .clone()
            .map(payments_grpc::CardNetwork::foreign_from);

        let decrypted_wallet_token_details = Self {
            decrypted_token: Some(
                NetworkToken::from_str(&wallet_token_data.decrypted_token.get_card_no())
                    .change_context(
                        UnifiedConnectorServiceError::RequestEncodingFailedWithReason(
                            "Failed to parse decrypted wallet token number".to_string(),
                        ),
                    )?,
            ),
            token_exp_month: Some(wallet_token_data.token_exp_month.expose().into()),
            token_exp_year: Some(wallet_token_data.token_exp_year.expose().into()),
            device_manufacturer_identifier: wallet_token_data
                .device_manufacturer_identifier
                .map(|identifier| identifier.expose().into()),
            card_holder_name: wallet_token_data
                .card_holder_name
                .map(|name| name.expose().into()),
            eci: wallet_token_data.eci,
            card_network: card_network.map(|card_network| card_network.into()),
            token_source: wallet_token_data
                .token_source
                .map(|ts| payments_grpc::TokenSource::foreign_from(ts).into()),
        };

        Ok(decrypted_wallet_token_details)
    }
}

impl transformers::ForeignTryFrom<&common_types::payments::ApplePayPaymentData>
    for payments_grpc::apple_wallet::payment_data::PaymentData
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        payment_data: &common_types::payments::ApplePayPaymentData,
    ) -> Result<Self, Self::Error> {
        match payment_data {
            common_types::payments::ApplePayPaymentData::Encrypted(encrypted_data) => {
                Ok(Self::EncryptedData(encrypted_data.clone()))
            }
            common_types::payments::ApplePayPaymentData::Decrypted(decrypted_data) => {
                let application_primary_account_number = CardNumber::from_str(
                    &decrypted_data
                        .application_primary_account_number
                        .get_card_no(),
                )
                .change_context(
                    UnifiedConnectorServiceError::RequestEncodingFailedWithReason(
                        "Failed to parse card number".to_string(),
                    ),
                )?;
                Ok(Self::DecryptedData(payments_grpc::ApplePayDecryptedData {
                    // New in the bumped client; not populated by the router yet.
                    merchant_token_identifier: None,
                    application_primary_account_number: Some(application_primary_account_number),
                    application_expiration_month: Some(
                        decrypted_data
                            .application_expiration_month
                            .clone()
                            .expose()
                            .into(),
                    ),
                    application_expiration_year: Some(
                        decrypted_data
                            .application_expiration_year
                            .clone()
                            .expose()
                            .into(),
                    ),
                    payment_data: Some(payments_grpc::ApplePayCryptogramData {
                        online_payment_cryptogram: Some(
                            decrypted_data
                                .payment_data
                                .online_payment_cryptogram
                                .clone()
                                .expose()
                                .into(),
                        ),
                        eci_indicator: decrypted_data.payment_data.eci_indicator.clone(),
                    }),
                    device_manufacturer_identifier: decrypted_data
                        .device_manufacturer_identifier
                        .clone()
                        .map(|identifier| identifier.expose().into()),
                }))
            }
        }
    }
}

impl transformers::ForeignTryFrom<&hyperswitch_domain_models::router_data::PazeToken>
    for payments_grpc::PazeToken
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        value: &hyperswitch_domain_models::router_data::PazeToken,
    ) -> Result<Self, Self::Error> {
        let payment_token = NetworkToken::from_str(&value.payment_token.get_card_no())
            .change_context(
                UnifiedConnectorServiceError::RequestEncodingFailedWithReason(
                    "Failed to parse network token".to_string(),
                ),
            )?;
        Ok(Self {
            payment_token: Some(payment_token),
            token_expiration_month: Some(value.token_expiration_month.clone().expose().into()),
            token_expiration_year: Some(value.token_expiration_year.clone().expose().into()),
            payment_account_reference: Some(
                value.payment_account_reference.clone().expose().into(),
            ),
        })
    }
}

impl transformers::ForeignTryFrom<&hyperswitch_domain_models::router_data::PazeDynamicData>
    for payments_grpc::PazeDynamicData
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        value: &hyperswitch_domain_models::router_data::PazeDynamicData,
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            dynamic_data_value: value
                .dynamic_data_value
                .clone()
                .map(|dynamic_data| dynamic_data.expose().into()),
            dynamic_data_type: value.dynamic_data_type.clone(),
            dynamic_data_expiration: value.dynamic_data_expiration.clone(),
        })
    }
}

impl transformers::ForeignTryFrom<&hyperswitch_domain_models::router_data::PazePhoneNumber>
    for payments_grpc::PazePhoneNumber
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        value: &hyperswitch_domain_models::router_data::PazePhoneNumber,
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            country_code: Some(value.country_code.clone().expose().into()),
            phone_number: Some(value.phone_number.clone().expose().into()),
        })
    }
}

impl transformers::ForeignTryFrom<&hyperswitch_domain_models::router_data::PazeConsumer>
    for payments_grpc::PazeConsumer
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        value: &hyperswitch_domain_models::router_data::PazeConsumer,
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            first_name: value
                .first_name
                .clone()
                .map(|first_name| first_name.expose().into()),
            last_name: value
                .last_name
                .clone()
                .map(|last_name| last_name.expose().into()),
            full_name: Some(value.full_name.clone().expose().into()),
            email_address: Some(value.email_address.clone().expose().expose().into()),
            mobile_number: value
                .mobile_number
                .as_ref()
                .map(payments_grpc::PazePhoneNumber::foreign_try_from)
                .transpose()?,
            country_code: value.country_code.and_then(|country_code| {
                payments_grpc::CountryAlpha2::from_str_name(&country_code.to_string())
                    .map(|country| country.into())
            }),
            language_code: value.language_code.clone(),
        })
    }
}

impl transformers::ForeignTryFrom<&hyperswitch_domain_models::router_data::PazeAddress>
    for payments_grpc::PazeAddress
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        value: &hyperswitch_domain_models::router_data::PazeAddress,
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            name: value.name.clone().map(|name| name.expose().into()),
            line1: value.line1.clone().map(|line1| line1.expose().into()),
            line2: value.line2.clone().map(|line2| line2.expose().into()),
            line3: value.line3.clone().map(|line3| line3.expose().into()),
            city: value.city.clone().map(|city| city.expose().into()),
            state: value.state.clone().map(|state| state.expose().into()),
            zip: value.zip.clone().map(|zip| zip.expose().into()),
            country_code: value.country_code.and_then(|country_code| {
                payments_grpc::CountryAlpha2::from_str_name(&country_code.to_string())
                    .map(|country| country.into())
            }),
        })
    }
}

impl transformers::ForeignTryFrom<&hyperswitch_domain_models::router_data::PazeDecryptedData>
    for payments_grpc::PazeDecryptedData
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        value: &hyperswitch_domain_models::router_data::PazeDecryptedData,
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            client_id: Some(value.client_id.clone().expose().into()),
            profile_id: value.profile_id.clone(),
            token: Some(payments_grpc::PazeToken::foreign_try_from(&value.token)?),
            payment_card_network: payments_grpc::CardNetwork::foreign_from(
                value.payment_card_network.clone(),
            )
            .into(),
            dynamic_data: value
                .dynamic_data
                .iter()
                .map(payments_grpc::PazeDynamicData::foreign_try_from)
                .collect::<Result<Vec<_>, _>>()?,
            billing_address: Some(payments_grpc::PazeAddress::foreign_try_from(
                &value.billing_address,
            )?),
            consumer: Some(payments_grpc::PazeConsumer::foreign_try_from(
                &value.consumer,
            )?),
            eci: value.eci.clone(),
        })
    }
}

impl transformers::ForeignTryFrom<&hyperswitch_domain_models::payment_method_data::PazeWalletData>
    for payments_grpc::paze_wallet::PazeData
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        value: &hyperswitch_domain_models::payment_method_data::PazeWalletData,
    ) -> Result<Self, Self::Error> {
        Ok(Self::CompleteResponse(
            value.complete_response.clone().expose().into(),
        ))
    }
}

impl transformers::ForeignTryFrom<&common_types::payments::GpayTokenizationData>
    for payments_grpc::google_wallet::tokenization_data::TokenizationData
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        tokenization_data: &common_types::payments::GpayTokenizationData,
    ) -> Result<Self, Self::Error> {
        match tokenization_data {
            common_types::payments::GpayTokenizationData::Encrypted(encrypted_data) => Ok(
                Self::EncryptedData(payments_grpc::GooglePayEncryptedTokenizationData {
                    token_type: encrypted_data.token_type.clone(),
                    token: encrypted_data.token.clone(),
                }),
            ),
            common_types::payments::GpayTokenizationData::Decrypted(decrypted_data) => {
                let application_primary_account_number = CardNumber::from_str(
                    &decrypted_data
                        .application_primary_account_number
                        .get_card_no(),
                )
                .change_context(
                    UnifiedConnectorServiceError::RequestEncodingFailedWithReason(
                        "Failed to parse card number".to_string(),
                    ),
                )?;
                Ok(Self::DecryptedData(payments_grpc::GooglePayDecryptedData {
                    card_exp_month: Some(decrypted_data.card_exp_month.clone().expose().into()),
                    card_exp_year: Some(decrypted_data.card_exp_year.clone().expose().into()),
                    application_primary_account_number: Some(application_primary_account_number),
                    cryptogram: decrypted_data
                        .cryptogram
                        .clone()
                        .map(|cryptogram| cryptogram.expose().into()),
                    eci_indicator: decrypted_data.eci_indicator.clone(),
                }))
            }
        }
    }
}

impl transformers::ForeignTryFrom<hyperswitch_domain_models::payment_address::PaymentAddress>
    for payments_grpc::PaymentAddress
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        payment_address: hyperswitch_domain_models::payment_address::PaymentAddress,
    ) -> Result<Self, Self::Error> {
        let shipping = payment_address.get_shipping().map(|address| {
            let details = address.address.as_ref();

            let country = details.and_then(|details| {
                details
                    .country
                    .as_ref()
                    .and_then(|c| payments_grpc::CountryAlpha2::from_str_name(&c.to_string()))
                    .map(|country| country.into())
            });

            payments_grpc::Address {
                first_name: details
                    .and_then(|d| d.first_name.as_ref().map(|s| s.clone().expose().into())),
                last_name: details
                    .and_then(|d| d.last_name.as_ref().map(|s| s.clone().expose().into())),
                line1: details.and_then(|d| d.line1.as_ref().map(|s| s.clone().expose().into())),
                line2: details.and_then(|d| d.line2.as_ref().map(|s| s.clone().expose().into())),
                line3: details.and_then(|d| d.line3.as_ref().map(|s| s.clone().expose().into())),
                city: details.and_then(|d| d.city.as_ref().map(|s| s.clone().into())),
                state: details.and_then(|d| d.state.as_ref().map(|s| s.clone().expose().into())),
                zip_code: details.and_then(|d| d.zip.as_ref().map(|s| s.clone().expose().into())),
                origin_zip: details
                    .and_then(|d| d.origin_zip.as_ref().map(|s| s.clone().expose().into())),
                country_alpha2_code: country,
                email: address
                    .email
                    .as_ref()
                    .map(|e| e.clone().expose().expose().into()),
                phone_number: address
                    .phone
                    .as_ref()
                    .and_then(|phone| phone.number.as_ref().map(|n| n.clone().expose().into())),
                phone_country_code: address.phone.as_ref().and_then(|p| p.country_code.clone()),
                state_code_iso: None,
            }
        });

        let billing = payment_address.get_payment_billing().map(|address| {
            let details = address.address.as_ref();

            let country = details.and_then(|details| {
                details
                    .country
                    .as_ref()
                    .and_then(|c| payments_grpc::CountryAlpha2::from_str_name(&c.to_string()))
                    .map(|country| country.into())
            });

            payments_grpc::Address {
                first_name: details
                    .and_then(|d| d.first_name.as_ref().map(|s| s.peek().to_string().into())),
                last_name: details
                    .and_then(|d| d.last_name.as_ref().map(|s| s.peek().to_string().into())),
                line1: details.and_then(|d| d.line1.as_ref().map(|s| s.peek().to_string().into())),
                line2: details.and_then(|d| d.line2.as_ref().map(|s| s.peek().to_string().into())),
                line3: details.and_then(|d| d.line3.as_ref().map(|s| s.peek().to_string().into())),
                city: details.and_then(|d| d.city.as_ref().map(|s| s.clone().into())),
                state: details.and_then(|d| d.state.as_ref().map(|s| s.peek().to_string().into())),
                zip_code: details.and_then(|d| d.zip.as_ref().map(|s| s.peek().to_string().into())),
                origin_zip: details
                    .and_then(|d| d.origin_zip.as_ref().map(|s| s.peek().to_string().into())),
                country_alpha2_code: country,
                email: address.email.as_ref().map(|e| e.peek().to_string().into()),
                phone_number: address
                    .phone
                    .as_ref()
                    .and_then(|phone| phone.number.as_ref().map(|n| n.peek().to_string().into())),
                phone_country_code: address.phone.as_ref().and_then(|p| p.country_code.clone()),
                state_code_iso: None,
            }
        });

        let unified_payment_method_billing =
            payment_address.get_payment_method_billing().map(|address| {
                let details = address.address.as_ref();

                let country = details.and_then(|details| {
                    details
                        .country
                        .as_ref()
                        .and_then(|c| payments_grpc::CountryAlpha2::from_str_name(&c.to_string()))
                        .map(|country| country.into())
                });

                payments_grpc::Address {
                    first_name: details
                        .and_then(|d| d.first_name.as_ref().map(|s| s.peek().to_string().into())),
                    last_name: details
                        .and_then(|d| d.last_name.as_ref().map(|s| s.peek().to_string().into())),
                    line1: details
                        .and_then(|d| d.line1.as_ref().map(|s| s.peek().to_string().into())),
                    line2: details
                        .and_then(|d| d.line2.as_ref().map(|s| s.peek().to_string().into())),
                    line3: details
                        .and_then(|d| d.line3.as_ref().map(|s| s.peek().to_string().into())),
                    city: details.and_then(|d| d.city.as_ref().map(|s| s.clone().into())),
                    state: details
                        .and_then(|d| d.state.as_ref().map(|s| s.peek().to_string().into())),
                    zip_code: details
                        .and_then(|d| d.zip.as_ref().map(|s| s.peek().to_string().into())),
                    origin_zip: details
                        .and_then(|d| d.origin_zip.as_ref().map(|s| s.peek().to_string().into())),
                    country_alpha2_code: country,
                    email: address
                        .email
                        .as_ref()
                        .map(|e| e.clone().expose().expose().into()),
                    phone_number: address
                        .phone
                        .as_ref()
                        .and_then(|phone| phone.number.as_ref().map(|n| n.clone().expose().into())),
                    phone_country_code: address.phone.as_ref().and_then(|p| p.country_code.clone()),
                    state_code_iso: None,
                }
            });
        Ok(Self {
            shipping_address: shipping,
            billing_address: unified_payment_method_billing.or(billing),
        })
    }
}

#[cfg(feature = "payouts")]
impl transformers::ForeignTryFrom<hyperswitch_domain_models::address::Address>
    for payments_grpc::Address
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        address: hyperswitch_domain_models::address::Address,
    ) -> Result<Self, Self::Error> {
        let details = address.address.as_ref();
        let country = details.and_then(|details| {
            details
                .country
                .as_ref()
                .and_then(|c| payments_grpc::CountryAlpha2::from_str_name(&c.to_string()))
                .map(|country| country.into())
        });

        Ok(Self {
            first_name: details
                .and_then(|d| d.first_name.as_ref().map(|s| s.peek().to_string().into())),
            last_name: details
                .and_then(|d| d.last_name.as_ref().map(|s| s.peek().to_string().into())),
            line1: details.and_then(|d| d.line1.as_ref().map(|s| s.peek().to_string().into())),
            line2: details.and_then(|d| d.line2.as_ref().map(|s| s.peek().to_string().into())),
            line3: details.and_then(|d| d.line3.as_ref().map(|s| s.peek().to_string().into())),
            city: details.and_then(|d| d.city.as_ref().map(|s| s.clone().into())),
            state: details.and_then(|d| d.state.as_ref().map(|s| s.peek().to_string().into())),
            zip_code: details.and_then(|d| d.zip.as_ref().map(|s| s.peek().to_string().into())),
            origin_zip: details
                .and_then(|d| d.origin_zip.as_ref().map(|s| s.peek().to_string().into())),
            country_alpha2_code: country,
            email: address.email.as_ref().map(|e| e.peek().to_string().into()),
            phone_number: address
                .phone
                .as_ref()
                .and_then(|phone| phone.number.as_ref().map(|n| n.peek().to_string().into())),
            phone_country_code: address.phone.as_ref().and_then(|p| p.country_code.clone()),
            state_code_iso: None,
        })
    }
}

#[cfg(feature = "payouts")]
impl transformers::ForeignTryFrom<hyperswitch_domain_models::payment_address::PaymentAddress>
    for payments_grpc::PayoutAddress
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        payment_address: hyperswitch_domain_models::payment_address::PaymentAddress,
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            shipping_address: payment_address
                .get_shipping()
                .cloned()
                .map(payments_grpc::Address::foreign_try_from)
                .transpose()?,
            billing_address: payment_address
                .get_payment_method_billing()
                .cloned()
                .map(payments_grpc::Address::foreign_try_from)
                .transpose()?,
        })
    }
}

impl transformers::ForeignTryFrom<AuthenticationType> for payments_grpc::AuthenticationType {
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(auth_type: AuthenticationType) -> Result<Self, Self::Error> {
        match auth_type {
            AuthenticationType::ThreeDs => Ok(Self::ThreeDs),
            AuthenticationType::NoThreeDs => Ok(Self::NoThreeDs),
        }
    }
}

impl transformers::ForeignTryFrom<router_request_types::CompleteAuthorizeRedirectResponse>
    for payments_grpc::RedirectionResponse
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        domain_redirect_response: router_request_types::CompleteAuthorizeRedirectResponse,
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            params: domain_redirect_response
                .params
                .map(|params| params.expose()),
            payload: domain_redirect_response
                .payload
                .as_ref()
                .and_then(|val| {
                    let exposed_val = val.clone().expose();
                    exposed_val.as_object().cloned()
                })
                .map(|map| {
                    map.into_iter()
                        .filter_map(|(k, v)| v.as_str().map(|s| (k, s.to_string())))
                        .collect::<HashMap<String, String>>()
                })
                .unwrap_or_default(),
        })
    }
}

impl transformers::ForeignTryFrom<router_request_types::BrowserInformation>
    for payments_grpc::BrowserInformation
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        browser_info: router_request_types::BrowserInformation,
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            color_depth: browser_info.color_depth.map(|v| v.into()),
            challenge_window_size: None,
            java_enabled: browser_info.java_enabled,
            java_script_enabled: browser_info.java_script_enabled,
            language: browser_info.language,
            screen_height: browser_info.screen_height,
            screen_width: browser_info.screen_width,
            ip_address: browser_info.ip_address.map(|ip| ip.to_string()),
            accept_header: browser_info.accept_header,
            user_agent: browser_info.user_agent,
            os_type: browser_info.os_type,
            os_version: browser_info.os_version,
            device_model: browser_info.device_model,
            accept_language: browser_info.accept_language,
            time_zone_offset_minutes: browser_info.time_zone,
            referer: browser_info.referer,
        })
    }
}

impl transformers::ForeignTryFrom<storage_enums::CaptureMethod> for payments_grpc::CaptureMethod {
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(capture_method: storage_enums::CaptureMethod) -> Result<Self, Self::Error> {
        match capture_method {
            common_enums::CaptureMethod::Automatic => Ok(Self::Automatic),
            common_enums::CaptureMethod::Manual => Ok(Self::Manual),
            common_enums::CaptureMethod::ManualMultiple => Ok(Self::ManualMultiple),
            common_enums::CaptureMethod::Scheduled => Ok(Self::Scheduled),
            common_enums::CaptureMethod::SequentialAutomatic => Ok(Self::SequentialAutomatic),
        }
    }
}

impl transformers::ForeignTryFrom<common_enums::BankNames> for payments_grpc::BankNames {
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(bank_name: common_enums::BankNames) -> Result<Self, Self::Error> {
        match bank_name {
            common_enums::BankNames::AmericanExpress => Ok(Self::AmericanExpress),
            common_enums::BankNames::AffinBank => Ok(Self::AffinBank),
            common_enums::BankNames::AgroBank => Ok(Self::AgroBank),
            common_enums::BankNames::AllianceBank => Ok(Self::AllianceBank),
            common_enums::BankNames::AmBank => Ok(Self::AmBank),
            common_enums::BankNames::BankOfAmerica => Ok(Self::BankOfAmerica),
            common_enums::BankNames::BankOfChina => Ok(Self::BankOfChina),
            common_enums::BankNames::BankIslam => Ok(Self::BankIslam),
            common_enums::BankNames::BankMuamalat => Ok(Self::BankMuamalat),
            common_enums::BankNames::BankRakyat => Ok(Self::BankRakyat),
            common_enums::BankNames::BankSimpananNasional => Ok(Self::BankSimpananNasional),
            common_enums::BankNames::Barclays => Ok(Self::Barclays),
            common_enums::BankNames::BlikPSP => Ok(Self::BlikPsp),
            common_enums::BankNames::CapitalOne => Ok(Self::CapitalOne),
            common_enums::BankNames::Chase => Ok(Self::Chase),
            common_enums::BankNames::Citi => Ok(Self::Citi),
            common_enums::BankNames::CimbBank => Ok(Self::CimbBank),
            common_enums::BankNames::Discover => Ok(Self::Discover),
            common_enums::BankNames::NavyFederalCreditUnion => Ok(Self::NavyFederalCreditUnion),
            common_enums::BankNames::PentagonFederalCreditUnion => {
                Ok(Self::PentagonFederalCreditUnion)
            }
            common_enums::BankNames::SynchronyBank => Ok(Self::SynchronyBank),
            common_enums::BankNames::WellsFargo => Ok(Self::WellsFargo),
            common_enums::BankNames::AbnAmro => Ok(Self::AbnAmro),
            common_enums::BankNames::AsnBank => Ok(Self::AsnBank),
            common_enums::BankNames::Bunq => Ok(Self::Bunq),
            common_enums::BankNames::Handelsbanken => Ok(Self::Handelsbanken),
            common_enums::BankNames::HongLeongBank => Ok(Self::HongLeongBank),
            common_enums::BankNames::HsbcBank => Ok(Self::HsbcBank),
            common_enums::BankNames::Ing => Ok(Self::Ing),
            common_enums::BankNames::Knab => Ok(Self::Knab),
            common_enums::BankNames::KuwaitFinanceHouse => Ok(Self::KuwaitFinanceHouse),
            common_enums::BankNames::Moneyou => Ok(Self::Moneyou),
            common_enums::BankNames::Rabobank => Ok(Self::Rabobank),
            common_enums::BankNames::Regiobank => Ok(Self::Regiobank),
            common_enums::BankNames::Revolut => Ok(Self::Revolut),
            common_enums::BankNames::SnsBank => Ok(Self::SnsBank),
            common_enums::BankNames::TriodosBank => Ok(Self::TriodosBank),
            common_enums::BankNames::VanLanschot => Ok(Self::VanLanschot),
            common_enums::BankNames::ArzteUndApothekerBank => Ok(Self::ArzteUndApothekerBank),
            common_enums::BankNames::AustrianAnadiBankAg => Ok(Self::AustrianAnadiBankAg),
            common_enums::BankNames::BankAustria => Ok(Self::BankAustria),
            common_enums::BankNames::Bank99Ag => Ok(Self::Bank99Ag),
            common_enums::BankNames::BankhausCarlSpangler => Ok(Self::BankhausCarlSpangler),
            common_enums::BankNames::BankhausSchelhammerUndSchatteraAg => {
                Ok(Self::BankhausSchelhammerUndSchatteraAg)
            }
            common_enums::BankNames::BankMillennium => Ok(Self::BankMillennium),
            common_enums::BankNames::BankPEKAOSA => Ok(Self::BankPekaoSa),
            common_enums::BankNames::BawagPskAg => Ok(Self::BawagPskAg),
            common_enums::BankNames::BksBankAg => Ok(Self::BksBankAg),
            common_enums::BankNames::BrullKallmusBankAg => Ok(Self::BrullKallmusBankAg),
            common_enums::BankNames::BtvVierLanderBank => Ok(Self::BtvVierLanderBank),
            common_enums::BankNames::CapitalBankGraweGruppeAg => Ok(Self::CapitalBankGraweGruppeAg),
            common_enums::BankNames::CeskaSporitelna => Ok(Self::CeskaSporitelna),
            common_enums::BankNames::Dolomitenbank => Ok(Self::Dolomitenbank),
            common_enums::BankNames::EasybankAg => Ok(Self::EasybankAg),
            common_enums::BankNames::EPlatbyVUB => Ok(Self::EPlatbyVub),
            common_enums::BankNames::ErsteBankUndSparkassen => Ok(Self::ErsteBankUndSparkassen),
            common_enums::BankNames::FrieslandBank => Ok(Self::FrieslandBank),
            common_enums::BankNames::HypoAlpeadriabankInternationalAg => {
                Ok(Self::HypoAlpeadriabankInternationalAg)
            }
            common_enums::BankNames::HypoNoeLbFurNiederosterreichUWien => {
                Ok(Self::HypoNoeLbFurNiederosterreichUWien)
            }
            common_enums::BankNames::HypoOberosterreichSalzburgSteiermark => {
                Ok(Self::HypoOberosterreichSalzburgSteiermark)
            }
            common_enums::BankNames::HypoTirolBankAg => Ok(Self::HypoTirolBankAg),
            common_enums::BankNames::HypoVorarlbergBankAg => Ok(Self::HypoVorarlbergBankAg),
            common_enums::BankNames::HypoBankBurgenlandAktiengesellschaft => {
                Ok(Self::HypoBankBurgenlandAktiengesellschaft)
            }
            common_enums::BankNames::KomercniBanka => Ok(Self::KomercniBanka),
            common_enums::BankNames::MBank => Ok(Self::MBank),
            common_enums::BankNames::MarchfelderBank => Ok(Self::MarchfelderBank),
            common_enums::BankNames::Maybank => Ok(Self::Maybank),
            common_enums::BankNames::OberbankAg => Ok(Self::OberbankAg),
            common_enums::BankNames::OsterreichischeArzteUndApothekerbank => {
                Ok(Self::OsterreichischeArzteUndApothekerbank)
            }
            common_enums::BankNames::OcbcBank => Ok(Self::OcbcBank),
            common_enums::BankNames::PayWithING => Ok(Self::PayWithIng),
            common_enums::BankNames::PlaceZIPKO => Ok(Self::PlaceZipko),
            common_enums::BankNames::PlatnoscOnlineKartaPlatnicza => {
                Ok(Self::PlatnoscOnlineKartaPlatnicza)
            }
            common_enums::BankNames::PosojilnicaBankEGen => Ok(Self::PosojilnicaBankEGen),
            common_enums::BankNames::PostovaBanka => Ok(Self::PostovaBanka),
            common_enums::BankNames::PublicBank => Ok(Self::PublicBank),
            common_enums::BankNames::RaiffeisenBankengruppeOsterreich => {
                Ok(Self::RaiffeisenBankengruppeOsterreich)
            }
            common_enums::BankNames::RhbBank => Ok(Self::RhbBank),
            common_enums::BankNames::SchelhammerCapitalBankAg => Ok(Self::SchelhammerCapitalBankAg),
            common_enums::BankNames::StandardCharteredBank => Ok(Self::StandardCharteredBank),
            common_enums::BankNames::SchoellerbankAg => Ok(Self::SchoellerbankAg),
            common_enums::BankNames::SpardaBankWien => Ok(Self::SpardaBankWien),
            common_enums::BankNames::SporoPay => Ok(Self::SporoPay),
            common_enums::BankNames::SantanderPrzelew24 => Ok(Self::SantanderPrzelew24),
            common_enums::BankNames::TatraPay => Ok(Self::TatraPay),
            common_enums::BankNames::Viamo => Ok(Self::Viamo),
            common_enums::BankNames::VolksbankGruppe => Ok(Self::VolksbankGruppe),
            common_enums::BankNames::VolkskreditbankAg => Ok(Self::VolkskreditbankAg),
            common_enums::BankNames::VrBankBraunau => Ok(Self::VrBankBraunau),
            common_enums::BankNames::UobBank => Ok(Self::UobBank),
            common_enums::BankNames::PayWithAliorBank => Ok(Self::PayWithAliorBank),
            common_enums::BankNames::BankiSpoldzielcze => Ok(Self::BankiSpoldzielcze),
            common_enums::BankNames::PayWithInteligo => Ok(Self::PayWithInteligo),
            common_enums::BankNames::BNPParibasPoland => Ok(Self::BnpParibasPoland),
            common_enums::BankNames::BankNowySA => Ok(Self::BankNowySa),
            common_enums::BankNames::CreditAgricole => Ok(Self::CreditAgricole),
            common_enums::BankNames::PayWithBOS => Ok(Self::PayWithBos),
            common_enums::BankNames::PayWithCitiHandlowy => Ok(Self::PayWithCitiHandlowy),
            common_enums::BankNames::PayWithPlusBank => Ok(Self::PayWithPlusBank),
            common_enums::BankNames::ToyotaBank => Ok(Self::ToyotaBank),
            common_enums::BankNames::VeloBank => Ok(Self::VeloBank),
            common_enums::BankNames::ETransferPocztowy24 => Ok(Self::ETransferPocztowy24),
            common_enums::BankNames::PlusBank => Ok(Self::PlusBank),
            common_enums::BankNames::EtransferPocztowy24 => Ok(Self::ETransferPocztowy24),
            common_enums::BankNames::BankiSpbdzielcze => Ok(Self::BankiSpbdzielcze),
            common_enums::BankNames::BankNowyBfgSa => Ok(Self::BankNowyBfgSa),
            common_enums::BankNames::GetinBank => Ok(Self::GetinBank),
            common_enums::BankNames::Blik => Ok(Self::BlikPoland),
            common_enums::BankNames::NoblePay => Ok(Self::NoblePay),
            common_enums::BankNames::IdeaBank => Ok(Self::IdeaBank),
            common_enums::BankNames::EnveloBank => Ok(Self::EnveloBank),
            common_enums::BankNames::NestPrzelew => Ok(Self::NestPrzelew),
            common_enums::BankNames::MbankMtransfer => Ok(Self::MbankMtransfer),
            common_enums::BankNames::Inteligo => Ok(Self::Inteligo),
            common_enums::BankNames::PbacZIpko => Ok(Self::PbacZIpko),
            common_enums::BankNames::BnpParibas => Ok(Self::BnpParibas),
            common_enums::BankNames::BankPekaoSa => Ok(Self::BankPekaoSa),
            common_enums::BankNames::VolkswagenBank => Ok(Self::VolkswagenBank),
            common_enums::BankNames::AliorBank => Ok(Self::AliorBank),
            common_enums::BankNames::Boz => Ok(Self::Boz),
            common_enums::BankNames::BangkokBank => Ok(Self::BangkokBank),
            common_enums::BankNames::KrungsriBank => Ok(Self::KrungsriBank),
            common_enums::BankNames::KrungThaiBank => Ok(Self::KrungThaiBank),
            common_enums::BankNames::TheSiamCommercialBank => Ok(Self::TheSiamCommercialBank),
            common_enums::BankNames::KasikornBank => Ok(Self::KasikornBank),
            common_enums::BankNames::OpenBankSuccess => Ok(Self::OpenBankSuccess),
            common_enums::BankNames::OpenBankFailure => Ok(Self::OpenBankFailure),
            common_enums::BankNames::OpenBankCancelled => Ok(Self::OpenBankCancelled),
            common_enums::BankNames::Aib => Ok(Self::Aib),
            common_enums::BankNames::BankOfScotland => Ok(Self::BankOfScotland),
            common_enums::BankNames::DanskeBank => Ok(Self::DanskeBank),
            common_enums::BankNames::FirstDirect => Ok(Self::FirstDirect),
            common_enums::BankNames::FirstTrust => Ok(Self::FirstTrust),
            common_enums::BankNames::Halifax => Ok(Self::Halifax),
            common_enums::BankNames::Lloyds => Ok(Self::Lloyds),
            common_enums::BankNames::Monzo => Ok(Self::Monzo),
            common_enums::BankNames::NatWest => Ok(Self::NatWest),
            common_enums::BankNames::NationwideBank => Ok(Self::NationwideBank),
            common_enums::BankNames::RoyalBankOfScotland => Ok(Self::RoyalBankOfScotland),
            common_enums::BankNames::Starling => Ok(Self::Starling),
            common_enums::BankNames::TsbBank => Ok(Self::TsbBank),
            common_enums::BankNames::TescoBank => Ok(Self::TescoBank),
            common_enums::BankNames::UlsterBank => Ok(Self::UlsterBank),
            common_enums::BankNames::Yoursafe => Ok(Self::Yoursafe),
            common_enums::BankNames::N26 => Ok(Self::N26),
            common_enums::BankNames::NationaleNederlanden => Ok(Self::NationaleNederlanden),
            common_enums::BankNames::Absa => Ok(Self::Absa),
            common_enums::BankNames::PostBank => Ok(Self::PostBank),
            common_enums::BankNames::AibBusiness => Ok(Self::AibBusiness),
            common_enums::BankNames::Aktia => Ok(Self::Aktia),
            common_enums::BankNames::Alandsbanken => Ok(Self::Alandsbanken),
            common_enums::BankNames::AllianzBankFinancialAdvisorsSpa => {
                Ok(Self::AllianzBankFinancialAdvisorsSpa)
            }
            common_enums::BankNames::AllianzBanque => Ok(Self::AllianzBanque),
            common_enums::BankNames::AlliedIrishBank => Ok(Self::AlliedIrishBank),
            common_enums::BankNames::AlliedIrishBankCorporate => Ok(Self::AlliedIrishBankCorporate),
            common_enums::BankNames::AltoAdige => Ok(Self::AltoAdige),
            common_enums::BankNames::AltoAdigeBancaSuedtirolBank => {
                Ok(Self::AltoAdigeBancaSuedtirolBank)
            }
            common_enums::BankNames::Argenta => Ok(Self::Argenta),
            common_enums::BankNames::ArkeaBanqueEntreprisesEtInstitutionnels => {
                Ok(Self::ArkeaBanqueEntreprisesEtInstitutionnels)
            }
            common_enums::BankNames::ArkeaBanquePrivee => Ok(Self::ArkeaBanquePrivee),
            common_enums::BankNames::AxaBanque => Ok(Self::AxaBanque),
            common_enums::BankNames::Banca360CreditoCooperativoFvg => {
                Ok(Self::Banca360CreditoCooperativoFvg)
            }
            common_enums::BankNames::BancaAdriaColliEuganei => Ok(Self::BancaAdriaColliEuganei),
            common_enums::BankNames::BancaAgricolaPopolareDiRagusa => {
                Ok(Self::BancaAgricolaPopolareDiRagusa)
            }
            common_enums::BankNames::BancaAlpiMarittimeCcCarru => {
                Ok(Self::BancaAlpiMarittimeCcCarru)
            }
            common_enums::BankNames::BancaAltaToscana => Ok(Self::BancaAltaToscana),
            common_enums::BankNames::BancaAnnia => Ok(Self::BancaAnnia),
            common_enums::BankNames::BancaCentroEmilia => Ok(Self::BancaCentroEmilia),
            common_enums::BankNames::BancaCentroLazio => Ok(Self::BancaCentroLazio),
            common_enums::BankNames::BancaCentroToscanaUmbria => Ok(Self::BancaCentroToscanaUmbria),
            common_enums::BankNames::BancaCentropadana => Ok(Self::BancaCentropadana),
            common_enums::BankNames::BancaCesarePonti => Ok(Self::BancaCesarePonti),
            common_enums::BankNames::BancaDelCatanzarese => Ok(Self::BancaDelCatanzarese),
            common_enums::BankNames::BancaDelCilentoDiSassanoEV => {
                Ok(Self::BancaDelCilentoDiSassanoEv)
            }
            common_enums::BankNames::BancaDelPiceno => Ok(Self::BancaDelPiceno),
            common_enums::BankNames::BancaDelPiemonte => Ok(Self::BancaDelPiemonte),
            common_enums::BankNames::BancaDelTerritorioLombardo => {
                Ok(Self::BancaDelTerritorioLombardo)
            }
            common_enums::BankNames::BancaDelVenetoCentrale => Ok(Self::BancaDelVenetoCentrale),
            common_enums::BankNames::BancaDellaMarcaCredcooperativo => {
                Ok(Self::BancaDellaMarcaCredcooperativo)
            }
            common_enums::BankNames::BancaDelleTerreVenete => Ok(Self::BancaDelleTerreVenete),
            common_enums::BankNames::BancaDiAlbaCreditoCooperativo => {
                Ok(Self::BancaDiAlbaCreditoCooperativo)
            }
            common_enums::BankNames::BancaDiAnghiariEStiaCc => Ok(Self::BancaDiAnghiariEStiaCc),
            common_enums::BankNames::BancaDiBologna => Ok(Self::BancaDiBologna),
            common_enums::BankNames::BancaDiCaraglio => Ok(Self::BancaDiCaraglio),
            common_enums::BankNames::BancaDiCreditoPopolareScpa => {
                Ok(Self::BancaDiCreditoPopolareScpa)
            }
            common_enums::BankNames::BancaDiImolaSpa => Ok(Self::BancaDiImolaSpa),
            common_enums::BankNames::BancaDiPesaro => Ok(Self::BancaDiPesaro),
            common_enums::BankNames::BancaDiPesciaECascina => Ok(Self::BancaDiPesciaECascina),
            common_enums::BankNames::BancaDiPiacenzaScpa => Ok(Self::BancaDiPiacenzaScpa),
            common_enums::BankNames::BancaDiTarantoBcc => Ok(Self::BancaDiTarantoBcc),
            common_enums::BankNames::BancaDiUdineCreditoCoop => Ok(Self::BancaDiUdineCreditoCoop),
            common_enums::BankNames::BancaDonRizzo => Ok(Self::BancaDonRizzo),
            common_enums::BankNames::BancaFideuram => Ok(Self::BancaFideuram),
            common_enums::BankNames::BancaFinnatEuramericaSpa => Ok(Self::BancaFinnatEuramericaSpa),
            common_enums::BankNames::BancaGeneraliSpa => Ok(Self::BancaGeneraliSpa),
            common_enums::BankNames::BancaLazioNord => Ok(Self::BancaLazioNord),
            common_enums::BankNames::BancaMalatestiana => Ok(Self::BancaMalatestiana),
            common_enums::BankNames::BancaMonteDeiPaschiDiSiena => {
                Ok(Self::BancaMonteDeiPaschiDiSiena)
            }
            common_enums::BankNames::BancaPassadore => Ok(Self::BancaPassadore),
            common_enums::BankNames::BancaPatavina => Ok(Self::BancaPatavina),
            common_enums::BankNames::BancaPatrimoniSella => Ok(Self::BancaPatrimoniSella),
            common_enums::BankNames::BancaPerIlTrentinoaltoadige => {
                Ok(Self::BancaPerIlTrentinoaltoadige)
            }
            common_enums::BankNames::BancaPopolareDelLazioScpa => {
                Ok(Self::BancaPopolareDelLazioScpa)
            }
            common_enums::BankNames::BancaPopolareDellAltoAdige => {
                Ok(Self::BancaPopolareDellAltoAdige)
            }
            common_enums::BankNames::BancaPopolareDiSondrio => Ok(Self::BancaPopolareDiSondrio),
            common_enums::BankNames::BancaPopolarePugliese => Ok(Self::BancaPopolarePugliese),
            common_enums::BankNames::BancaPopolareValconcaScpa => {
                Ok(Self::BancaPopolareValconcaScpa)
            }
            common_enums::BankNames::BancaSanFrancescoCreditoCoop => {
                Ok(Self::BancaSanFrancescoCreditoCoop)
            }
            common_enums::BankNames::BancaSella => Ok(Self::BancaSella),
            common_enums::BankNames::BancaSistemaSpa => Ok(Self::BancaSistemaSpa),
            common_enums::BankNames::BancaSviluppoCooperazCredito => {
                Ok(Self::BancaSviluppoCooperazCredito)
            }
            common_enums::BankNames::BancaTema => Ok(Self::BancaTema),
            common_enums::BankNames::BancaTerreEtruscheEDiMaremma => {
                Ok(Self::BancaTerreEtruscheEDiMaremma)
            }
            common_enums::BankNames::BancaTerritoriDelMonviso => Ok(Self::BancaTerritoriDelMonviso),
            common_enums::BankNames::BancaValsabbina => Ok(Self::BancaValsabbina),
            common_enums::BankNames::BancaVeroneseCcDiConcamarise => {
                Ok(Self::BancaVeroneseCcDiConcamarise)
            }
            common_enums::BankNames::BancoAzzoaglio => Ok(Self::BancoAzzoaglio),
            common_enums::BankNames::BancoBpmSpaServizioWebank => {
                Ok(Self::BancoBpmSpaServizioWebank)
            }
            common_enums::BankNames::BancoBpmSpaServizioYouweb => {
                Ok(Self::BancoBpmSpaServizioYouweb)
            }
            common_enums::BankNames::BancoBpmSpaYoubusinessWeb => {
                Ok(Self::BancoBpmSpaYoubusinessWeb)
            }
            common_enums::BankNames::BancoBpmWeBank => Ok(Self::BancoBpmWeBank),
            common_enums::BankNames::BancoBpmYouWeb => Ok(Self::BancoBpmYouWeb),
            common_enums::BankNames::BancoDeSabadell => Ok(Self::BancoDeSabadell),
            common_enums::BankNames::BancoDesioBrianza => Ok(Self::BancoDesioBrianza),
            common_enums::BankNames::BancoDiSardegna => Ok(Self::BancoDiSardegna),
            common_enums::BankNames::BancoMarchigiano => Ok(Self::BancoMarchigiano),
            common_enums::BankNames::BancoPosta => Ok(Self::BancoPosta),
            common_enums::BankNames::BancoSantander => Ok(Self::BancoSantander),
            common_enums::BankNames::BankOfIreland => Ok(Self::BankOfIreland),
            common_enums::BankNames::BankOfIrelandBusiness => Ok(Self::BankOfIrelandBusiness),
            common_enums::BankNames::BankOfIrelandUk => Ok(Self::BankOfIrelandUk),
            common_enums::BankNames::BankOfScotlandBusiness => Ok(Self::BankOfScotlandBusiness),
            common_enums::BankNames::Bankinter => Ok(Self::Bankinter),
            common_enums::BankNames::BanqueDeSavoie => Ok(Self::BanqueDeSavoie),
            common_enums::BankNames::BanquePopulaire => Ok(Self::BanquePopulaire),
            common_enums::BankNames::Barclaycard => Ok(Self::Barclaycard),
            common_enums::BankNames::BarclaysBusiness => Ok(Self::BarclaysBusiness),
            common_enums::BankNames::BawagPsk => Ok(Self::BawagPsk),
            common_enums::BankNames::Bbva => Ok(Self::Bbva),
            common_enums::BankNames::BccAbruzzeseCappelleSulTavo => {
                Ok(Self::BccAbruzzeseCappelleSulTavo)
            }
            common_enums::BankNames::BccAbruzziEMolise => Ok(Self::BccAbruzziEMolise),
            common_enums::BankNames::BccAdriaticoTeramano => Ok(Self::BccAdriaticoTeramano),
            common_enums::BankNames::BccAgroBresciano => Ok(Self::BccAgroBresciano),
            common_enums::BankNames::BccAgroPontino => Ok(Self::BccAgroPontino),
            common_enums::BankNames::BccAlberobelloSammicheleMonopoli => {
                Ok(Self::BccAlberobelloSammicheleMonopoli)
            }
            common_enums::BankNames::BccAltoTirrenoDellaCalabria => {
                Ok(Self::BccAltoTirrenoDellaCalabria)
            }
            common_enums::BankNames::BccAnagni => Ok(Self::BccAnagni),
            common_enums::BankNames::BccBasilicata => Ok(Self::BccBasilicata),
            common_enums::BankNames::BccBellegra => Ok(Self::BccBellegra),
            common_enums::BankNames::BccBrescia => Ok(Self::BccBrescia),
            common_enums::BankNames::BccBrianzaELaghi => Ok(Self::BccBrianzaELaghi),
            common_enums::BankNames::BccCampaniaCentro => Ok(Self::BccCampaniaCentro),
            common_enums::BankNames::BccCapaccioPaestum => Ok(Self::BccCapaccioPaestum),
            common_enums::BankNames::BccCastelliRomaniETuscolo => {
                Ok(Self::BccCastelliRomaniETuscolo)
            }
            common_enums::BankNames::BccCentroCalabria => Ok(Self::BccCentroCalabria),
            common_enums::BankNames::BccConversano => Ok(Self::BccConversano),
            common_enums::BankNames::BccDegliUliviTerraDiBari => Ok(Self::BccDegliUliviTerraDiBari),
            common_enums::BankNames::BccDeiCastelliEDegliIblei => {
                Ok(Self::BccDeiCastelliEDegliIblei)
            }
            common_enums::BankNames::BccDeiColliAlbani => Ok(Self::BccDeiColliAlbani),
            common_enums::BankNames::BccDelCirceoEPrivernate => Ok(Self::BccDelCirceoEPrivernate),
            common_enums::BankNames::BccDelGarda => Ok(Self::BccDelGarda),
            common_enums::BankNames::BccDelMetauro => Ok(Self::BccDelMetauro),
            common_enums::BankNames::BccDelVelino => Ok(Self::BccDelVelino),
            common_enums::BankNames::BccDellAltaMurgia => Ok(Self::BccDellAltaMurgia),
            common_enums::BankNames::BccDellaProvinciaRomana => Ok(Self::BccDellaProvinciaRomana),
            common_enums::BankNames::BccDellaRomagnaOccidentale => {
                Ok(Self::BccDellaRomagnaOccidentale)
            }
            common_enums::BankNames::BccDelleMadonie => Ok(Self::BccDelleMadonie),
            common_enums::BankNames::BccDiAltofonteECaccamo => Ok(Self::BccDiAltofonteECaccamo),
            common_enums::BankNames::BccDiAquara => Ok(Self::BccDiAquara),
            common_enums::BankNames::BccDiArborea => Ok(Self::BccDiArborea),
            common_enums::BankNames::BccDiBari => Ok(Self::BccDiBari),
            common_enums::BankNames::BccDiBarlassina => Ok(Self::BccDiBarlassina),
            common_enums::BankNames::BccDiBeneVagienna => Ok(Self::BccDiBeneVagienna),
            common_enums::BankNames::BccDiBinasco => Ok(Self::BccDiBinasco),
            common_enums::BankNames::BccDiBuccinoEComuniCilentani => {
                Ok(Self::BccDiBuccinoEComuniCilentani)
            }
            common_enums::BankNames::BccDiBustoGarolfoEBuguggiate => {
                Ok(Self::BccDiBustoGarolfoEBuguggiate)
            }
            common_enums::BankNames::BccDiCagliari => Ok(Self::BccDiCagliari),
            common_enums::BankNames::BccDiCanosaLoconia => Ok(Self::BccDiCanosaLoconia),
            common_enums::BankNames::BccDiCaravaggio => Ok(Self::BccDiCaravaggio),
            common_enums::BankNames::BccDiCassanoDelleMurgeETolve => {
                Ok(Self::BccDiCassanoDelleMurgeETolve)
            }
            common_enums::BankNames::BccDiCherasco => Ok(Self::BccDiCherasco),
            common_enums::BankNames::BccDiFilottrano => Ok(Self::BccDiFilottrano),
            common_enums::BankNames::BccDiFlumeri => Ok(Self::BccDiFlumeri),
            common_enums::BankNames::BccDiGambatesa => Ok(Self::BccDiGambatesa),
            common_enums::BankNames::BccDiGaudianoDiLavello => Ok(Self::BccDiGaudianoDiLavello),
            common_enums::BankNames::BccDiLeverano => Ok(Self::BccDiLeverano),
            common_enums::BankNames::BccDiLocorotondo => Ok(Self::BccDiLocorotondo),
            common_enums::BankNames::BccDiMontepaone => Ok(Self::BccDiMontepaone),
            common_enums::BankNames::BccDiNapoli => Ok(Self::BccDiNapoli),
            common_enums::BankNames::BccDiOstraEMorroDAlba => Ok(Self::BccDiOstraEMorroDAlba),
            common_enums::BankNames::BccDiOstuni => Ok(Self::BccDiOstuni),
            common_enums::BankNames::BccDiPachino => Ok(Self::BccDiPachino),
            common_enums::BankNames::BccDiPergolaECorinaldo => Ok(Self::BccDiPergolaECorinaldo),
            common_enums::BankNames::BccDiPianfeiERoccaDeBaldi => {
                Ok(Self::BccDiPianfeiERoccaDeBaldi)
            }
            common_enums::BankNames::BccDiPontassieve => Ok(Self::BccDiPontassieve),
            common_enums::BankNames::BccDiRecanatiEColmurano => Ok(Self::BccDiRecanatiEColmurano),
            common_enums::BankNames::BccDiRoma => Ok(Self::BccDiRoma),
            common_enums::BankNames::BccDiSanGiovanniRotondo => Ok(Self::BccDiSanGiovanniRotondo),
            common_enums::BankNames::BccDiSanMarzanoDiSanGiuseppe => {
                Ok(Self::BccDiSanMarzanoDiSanGiuseppe)
            }
            common_enums::BankNames::BccDiSanteramoInColle => Ok(Self::BccDiSanteramoInColle),
            common_enums::BankNames::BccDiSarsina => Ok(Self::BccDiSarsina),
            common_enums::BankNames::BccDiScafatiECetara => Ok(Self::BccDiScafatiECetara),
            common_enums::BankNames::BccDiSmarcoDeiCavoti => Ok(Self::BccDiSmarcoDeiCavoti),
            common_enums::BankNames::BccDiSpelloEDelVelino => Ok(Self::BccDiSpelloEDelVelino),
            common_enums::BankNames::BccDiTerraDOtranto => Ok(Self::BccDiTerraDOtranto),
            common_enums::BankNames::BccFelsinea => Ok(Self::BccFelsinea),
            common_enums::BankNames::BccGTonioloDiSanCataldo => Ok(Self::BccGTonioloDiSanCataldo),
            common_enums::BankNames::BccGranSassoDItalia => Ok(Self::BccGranSassoDItalia),
            common_enums::BankNames::BccLaRiscossaDiRegalbuto => Ok(Self::BccLaRiscossaDiRegalbuto),
            common_enums::BankNames::BccLodi => Ok(Self::BccLodi),
            common_enums::BankNames::BccMilano => Ok(Self::BccMilano),
            common_enums::BankNames::BccMontePruno => Ok(Self::BccMontePruno),
            common_enums::BankNames::BccNettuno => Ok(Self::BccNettuno),
            common_enums::BankNames::BccOglioESerio => Ok(Self::BccOglioESerio),
            common_enums::BankNames::BccPordenoneseEMonsile => Ok(Self::BccPordenoneseEMonsile),
            common_enums::BankNames::BccPratolaPeligna => Ok(Self::BccPratolaPeligna),
            common_enums::BankNames::BccPrealpiSanBiagio => Ok(Self::BccPrealpiSanBiagio),
            common_enums::BankNames::BccRavennaForliImola => Ok(Self::BccRavennaForliImola),
            common_enums::BankNames::BccSanGiuseppeDiMussomeli => {
                Ok(Self::BccSanGiuseppeDiMussomeli)
            }
            common_enums::BankNames::BccTerraDiLavoro => Ok(Self::BccTerraDiLavoro),
            common_enums::BankNames::BccTriuggioValleDelLambro => {
                Ok(Self::BccTriuggioValleDelLambro)
            }
            common_enums::BankNames::BccValdarnoFiorentino => Ok(Self::BccValdarnoFiorentino),
            common_enums::BankNames::BccValdostana => Ok(Self::BccValdostana),
            common_enums::BankNames::BccValleDelTorto => Ok(Self::BccValleDelTorto),
            common_enums::BankNames::BccVeneta => Ok(Self::BccVeneta),
            common_enums::BankNames::BccVeneziaGiulia => Ok(Self::BccVeneziaGiulia),
            common_enums::BankNames::BccVersiliaLunigianaEGarfagnana => {
                Ok(Self::BccVersiliaLunigianaEGarfagnana)
            }
            common_enums::BankNames::BccVicentinoPojanaMaggiore => {
                Ok(Self::BccVicentinoPojanaMaggiore)
            }
            common_enums::BankNames::Belfius => Ok(Self::Belfius),
            common_enums::BankNames::Beobank => Ok(Self::Beobank),
            common_enums::BankNames::BiBanca => Ok(Self::BiBanca),
            common_enums::BankNames::BluBancaSpa => Ok(Self::BluBancaSpa),
            common_enums::BankNames::Bnl => Ok(Self::Bnl),
            common_enums::BankNames::BnpParibasFortis => Ok(Self::BnpParibasFortis),
            common_enums::BankNames::BoursoBank => Ok(Self::BoursoBank),
            common_enums::BankNames::Bozen => Ok(Self::Bozen),
            common_enums::BankNames::Bpe => Ok(Self::Bpe),
            common_enums::BankNames::BperBanca => Ok(Self::BperBanca),
            common_enums::BankNames::BvrBancaBancheVeneteRiunite => {
                Ok(Self::BvrBancaBancheVeneteRiunite)
            }
            common_enums::BankNames::CaisseDEpargne => Ok(Self::CaisseDEpargne),
            common_enums::BankNames::Caixa => Ok(Self::Caixa),
            common_enums::BankNames::CajaRural => Ok(Self::CajaRural),
            common_enums::BankNames::Cajamar => Ok(Self::Cajamar),
            common_enums::BankNames::CassaCentraleBanca => Ok(Self::CassaCentraleBanca),
            common_enums::BankNames::CassaDiRisparmioDiBolzano => {
                Ok(Self::CassaDiRisparmioDiBolzano)
            }
            common_enums::BankNames::CassaDiRisparmioDiFermoSpa => {
                Ok(Self::CassaDiRisparmioDiFermoSpa)
            }
            common_enums::BankNames::CassaDiRisparmioDiSavigliano => {
                Ok(Self::CassaDiRisparmioDiSavigliano)
            }
            common_enums::BankNames::CassaPadana => Ok(Self::CassaPadana),
            common_enums::BankNames::CassaRuraleAltaValsugana => Ok(Self::CassaRuraleAltaValsugana),
            common_enums::BankNames::CassaRuraleAltoGardaRovereto => {
                Ok(Self::CassaRuraleAltoGardaRovereto)
            }
            common_enums::BankNames::CassaRuraleDiLedro => Ok(Self::CassaRuraleDiLedro),
            common_enums::BankNames::CassaRuraleDiTreviglio => Ok(Self::CassaRuraleDiTreviglio),
            common_enums::BankNames::CassaRuraleFvg => Ok(Self::CassaRuraleFvg),
            common_enums::BankNames::CassaRuraleRenon => Ok(Self::CassaRuraleRenon),
            common_enums::BankNames::CassaRuraleValDiFiemme => Ok(Self::CassaRuraleValDiFiemme),
            common_enums::BankNames::CassaRuraleValDiSole => Ok(Self::CassaRuraleValDiSole),
            common_enums::BankNames::CassaRuraleVallagarina => Ok(Self::CassaRuraleVallagarina),
            common_enums::BankNames::CassaRuraleValsuganaETesino => {
                Ok(Self::CassaRuraleValsuganaETesino)
            }
            common_enums::BankNames::CastagnetoBanca1910 => Ok(Self::CastagnetoBanca1910),
            common_enums::BankNames::CbcBanque => Ok(Self::CbcBanque),
            common_enums::BankNames::CentromarcaBanca => Ok(Self::CentromarcaBanca),
            common_enums::BankNames::ChiantibancaCreditoCooperativo => {
                Ok(Self::ChiantibancaCreditoCooperativo)
            }
            common_enums::BankNames::Cic => Ok(Self::Cic),
            common_enums::BankNames::ClydesdaleBank => Ok(Self::ClydesdaleBank),
            common_enums::BankNames::Comdirect => Ok(Self::Comdirect),
            common_enums::BankNames::Commerzbank => Ok(Self::Commerzbank),
            common_enums::BankNames::Cortinabanca => Ok(Self::Cortinabanca),
            common_enums::BankNames::Coutts => Ok(Self::Coutts),
            common_enums::BankNames::CrValDiNonRotalianaEGiovo => {
                Ok(Self::CrValDiNonRotalianaEGiovo)
            }
            common_enums::BankNames::CraBccDiCantu => Ok(Self::CraBccDiCantu),
            common_enums::BankNames::CraDiBorgoSanGiacomo => Ok(Self::CraDiBorgoSanGiacomo),
            common_enums::BankNames::CraDiBoves => Ok(Self::CraDiBoves),
            common_enums::BankNames::CraDiPaliano => Ok(Self::CraDiPaliano),
            common_enums::BankNames::Credem => Ok(Self::Credem),
            common_enums::BankNames::Credifriuli => Ok(Self::Credifriuli),
            common_enums::BankNames::CreditMutuel => Ok(Self::CreditMutuel),
            common_enums::BankNames::CreditMutuelDeBretagne => Ok(Self::CreditMutuelDeBretagne),
            common_enums::BankNames::CreditMutuelDuSudOuest => Ok(Self::CreditMutuelDuSudOuest),
            common_enums::BankNames::CreditoCooperativoAgrigentino => {
                Ok(Self::CreditoCooperativoAgrigentino)
            }
            common_enums::BankNames::CreditoCooperativoMediocrati => {
                Ok(Self::CreditoCooperativoMediocrati)
            }
            common_enums::BankNames::CreditoCooperativoRomagnolo => {
                Ok(Self::CreditoCooperativoRomagnolo)
            }
            common_enums::BankNames::CreditoDiRomagna => Ok(Self::CreditoDiRomagna),
            common_enums::BankNames::CreditoLombardoVeneto => Ok(Self::CreditoLombardoVeneto),
            common_enums::BankNames::DanskeBankBusiness => Ok(Self::DanskeBankBusiness),
            common_enums::BankNames::Desio => Ok(Self::Desio),
            common_enums::BankNames::DeutscheBank => Ok(Self::DeutscheBank),
            common_enums::BankNames::Dkb => Ok(Self::Dkb),
            common_enums::BankNames::EasyBank => Ok(Self::EasyBank),
            common_enums::BankNames::Ebs => Ok(Self::Ebs),
            common_enums::BankNames::EmilbancaCc => Ok(Self::EmilbancaCc),
            common_enums::BankNames::ErsteBank => Ok(Self::ErsteBank),
            common_enums::BankNames::EvoBanco => Ok(Self::EvoBanco),
            common_enums::BankNames::Fineco => Ok(Self::Fineco),
            common_enums::BankNames::Fintro => Ok(Self::Fintro),
            common_enums::BankNames::Fortuneo => Ok(Self::Fortuneo),
            common_enums::BankNames::FpbCassaDiFassaPrimieroBelluno => {
                Ok(Self::FpbCassaDiFassaPrimieroBelluno)
            }
            common_enums::BankNames::HelloBank => Ok(Self::HelloBank),
            common_enums::BankNames::Hsbc => Ok(Self::Hsbc),
            common_enums::BankNames::HsbcBusiness => Ok(Self::HsbcBusiness),
            common_enums::BankNames::Hype => Ok(Self::Hype),
            common_enums::BankNames::HypoVereinsbank => Ok(Self::HypoVereinsbank),
            common_enums::BankNames::Ibercaja => Ok(Self::Ibercaja),
            common_enums::BankNames::IccreaBancaSpa => Ok(Self::IccreaBancaSpa),
            common_enums::BankNames::Illimity => Ok(Self::Illimity),
            common_enums::BankNames::Imagin => Ok(Self::Imagin),
            common_enums::BankNames::ImprebancaSpa => Ok(Self::ImprebancaSpa),
            common_enums::BankNames::IntesaSanpaolo => Ok(Self::IntesaSanpaolo),
            common_enums::BankNames::IntesaSanpaoloInbiz => Ok(Self::IntesaSanpaoloInbiz),
            common_enums::BankNames::IntesaSanpaoloPrivateBankingSpa => {
                Ok(Self::IntesaSanpaoloPrivateBankingSpa)
            }
            common_enums::BankNames::Isybank => Ok(Self::Isybank),
            common_enums::BankNames::Kbc => Ok(Self::Kbc),
            common_enums::BankNames::KbcBrussels => Ok(Self::KbcBrussels),
            common_enums::BankNames::Kutxabank => Ok(Self::Kutxabank),
            common_enums::BankNames::LaBanquePostale => Ok(Self::LaBanquePostale),
            common_enums::BankNames::LaBanquePostaleBusiness => Ok(Self::LaBanquePostaleBusiness),
            common_enums::BankNames::LaCassaDiRavennaSpa => Ok(Self::LaCassaDiRavennaSpa),
            common_enums::BankNames::LaCassaRurale => Ok(Self::LaCassaRurale),
            common_enums::BankNames::LaboralKutxa => Ok(Self::LaboralKutxa),
            common_enums::BankNames::Lcl => Ok(Self::Lcl),
            common_enums::BankNames::LisPaySpa => Ok(Self::LisPaySpa),
            common_enums::BankNames::LloydsBusiness => Ok(Self::LloydsBusiness),
            common_enums::BankNames::LloydsCommercial => Ok(Self::LloydsCommercial),
            common_enums::BankNames::MSBank => Ok(Self::MsBank),
            common_enums::BankNames::Mbna => Ok(Self::Mbna),
            common_enums::BankNames::MettleBank => Ok(Self::MettleBank),
            common_enums::BankNames::Monabanq => Ok(Self::Monabanq),
            common_enums::BankNames::Mooney => Ok(Self::Mooney),
            common_enums::BankNames::Mps => Ok(Self::Mps),
            common_enums::BankNames::NatWestBankline => Ok(Self::NatWestBankline),
            common_enums::BankNames::Nationwide => Ok(Self::Nationwide),
            common_enums::BankNames::Nordea => Ok(Self::Nordea),
            common_enums::BankNames::OmaSp => Ok(Self::OmaSp),
            common_enums::BankNames::Op => Ok(Self::Op),
            common_enums::BankNames::Openbank => Ok(Self::Openbank),
            common_enums::BankNames::PopPankki => Ok(Self::PopPankki),
            common_enums::BankNames::PostePayEvolution => Ok(Self::PostePayEvolution),
            common_enums::BankNames::PrimacassaFvg => Ok(Self::PrimacassaFvg),
            common_enums::BankNames::Ptsb => Ok(Self::Ptsb),
            common_enums::BankNames::RaiffeisenAlgund => Ok(Self::RaiffeisenAlgund),
            common_enums::BankNames::RaiffeisenAltaPusteria => Ok(Self::RaiffeisenAltaPusteria),
            common_enums::BankNames::RaiffeisenAltaVenosta => Ok(Self::RaiffeisenAltaVenosta),
            common_enums::BankNames::RaiffeisenAltoAdige => Ok(Self::RaiffeisenAltoAdige),
            common_enums::BankNames::RaiffeisenBassaAtesina => Ok(Self::RaiffeisenBassaAtesina),
            common_enums::BankNames::RaiffeisenBassaValleIsarco => {
                Ok(Self::RaiffeisenBassaValleIsarco)
            }
            common_enums::BankNames::RaiffeisenBassaVenosta => Ok(Self::RaiffeisenBassaVenosta),
            common_enums::BankNames::RaiffeisenBolzano => Ok(Self::RaiffeisenBolzano),
            common_enums::BankNames::RaiffeisenBozen => Ok(Self::RaiffeisenBozen),
            common_enums::BankNames::RaiffeisenBruneck => Ok(Self::RaiffeisenBruneck),
            common_enums::BankNames::RaiffeisenBrunico => Ok(Self::RaiffeisenBrunico),
            common_enums::BankNames::RaiffeisenCampoDiTrens => Ok(Self::RaiffeisenCampoDiTrens),
            common_enums::BankNames::RaiffeisenCassaCentrAltoAdige => {
                Ok(Self::RaiffeisenCassaCentrAltoAdige)
            }
            common_enums::BankNames::RaiffeisenCastelrottoortisei => {
                Ok(Self::RaiffeisenCastelrottoortisei)
            }
            common_enums::BankNames::RaiffeisenDeutschnofenaldein => {
                Ok(Self::RaiffeisenDeutschnofenaldein)
            }
            common_enums::BankNames::RaiffeisenDobbiaco => Ok(Self::RaiffeisenDobbiaco),
            common_enums::BankNames::RaiffeisenEisacktal => Ok(Self::RaiffeisenEisacktal),
            common_enums::BankNames::RaiffeisenEtschtal => Ok(Self::RaiffeisenEtschtal),
            common_enums::BankNames::RaiffeisenFreienfeld => Ok(Self::RaiffeisenFreienfeld),
            common_enums::BankNames::RaiffeisenFunes => Ok(Self::RaiffeisenFunes),
            common_enums::BankNames::RaiffeisenGadertal => Ok(Self::RaiffeisenGadertal),
            common_enums::BankNames::RaiffeisenGroeden => Ok(Self::RaiffeisenGroeden),
            common_enums::BankNames::RaiffeisenHochpustertal => Ok(Self::RaiffeisenHochpustertal),
            common_enums::BankNames::RaiffeisenKastelruthstulrich => {
                Ok(Self::RaiffeisenKastelruthstulrich)
            }
            common_enums::BankNames::RaiffeisenLaas => Ok(Self::RaiffeisenLaas),
            common_enums::BankNames::RaiffeisenLaces => Ok(Self::RaiffeisenLaces),
            common_enums::BankNames::RaiffeisenLagundo => Ok(Self::RaiffeisenLagundo),
            common_enums::BankNames::RaiffeisenLana => Ok(Self::RaiffeisenLana),
            common_enums::BankNames::RaiffeisenLandesbankSuedtirol => {
                Ok(Self::RaiffeisenLandesbankSuedtirol)
            }
            common_enums::BankNames::RaiffeisenLasa => Ok(Self::RaiffeisenLasa),
            common_enums::BankNames::RaiffeisenLatsch => Ok(Self::RaiffeisenLatsch),
            common_enums::BankNames::RaiffeisenMarlengo => Ok(Self::RaiffeisenMarlengo),
            common_enums::BankNames::RaiffeisenMarling => Ok(Self::RaiffeisenMarling),
            common_enums::BankNames::RaiffeisenMeran => Ok(Self::RaiffeisenMeran),
            common_enums::BankNames::RaiffeisenMerano => Ok(Self::RaiffeisenMerano),
            common_enums::BankNames::RaiffeisenMonguelfocasiestesido => {
                Ok(Self::RaiffeisenMonguelfocasiestesido)
            }
            common_enums::BankNames::RaiffeisenNiederdorf => Ok(Self::RaiffeisenNiederdorf),
            common_enums::BankNames::Raiffeisenbank => Ok(Self::Raiffeisenbank),
            common_enums::BankNames::RoyalBankOfScotlandBankline => {
                Ok(Self::RoyalBankOfScotlandBankline)
            }
            common_enums::BankNames::SPankki => Ok(Self::SPankki),
            common_enums::BankNames::Saastopankki => Ok(Self::Saastopankki),
            common_enums::BankNames::Santander => Ok(Self::Santander),
            common_enums::BankNames::SantanderBusiness => Ok(Self::SantanderBusiness),
            common_enums::BankNames::SantanderPersonal => Ok(Self::SantanderPersonal),
            common_enums::BankNames::Sparkasse => Ok(Self::Sparkasse),
            common_enums::BankNames::TargoBank => Ok(Self::TargoBank),
            common_enums::BankNames::Tide => Ok(Self::Tide),
            common_enums::BankNames::Triodos => Ok(Self::Triodos),
            common_enums::BankNames::Tsb => Ok(Self::Tsb),
            common_enums::BankNames::UlsterBankline => Ok(Self::UlsterBankline),
            common_enums::BankNames::Unicaja => Ok(Self::Unicaja),
            common_enums::BankNames::VirginMoney => Ok(Self::VirginMoney),
            common_enums::BankNames::VirginMoneyMerged => Ok(Self::VirginMoneyMerged),
            common_enums::BankNames::VolksbankenRaiffeisenbanken => {
                Ok(Self::VolksbankenRaiffeisenbanken)
            }
            common_enums::BankNames::Wise => Ok(Self::Wise),
            common_enums::BankNames::YorkshireBank => Ok(Self::YorkshireBank),
            common_enums::BankNames::Zempler => Ok(Self::Zempler),
            common_enums::BankNames::RaiffeisenNovaLevante => Ok(Self::RaiffeisenNovaLevante),
            common_enums::BankNames::RaiffeisenNovaPonentealdino => {
                Ok(Self::RaiffeisenNovaPonentealdino)
            }
            common_enums::BankNames::RaiffeisenObervinschgau => Ok(Self::RaiffeisenObervinschgau),
            common_enums::BankNames::RaiffeisenOltradige => Ok(Self::RaiffeisenOltradige),
            common_enums::BankNames::RaiffeisenParcines => Ok(Self::RaiffeisenParcines),
            common_enums::BankNames::RaiffeisenPartschins => Ok(Self::RaiffeisenPartschins),
            common_enums::BankNames::RaiffeisenPasseier => Ok(Self::RaiffeisenPasseier),
            common_enums::BankNames::RaiffeisenPradtaufers => Ok(Self::RaiffeisenPradtaufers),
            common_enums::BankNames::RaiffeisenPratotubre => Ok(Self::RaiffeisenPratotubre),
            common_enums::BankNames::RaiffeisenSalorno => Ok(Self::RaiffeisenSalorno),
            common_enums::BankNames::RaiffeisenSalurn => Ok(Self::RaiffeisenSalurn),
            common_enums::BankNames::RaiffeisenSanMartinoInPassiria => {
                Ok(Self::RaiffeisenSanMartinoInPassiria)
            }
            common_enums::BankNames::RaiffeisenSarntal => Ok(Self::RaiffeisenSarntal),
            common_enums::BankNames::RaiffeisenScena => Ok(Self::RaiffeisenScena),
            common_enums::BankNames::RaiffeisenSchenna => Ok(Self::RaiffeisenSchenna),
            common_enums::BankNames::RaiffeisenSchlanders => Ok(Self::RaiffeisenSchlanders),
            common_enums::BankNames::RaiffeisenSchlernrosengarten => {
                Ok(Self::RaiffeisenSchlernrosengarten)
            }
            common_enums::BankNames::RaiffeisenSilandro => Ok(Self::RaiffeisenSilandro),
            common_enums::BankNames::RaiffeisenSuedtirol => Ok(Self::RaiffeisenSuedtirol),
            common_enums::BankNames::RaiffeisenTaufererahrntal => {
                Ok(Self::RaiffeisenTaufererahrntal)
            }
            common_enums::BankNames::RaiffeisenTesimo => Ok(Self::RaiffeisenTesimo),
            common_enums::BankNames::RaiffeisenTirol => Ok(Self::RaiffeisenTirol),
            common_enums::BankNames::RaiffeisenTirolo => Ok(Self::RaiffeisenTirolo),
            common_enums::BankNames::RaiffeisenTisens => Ok(Self::RaiffeisenTisens),
            common_enums::BankNames::RaiffeisenToblach => Ok(Self::RaiffeisenToblach),
            common_enums::BankNames::RaiffeisenTuresaurina => Ok(Self::RaiffeisenTuresaurina),
            common_enums::BankNames::RaiffeisenUeberetsch => Ok(Self::RaiffeisenUeberetsch),
            common_enums::BankNames::RaiffeisenUltenstpankrazlaurein => {
                Ok(Self::RaiffeisenUltenstpankrazlaurein)
            }
            common_enums::BankNames::RaiffeisenUltimospancrlaur => {
                Ok(Self::RaiffeisenUltimospancrlaur)
            }
            common_enums::BankNames::RaiffeisenUntereisacktal => Ok(Self::RaiffeisenUntereisacktal),
            common_enums::BankNames::RaiffeisenUnterland => Ok(Self::RaiffeisenUnterland),
            common_enums::BankNames::RaiffeisenUntervinschgau => Ok(Self::RaiffeisenUntervinschgau),
            common_enums::BankNames::RaiffeisenValBadia => Ok(Self::RaiffeisenValBadia),
            common_enums::BankNames::RaiffeisenValGardena => Ok(Self::RaiffeisenValGardena),
            common_enums::BankNames::RaiffeisenValPassiria => Ok(Self::RaiffeisenValPassiria),
            common_enums::BankNames::RaiffeisenValSarentino => Ok(Self::RaiffeisenValSarentino),
            common_enums::BankNames::RaiffeisenValleIsarco => Ok(Self::RaiffeisenValleIsarco),
            common_enums::BankNames::RaiffeisenVandoies => Ok(Self::RaiffeisenVandoies),
            common_enums::BankNames::RaiffeisenVillabassa => Ok(Self::RaiffeisenVillabassa),
            common_enums::BankNames::RaiffeisenVillnoess => Ok(Self::RaiffeisenVillnoess),
            common_enums::BankNames::RaiffeisenVintl => Ok(Self::RaiffeisenVintl),
            common_enums::BankNames::RaiffeisenWelsberggsiestaisten => {
                Ok(Self::RaiffeisenWelsberggsiestaisten)
            }
            common_enums::BankNames::RaiffeisenWelschnofen => Ok(Self::RaiffeisenWelschnofen),
            common_enums::BankNames::RaiffeisenWipptal => Ok(Self::RaiffeisenWipptal),
            common_enums::BankNames::RaiffeisenkasseRitten => Ok(Self::RaiffeisenkasseRitten),
            common_enums::BankNames::RivieraBanca => Ok(Self::RivieraBanca),
            common_enums::BankNames::RomagnaBanca => Ok(Self::RomagnaBanca),
            common_enums::BankNames::Sella => Ok(Self::Sella),
            common_enums::BankNames::Sicilbanca => Ok(Self::Sicilbanca),
            common_enums::BankNames::SolutionBank => Ok(Self::SolutionBank),
            common_enums::BankNames::Suedtiroler => Ok(Self::Suedtiroler),
            common_enums::BankNames::SuedtirolerSparkasse => Ok(Self::SuedtirolerSparkasse),
            common_enums::BankNames::SuedtirolerVolksbank => Ok(Self::SuedtirolerVolksbank),
            common_enums::BankNames::Unicredit => Ok(Self::Unicredit),
            common_enums::BankNames::UnicreditOnlineBanking => Ok(Self::UnicreditOnlineBanking),
            common_enums::BankNames::UnicreditUniwebCorporate => Ok(Self::UnicreditUniwebCorporate),
            common_enums::BankNames::ValpolicellaBenacoBanca => Ok(Self::ValpolicellaBenacoBanca),
            common_enums::BankNames::Volksbank => Ok(Self::Volksbank),
            common_enums::BankNames::VolksbankBancaPopolare => Ok(Self::VolksbankBancaPopolare),
            common_enums::BankNames::Widiba => Ok(Self::Widiba),
            common_enums::BankNames::ZkbCredcoopdiTriesteEGorizia => {
                Ok(Self::ZkbCredcoopdiTriesteEGorizia)
            }
            common_enums::BankNames::Asn => Ok(Self::Asn),
            common_enums::BankNames::Sns => Ok(Self::Sns),
            common_enums::BankNames::Seb => Ok(Self::Seb),
            common_enums::BankNames::Swedbank => Ok(Self::Swedbank),
            common_enums::BankNames::MockUkPayments => Ok(Self::MockUkPayments),
            common_enums::BankNames::AccessBank => Ok(Self::AccessBank),
            common_enums::BankNames::Albaraka => Ok(Self::Albaraka),
            common_enums::BankNames::ChinaConstructionBank => Ok(Self::ChinaConstructionBank),
            common_enums::BankNames::Discovery => Ok(Self::Discovery),
            common_enums::BankNames::EnlBank => Ok(Self::EnlBank),
            common_enums::BankNames::FirstNationalBank => Ok(Self::FirstNationalBank),
            common_enums::BankNames::GotymeBank => Ok(Self::GotymeBank),
            common_enums::BankNames::HabibOverseas => Ok(Self::HabibOverseas),
            common_enums::BankNames::HbzBank => Ok(Self::HbzBank),
            common_enums::BankNames::Investec => Ok(Self::Investec),
            common_enums::BankNames::JpMorganChase => Ok(Self::JpMorganChase),
            common_enums::BankNames::MtnBanking => Ok(Self::MtnBanking),
            common_enums::BankNames::Olympus => Ok(Self::Olympus),
            common_enums::BankNames::OldMutual => Ok(Self::OldMutual),
            common_enums::BankNames::PermanentBank => Ok(Self::PermanentBank),
            common_enums::BankNames::SocieteGenerale => Ok(Self::SocieteGenerale),
            common_enums::BankNames::StandardBank => Ok(Self::StandardBank),
            common_enums::BankNames::StateBankOfIndia => Ok(Self::StateBankOfIndia),
            common_enums::BankNames::Ubank => Ok(Self::Ubank),
            common_enums::BankNames::VbsMutualBank => Ok(Self::VbsMutualBank),
            common_enums::BankNames::BankZero => Ok(Self::BankZero),
            common_enums::BankNames::BidvestBank => Ok(Self::BidvestBank),
            common_enums::BankNames::BidvestBankAlliances => Ok(Self::BidvestBankAlliances),
            common_enums::BankNames::FbcFidelityBank => Ok(Self::FbcFidelityBank),
            common_enums::BankNames::FinbondEpe => Ok(Self::FinbondEpe),
            common_enums::BankNames::FinbondMutualBank => Ok(Self::FinbondMutualBank),
            common_enums::BankNames::Ithala => Ok(Self::Ithala),
            common_enums::BankNames::PeoplesBankPepBank => Ok(Self::PeoplesBankPepBank),
            common_enums::BankNames::PeoplesBank => Ok(Self::PeoplesBank),
            common_enums::BankNames::Nedbank => Ok(Self::Nedbank),
            common_enums::BankNames::Capitec => Ok(Self::Capitec),
            common_enums::BankNames::CapitecBusiness => Ok(Self::CapitecBusiness),
            common_enums::BankNames::AfricanBank => Ok(Self::AfricanBank),
            common_enums::BankNames::AfricanBankBusiness => Ok(Self::AfricanBankBusiness),
            common_enums::BankNames::Abanca => Ok(Self::Abanca),
            common_enums::BankNames::AlmBrand => Ok(Self::AlmBrand),
            common_enums::BankNames::AlphaFx => Ok(Self::AlphaFx),
            common_enums::BankNames::ArbejdernesLandsbank => Ok(Self::ArbejdernesLandsbank),
            common_enums::BankNames::ArbuthnotLatham => Ok(Self::ArbuthnotLatham),
            common_enums::BankNames::BancoPopular => Ok(Self::BancoPopular),
            common_enums::BankNames::BankPocztowy => Ok(Self::BankPocztowy),
            common_enums::BankNames::Bankia => Ok(Self::Bankia),
            common_enums::BankNames::BnBank => Ok(Self::BnBank),
            common_enums::BankNames::CaterAllen => Ok(Self::CaterAllen),
            common_enums::BankNames::ChelseaBuildingSociety => Ok(Self::ChelseaBuildingSociety),
            common_enums::BankNames::Citadele => Ok(Self::Citadele),
            common_enums::BankNames::CoopPank => Ok(Self::CoopPank),
            common_enums::BankNames::CooperativeBank => Ok(Self::CooperativeBank),
            common_enums::BankNames::Cumberland => Ok(Self::Cumberland),
            common_enums::BankNames::DabBank => Ok(Self::DabBank),
            common_enums::BankNames::DjurslandsBank => Ok(Self::DjurslandsBank),
            common_enums::BankNames::Dnb => Ok(Self::Dnb),
            common_enums::BankNames::EtneSparebank => Ok(Self::EtneSparebank),
            common_enums::BankNames::FanaSparebank => Ok(Self::FanaSparebank),
            common_enums::BankNames::FidorBank => Ok(Self::FidorBank),
            common_enums::BankNames::FlekkefjordSparebank => Ok(Self::FlekkefjordSparebank),
            common_enums::BankNames::ForexBank => Ok(Self::ForexBank),
            common_enums::BankNames::HaugesundSparebank => Ok(Self::HaugesundSparebank),
            common_enums::BankNames::HoareAndCo => Ok(Self::HoareAndCo),
            common_enums::BankNames::IcaBanken => Ok(Self::IcaBanken),
            common_enums::BankNames::JyskeBank => Ok(Self::JyskeBank),
            common_enums::BankNames::KleinwortHambros => Ok(Self::KleinwortHambros),
            common_enums::BankNames::KlpBanken => Ok(Self::KlpBanken),
            common_enums::BankNames::Kreditbanken => Ok(Self::Kreditbanken),
            common_enums::BankNames::LandkredittBank => Ok(Self::LandkredittBank),
            common_enums::BankNames::Lansforsakringar => Ok(Self::Lansforsakringar),
            common_enums::BankNames::LhvPank => Ok(Self::LhvPank),
            common_enums::BankNames::LillesandsSparebank => Ok(Self::LillesandsSparebank),
            common_enums::BankNames::Luminor => Ok(Self::Luminor),
            common_enums::BankNames::LusterSparebank => Ok(Self::LusterSparebank),
            common_enums::BankNames::MetroBank => Ok(Self::MetroBank),
            common_enums::BankNames::NordfynsBank => Ok(Self::NordfynsBank),
            common_enums::BankNames::NordjyskeBank => Ok(Self::NordjyskeBank),
            common_enums::BankNames::Norisbank => Ok(Self::Norisbank),
            common_enums::BankNames::NykreditBank => Ok(Self::NykreditBank),
            common_enums::BankNames::ObosBanken => Ok(Self::ObosBanken),
            common_enums::BankNames::OrangeFinanse => Ok(Self::OrangeFinanse),
            common_enums::BankNames::ParetoBank => Ok(Self::ParetoBank),
            common_enums::BankNames::PkoBankPolski => Ok(Self::PkoBankPolski),
            common_enums::BankNames::RingkjobingLandbobank => Ok(Self::RingkjobingLandbobank),
            common_enums::BankNames::Sbanken => Ok(Self::Sbanken),
            common_enums::BankNames::SiauliuBankas => Ok(Self::SiauliuBankas),
            common_enums::BankNames::SiliconValleyBank => Ok(Self::SiliconValleyBank),
            common_enums::BankNames::Skandiabanken => Ok(Self::Skandiabanken),
            common_enums::BankNames::SkjernBank => Ok(Self::SkjernBank),
            common_enums::BankNames::SkudenesOgAakraSparebank => Ok(Self::SkudenesOgAakraSparebank),
            common_enums::BankNames::SogneOgGreipstadSparebank => {
                Ok(Self::SogneOgGreipstadSparebank)
            }
            common_enums::BankNames::SparNordBank => Ok(Self::SparNordBank),
            common_enums::BankNames::SparbankenSyd => Ok(Self::SparbankenSyd),
            common_enums::BankNames::SpardaBank => Ok(Self::SpardaBank),
            common_enums::BankNames::SpareBank1 => Ok(Self::SpareBank1),
            common_enums::BankNames::SparebankenMore => Ok(Self::SparebankenMore),
            common_enums::BankNames::SparebankenOst => Ok(Self::SparebankenOst),
            common_enums::BankNames::SparebankenSognOgFjordane => {
                Ok(Self::SparebankenSognOgFjordane)
            }
            common_enums::BankNames::SparebankenSor => Ok(Self::SparebankenSor),
            common_enums::BankNames::SparebankenVest => Ok(Self::SparebankenVest),
            common_enums::BankNames::SparekassenDanmark => Ok(Self::SparekassenDanmark),
            common_enums::BankNames::SparekassenSjaellandFyn => Ok(Self::SparekassenSjaellandFyn),
            common_enums::BankNames::Spareskillingsbanken => Ok(Self::Spareskillingsbanken),
            common_enums::BankNames::Sydbank => Ok(Self::Sydbank),
            common_enums::BankNames::VanquisBank => Ok(Self::VanquisBank),
            common_enums::BankNames::VestjyskBank => Ok(Self::VestjyskBank),
            common_enums::BankNames::VossSparebank => Ok(Self::VossSparebank),
            common_enums::BankNames::YorkshireBuildingSociety => Ok(Self::YorkshireBuildingSociety),
            common_enums::BankNames::SpareBank1Gudbrandsdal => Ok(Self::SpareBank1Gudbrandsdal),
            common_enums::BankNames::SpareBank1HallingdalValdres => {
                Ok(Self::SpareBank1HallingdalValdres)
            }
            common_enums::BankNames::SpareBank1LomOgSkjak => Ok(Self::SpareBank1LomOgSkjak),
            common_enums::BankNames::SpareBank1Modum => Ok(Self::SpareBank1Modum),
            common_enums::BankNames::SpareBank1Nordmore => Ok(Self::SpareBank1Nordmore),
            common_enums::BankNames::SpareBank1RingerikeHadeland => {
                Ok(Self::SpareBank1RingerikeHadeland)
            }
            common_enums::BankNames::SpareBank1Smn => Ok(Self::SpareBank1Smn),
            common_enums::BankNames::SpareBank1SrBank => Ok(Self::SpareBank1SrBank),
            common_enums::BankNames::SpareBank1SoreSunnmore => Ok(Self::SpareBank1SoreSunnmore),
            common_enums::BankNames::SpareBank1SorostNorgeBv => Ok(Self::SpareBank1SorostNorgeBv),
            common_enums::BankNames::SpareBank1SorostNorgeTelemark => {
                Ok(Self::SpareBank1SorostNorgeTelemark)
            }
            common_enums::BankNames::SpareBank1OstfoldAkershus => {
                Ok(Self::SpareBank1OstfoldAkershus)
            }
            common_enums::BankNames::SpareBank1Ostlandet => Ok(Self::SpareBank1Ostlandet),
            common_enums::BankNames::CitiHandlowy => Ok(Self::CitiHandlowy),
            common_enums::BankNames::DeutscheBankPolska => Ok(Self::DeutscheBankPolska),
            common_enums::BankNames::IngBankSlaski => Ok(Self::IngBankSlaski),
            common_enums::BankNames::IngDiba => Ok(Self::IngDiba),
            common_enums::BankNames::NordeaDirect => Ok(Self::NordeaDirect),
            common_enums::BankNames::SantanderUk => Ok(Self::SantanderUk),
            common_enums::BankNames::SwedbankSparbankerna => Ok(Self::SwedbankSparbankerna),
        }
    }
}

impl transformers::ForeignTryFrom<common_enums::BankType> for payments_grpc::BankType {
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(bank_type: common_enums::BankType) -> Result<Self, Self::Error> {
        match bank_type {
            common_enums::BankType::Checking => Ok(Self::Checking),
            common_enums::BankType::Savings => Ok(Self::Savings),
            common_enums::BankType::Salary => Ok(Self::Salary),
            common_enums::BankType::Payment => Ok(Self::Payment),
            common_enums::BankType::Transmission => Ok(Self::Transmission),
            common_enums::BankType::Current => Ok(Self::Current),
            common_enums::BankType::Bond => Ok(Self::Bond),
            common_enums::BankType::SubscriptionShare => Ok(Self::SubscriptionShare),
        }
    }
}

impl transformers::ForeignTryFrom<common_enums::BankHolderType> for payments_grpc::BankHolderType {
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        bank_holder_type: common_enums::BankHolderType,
    ) -> Result<Self, Self::Error> {
        match bank_holder_type {
            common_enums::BankHolderType::Personal => Ok(Self::Personal),
            common_enums::BankHolderType::Business => Ok(Self::Business),
        }
    }
}

impl transformers::ForeignTryFrom<AuthenticationData> for payments_grpc::AuthenticationData {
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(authentication_data: AuthenticationData) -> Result<Self, Self::Error> {
        Ok(Self {
            eci: authentication_data.eci,
            cavv: Some(authentication_data.cavv.expose()),
            threeds_server_transaction_id: authentication_data.threeds_server_transaction_id,
            message_version: authentication_data
                .message_version
                .map(|message_version| message_version.to_string()),
            ds_transaction_id: authentication_data.ds_trans_id,
            trans_status: authentication_data
                .transaction_status
                .map(payments_grpc::TransactionStatus::foreign_from)
                .map(i32::from),
            acs_transaction_id: authentication_data.acs_trans_id,
            connector_transaction_id: None,
            ucaf_collection_indicator: None,
            exemption_indicator: authentication_data
                .exemption_indicator
                .map(payments_grpc::ExemptionIndicator::foreign_from)
                .map(i32::from),
            network_params: authentication_data
                .cb_network_params
                .map(payments_grpc::NetworkParams::foreign_try_from)
                .transpose()?,
            created_at: Some(authentication_data.created_at.assume_utc().unix_timestamp()),
            challenge_code: authentication_data.challenge_code,
            challenge_cancel: authentication_data.challenge_cancel,
            challenge_code_reason: authentication_data.challenge_code_reason,
            message_extension: authentication_data
                .message_extension
                .map(|message_extension| message_extension.expose().to_string()),
            authentication_type: authentication_data
                .authentication_type
                .map(payments_grpc::DecoupledAuthenticationType::foreign_from)
                .map(i32::from),
            // Response-side 3DS fields; the router does not send these on a request.
            acs_signed_content: None,
            acs_reference_number: None,
            directory_server_id: None,
            scheme_id: None,
            authentication_stage: None,
        })
    }
}

impl transformers::ForeignTryFrom<router_request_types::UcsAuthenticationData>
    for payments_grpc::AuthenticationData
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        authentication_data: router_request_types::UcsAuthenticationData,
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            eci: authentication_data.eci,
            cavv: authentication_data.cavv.map(ExposeInterface::expose),
            threeds_server_transaction_id: authentication_data.threeds_server_transaction_id,
            message_version: authentication_data
                .message_version
                .map(|message_version| message_version.to_string()),
            ds_transaction_id: authentication_data.ds_trans_id,
            trans_status: authentication_data
                .trans_status
                .map(payments_grpc::TransactionStatus::foreign_from)
                .map(i32::from),
            acs_transaction_id: authentication_data.acs_trans_id,
            connector_transaction_id: authentication_data.transaction_id,
            ucaf_collection_indicator: authentication_data.ucaf_collection_indicator,
            exemption_indicator: None,
            network_params: None,
            created_at: None,
            challenge_code: None,
            challenge_cancel: None,
            challenge_code_reason: None,
            message_extension: None,
            authentication_type: None,
            // Response-side 3DS fields; the router does not send these on a request.
            acs_signed_content: None,
            acs_reference_number: None,
            directory_server_id: None,
            scheme_id: None,
            authentication_stage: None,
        })
    }
}

impl transformers::ForeignTryFrom<storage_enums::FutureUsage> for payments_grpc::FutureUsage {
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(future_usage: storage_enums::FutureUsage) -> Result<Self, Self::Error> {
        match future_usage {
            storage_enums::FutureUsage::OnSession => Ok(Self::OnSession),
            storage_enums::FutureUsage::OffSession => Ok(Self::OffSession),
        }
    }
}

impl
    transformers::ForeignTryFrom<(
        payments_grpc::PaymentMethodAuthenticationServicePostAuthenticateResponse,
        AttemptStatus,
    )> for Result<(PaymentsResponseData, AttemptStatus), ErrorResponse>
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;
    fn foreign_try_from(
        (response, prev_status): (
            payments_grpc::PaymentMethodAuthenticationServicePostAuthenticateResponse,
            AttemptStatus,
        ),
    ) -> Result<Self, Self::Error> {
        let connector_transaction_id = response
            .connector_transaction_id
            .as_ref()
            .map(|id| router_request_types::ResponseId::ConnectorTransactionId(id.clone()))
            .unwrap_or(router_request_types::ResponseId::NoResponseId);

        let (connector_metadata, redirection_data) = match response.redirection_data.clone() {
            Some(redirection_data) => match redirection_data.form_type {
                Some(ref form_type) => match form_type {
                    payments_grpc::redirect_form::FormType::Uri(uri) => {
                        let sdk_uri_info = api_models::payments::SdkUpiUriInformation {
                            sdk_uri: uri.uri.clone(),
                        };
                        (
                            Some(
                                sdk_uri_info
                                    .encode_to_value()
                                    .change_context(UnifiedConnectorServiceError::ParsingFailed)
                                    .attach_printable(
                                        "Failed to serialize SdkUpiUriInformation to JSON value",
                                    )?,
                            ),
                            None,
                        )
                    }
                    _ => (
                        None,
                        Some(RedirectForm::foreign_try_from(redirection_data)).transpose()?,
                    ),
                },
                None => (None, None),
            },
            None => (
                response.connector_feature_data.clone().and_then(|secret| {
                    let exposed = secret.expose();
                    serde_json::from_str(&exposed)
                        .map_err(|e| {
                            tracing::warn!(
                                serialization_error = ?e,
                                metadata = ?response.connector_feature_data,
                                "Failed to parse connector_metadata as JSON value"
                            );
                            e
                        })
                        .ok()
                }),
                None,
            ),
        };

        let authentication_data = response
            .authentication_data
            .clone()
            .map(router_request_types::UcsAuthenticationData::foreign_try_from)
            .transpose()?
            .map(Box::new);

        let status_code = convert_connector_service_status_code(response.status_code)?;

        let response = if let Some(error_info) = response.error.as_ref() {
            let attempt_status = match response.status() {
                payments_grpc::PaymentStatus::Unspecified => None,
                _ => Some(AttemptStatus::foreign_try_from((
                    response.status(),
                    prev_status,
                ))?),
            };

            Err(ErrorResponse {
                code: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.code.clone())
                    .ok_or(
                        error_stack::Report::new(
                            UnifiedConnectorServiceError::ResponseDeserializationFailed,
                        )
                        .attach_printable("Missing error code in UCS response ErrorInfo"),
                    )?,
                message: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.message.clone())
                    .ok_or(
                        error_stack::Report::new(
                            UnifiedConnectorServiceError::ResponseDeserializationFailed,
                        )
                        .attach_printable("Missing error message in UCS response ErrorInfo"),
                    )?,
                reason: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.reason.clone()),
                status_code,
                attempt_status,
                connector_transaction_id: connector_transaction_id.get_optional_response_id(),
                connector_response_reference_id: response.merchant_order_id.clone(),
                network_decline_code: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.decline_code.clone())
                }),
                network_advice_code: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.advice_code.clone())
                }),
                network_error_message: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.error_message.clone())
                }),
                connector_metadata: None,
            })
        } else {
            let status = AttemptStatus::foreign_try_from((response.status(), prev_status))?;

            Ok((
                PaymentsResponseData::TransactionResponse {
                    resource_id: connector_transaction_id,
                    redirection_data: Box::new(redirection_data),
                    mandate_reference: Box::new(None),
                    connector_metadata,
                    network_txn_id: response.network_transaction_id.clone(),
                    network_txn_link_id: None,
                    connector_response_reference_id: response.merchant_order_id.clone(),
                    payment_account_reference: None,
                    incremental_authorization_allowed: None,
                    authentication_data,
                    charges: None,
                },
                status,
            ))
        };

        Ok(response)
    }
}

impl transformers::ForeignTryFrom<payments_grpc::AuthenticationData>
    for router_request_types::UcsAuthenticationData
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;
    fn foreign_try_from(response: payments_grpc::AuthenticationData) -> Result<Self, Self::Error> {
        let payments_grpc::AuthenticationData {
            eci,
            cavv,
            threeds_server_transaction_id,
            message_version,
            ds_transaction_id,
            trans_status,
            acs_transaction_id,
            connector_transaction_id,
            ucaf_collection_indicator,
            challenge_code,
            challenge_cancel,
            challenge_code_reason,
            message_extension,
            exemption_indicator: _,
            network_params: _,
            created_at: _,
            authentication_type: _,
            acs_signed_content,
            acs_reference_number,
            directory_server_id,
            scheme_id,
            authentication_stage: _,
        } = response;
        let message_extension = message_extension
            .map(|value| {
                serde_json::from_str::<serde_json::Value>(&value)
                    .change_context(UnifiedConnectorServiceError::ResponseDeserializationFailed)
                    .attach_printable("Failed to deserialize message_extension as JSON")
            })
            .transpose()?
            .map(Secret::new);
        let trans_status = trans_status
            .map(payments_grpc::TransactionStatus::try_from)
            .transpose()
            .change_context(UnifiedConnectorServiceError::ResponseDeserializationFailed)
            .attach_printable("Failed to convert TransactionStatus from grpc to domain")?
            .map(common_enums::TransactionStatus::foreign_try_from)
            .transpose()?;
        Ok(Self {
            trans_status,
            eci,
            cavv: cavv.map(Secret::new),
            threeds_server_transaction_id: threeds_server_transaction_id.clone(),
            message_version: message_version
                .map(|message_version_str| {
                    types::SemanticVersion::from_str(message_version_str.as_ref())
                        .change_context(UnifiedConnectorServiceError::ResponseDeserializationFailed)
                        .attach_printable("Failed to Deserialize message_version")
                })
                .transpose()?,
            ds_trans_id: ds_transaction_id,
            acs_trans_id: acs_transaction_id,
            transaction_id: connector_transaction_id,
            ucaf_collection_indicator,
            challenge_code,
            challenge_cancel,
            challenge_code_reason,
            message_extension,
            acs_signed_content: acs_signed_content.map(|content| content.expose()),
            acs_reference_number,
            directory_server_id,
            scheme_id,
        })
    }
}

impl transformers::ForeignTryFrom<payments_grpc::TransactionStatus>
    for common_enums::TransactionStatus
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;
    fn foreign_try_from(value: payments_grpc::TransactionStatus) -> Result<Self, Self::Error> {
        match value {
            payments_grpc::TransactionStatus::Success => Ok(Self::Success),
            payments_grpc::TransactionStatus::Failure => Ok(Self::Failure),
            payments_grpc::TransactionStatus::VerificationNotPerformed => {
                Ok(Self::VerificationNotPerformed)
            }
            payments_grpc::TransactionStatus::NotVerified => Ok(Self::NotVerified),
            payments_grpc::TransactionStatus::Rejected => Ok(Self::Rejected),
            payments_grpc::TransactionStatus::ChallengeRequired => Ok(Self::ChallengeRequired),
            payments_grpc::TransactionStatus::ChallengeRequiredDecoupledAuthentication => {
                Ok(Self::ChallengeRequiredDecoupledAuthentication)
            }
            payments_grpc::TransactionStatus::InformationOnly => Ok(Self::InformationOnly),
            payments_grpc::TransactionStatus::SecurePaymentConfirmationRequired
            | payments_grpc::TransactionStatus::Unspecified => {
                Err(UnifiedConnectorServiceError::ResponseDeserializationFailed.into())
            }
        }
    }
}

impl ForeignFrom<common_enums::TransactionStatus> for payments_grpc::TransactionStatus {
    fn foreign_from(value: common_enums::TransactionStatus) -> Self {
        match value {
            common_enums::TransactionStatus::Success => Self::Success,
            common_enums::TransactionStatus::Failure => Self::Failure,
            common_enums::TransactionStatus::VerificationNotPerformed => {
                Self::VerificationNotPerformed
            }
            common_enums::TransactionStatus::NotVerified => Self::NotVerified,
            common_enums::TransactionStatus::Rejected => Self::Rejected,
            common_enums::TransactionStatus::ChallengeRequired => Self::ChallengeRequired,
            common_enums::TransactionStatus::ChallengeRequiredDecoupledAuthentication => {
                Self::ChallengeRequiredDecoupledAuthentication
            }
            common_enums::TransactionStatus::InformationOnly => Self::InformationOnly,
            // UCS proto has no SPC variant yet
            common_enums::TransactionStatus::SecurePaymentConfirmationRequired => Self::Unspecified,
        }
    }
}

impl ForeignFrom<common_enums::DecoupledAuthenticationType>
    for payments_grpc::DecoupledAuthenticationType
{
    fn foreign_from(value: common_enums::DecoupledAuthenticationType) -> Self {
        match value {
            common_enums::DecoupledAuthenticationType::Challenge => Self::Challenge,
            common_enums::DecoupledAuthenticationType::Frictionless => Self::Frictionless,
        }
    }
}

impl ForeignFrom<api_models::payments::ThreeDsCompletionIndicator>
    for payments_grpc::ThreeDsCompletionIndicator
{
    fn foreign_from(value: api_models::payments::ThreeDsCompletionIndicator) -> Self {
        match value {
            api_models::payments::ThreeDsCompletionIndicator::Success => Self::Success,
            api_models::payments::ThreeDsCompletionIndicator::Failure => Self::Failure,
            api_models::payments::ThreeDsCompletionIndicator::NotAvailable => Self::NotAvailable,
        }
    }
}

impl ForeignFrom<common_enums::ExemptionIndicator> for payments_grpc::ExemptionIndicator {
    fn foreign_from(value: common_enums::ExemptionIndicator) -> Self {
        match value {
            common_enums::ExemptionIndicator::LowValue => Self::LowValue,
            common_enums::ExemptionIndicator::SecureCorporatePayment => {
                Self::SecureCorporatePayment
            }
            common_enums::ExemptionIndicator::TrustedListing => Self::TrustedListing,
            common_enums::ExemptionIndicator::TransactionRiskAssessment => {
                Self::TransactionRiskAssessment
            }
            common_enums::ExemptionIndicator::ThreeDsOutage => Self::ThreeDsOutage,
            common_enums::ExemptionIndicator::ScaDelegation => Self::ScaDelegation,
            common_enums::ExemptionIndicator::OutOfScaScope => Self::OutOfScaScope,
            common_enums::ExemptionIndicator::Other => Self::Other,
            common_enums::ExemptionIndicator::LowRiskProgram => Self::LowRiskProgram,
            common_enums::ExemptionIndicator::RecurringOperation => Self::RecurringOperation,
        }
    }
}

impl ForeignFrom<common_enums::CavvAlgorithm> for payments_grpc::CavvAlgorithm {
    fn foreign_from(value: common_enums::CavvAlgorithm) -> Self {
        match value {
            common_enums::CavvAlgorithm::Zero => Self::Zero,
            common_enums::CavvAlgorithm::One => Self::One,
            common_enums::CavvAlgorithm::Two => Self::Two,
            common_enums::CavvAlgorithm::Three => Self::Three,
            common_enums::CavvAlgorithm::Four => Self::Four,
            common_enums::CavvAlgorithm::A => Self::A,
        }
    }
}

impl transformers::ForeignTryFrom<api_models::payments::CartesBancairesParams>
    for payments_grpc::CartesBancairesParams
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        value: api_models::payments::CartesBancairesParams,
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            cavv_algorithm: payments_grpc::CavvAlgorithm::foreign_from(value.cavv_algorithm).into(),
            cb_exemption: value.cb_exemption,
            cb_score: Some(value.cb_score),
            transaction_status_reason: value.transaction_status_reason,
        })
    }
}

impl transformers::ForeignTryFrom<api_models::payments::NetworkParams>
    for payments_grpc::NetworkParams
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(value: api_models::payments::NetworkParams) -> Result<Self, Self::Error> {
        Ok(Self {
            cartes_bancaires: value
                .cartes_bancaires
                .map(payments_grpc::CartesBancairesParams::foreign_try_from)
                .transpose()?,
        })
    }
}

impl ForeignFrom<common_enums::PaymentMethodType> for payments_grpc::PaymentMethodType {
    fn foreign_from(value: common_enums::PaymentMethodType) -> Self {
        match value {
            common_enums::PaymentMethodType::Ach => Self::Ach,
            common_enums::PaymentMethodType::Affirm => Self::Affirm,
            common_enums::PaymentMethodType::AfterpayClearpay => Self::AfterpayClearpay,
            common_enums::PaymentMethodType::Alfamart => Self::Alfamart,
            common_enums::PaymentMethodType::AliPay => Self::AliPay,
            common_enums::PaymentMethodType::AliPayHk => Self::AliPayHk,
            common_enums::PaymentMethodType::Alma => Self::Alma,
            common_enums::PaymentMethodType::AmazonPay => Self::AmazonPay,
            common_enums::PaymentMethodType::ApplePay => Self::ApplePay,
            common_enums::PaymentMethodType::Atome => Self::Atome,
            common_enums::PaymentMethodType::Bacs => Self::Bacs,
            common_enums::PaymentMethodType::BancontactCard => Self::BancontactCard,
            common_enums::PaymentMethodType::Becs => Self::Becs,
            common_enums::PaymentMethodType::Benefit => Self::Benefit,
            common_enums::PaymentMethodType::Bizum => Self::Bizum,
            common_enums::PaymentMethodType::Blik => Self::Blik,
            common_enums::PaymentMethodType::Boleto => Self::Boleto,
            common_enums::PaymentMethodType::BcaBankTransfer => Self::BcaBankTransfer,
            common_enums::PaymentMethodType::BniVa => Self::BniVa,
            common_enums::PaymentMethodType::BriVa => Self::BriVa,
            #[cfg(feature = "v2")]
            common_enums::PaymentMethodType::Card => Self::Credit, // Card maps to CREDIT in proto
            common_enums::PaymentMethodType::CardRedirect => Self::CardRedirect,
            common_enums::PaymentMethodType::CimbVa => Self::CimbVa,
            common_enums::PaymentMethodType::ClassicReward => Self::ClassicReward,
            common_enums::PaymentMethodType::Credit => Self::Credit,
            common_enums::PaymentMethodType::CryptoCurrency => Self::CryptoCurrency,
            common_enums::PaymentMethodType::Cashapp => Self::Cashapp,
            common_enums::PaymentMethodType::Dana => Self::Dana,
            common_enums::PaymentMethodType::DanamonVa => Self::DanamonVa,
            common_enums::PaymentMethodType::Debit => Self::Debit,
            common_enums::PaymentMethodType::DuitNow => Self::DuitNow,
            common_enums::PaymentMethodType::Efecty => Self::Efecty,
            common_enums::PaymentMethodType::Eft => Self::Eft,
            common_enums::PaymentMethodType::Eps => Self::Eps,
            common_enums::PaymentMethodType::Fps => Self::Fps,
            common_enums::PaymentMethodType::Evoucher => Self::Evoucher,
            common_enums::PaymentMethodType::Giropay => Self::Giropay,
            common_enums::PaymentMethodType::Givex => Self::Givex,
            common_enums::PaymentMethodType::GooglePay => Self::GooglePay,
            common_enums::PaymentMethodType::GoPay => Self::GoPay,
            common_enums::PaymentMethodType::Gcash => Self::Gcash,
            common_enums::PaymentMethodType::Ideal => Self::Ideal,
            common_enums::PaymentMethodType::Interac => Self::Interac,
            common_enums::PaymentMethodType::Indomaret => Self::Indomaret,
            common_enums::PaymentMethodType::KakaoPay => Self::KakaoPay,
            common_enums::PaymentMethodType::LocalBankRedirect => Self::LocalBankRedirect,
            common_enums::PaymentMethodType::MandiriVa => Self::MandiriVa,
            common_enums::PaymentMethodType::Knet => Self::Knet,
            common_enums::PaymentMethodType::MbWay => Self::MbWay,
            common_enums::PaymentMethodType::MobilePay => Self::MobilePay,
            common_enums::PaymentMethodType::Momo => Self::Momo,
            common_enums::PaymentMethodType::MomoAtm => Self::MomoAtm,
            common_enums::PaymentMethodType::Multibanco => Self::Multibanco,
            common_enums::PaymentMethodType::OnlineBankingThailand => Self::OnlineBankingThailand,
            common_enums::PaymentMethodType::OnlineBankingCzechRepublic => {
                Self::OnlineBankingCzechRepublic
            }
            common_enums::PaymentMethodType::OnlineBankingFinland => Self::OnlineBankingFinland,
            common_enums::PaymentMethodType::OnlineBankingFpx => Self::OnlineBankingFpx,
            common_enums::PaymentMethodType::OnlineBankingPoland => Self::OnlineBankingPoland,
            common_enums::PaymentMethodType::OnlineBankingSlovakia => Self::OnlineBankingSlovakia,
            common_enums::PaymentMethodType::Oxxo => Self::Oxxo,
            common_enums::PaymentMethodType::PagoEfectivo => Self::PagoEfectivo,
            common_enums::PaymentMethodType::PermataBankTransfer => Self::PermataBankTransfer,
            common_enums::PaymentMethodType::OpenBanking => Self::OpenBanking,
            common_enums::PaymentMethodType::OpenBankingUk => Self::OpenBankingUk,
            common_enums::PaymentMethodType::PayBright => Self::PayBright,
            common_enums::PaymentMethodType::Paypal => Self::PayPal,
            common_enums::PaymentMethodType::Paze => Self::Paze,
            common_enums::PaymentMethodType::Pix => Self::Pix,
            common_enums::PaymentMethodType::PaySafeCard => Self::PaySafeCard,
            common_enums::PaymentMethodType::Przelewy24 => Self::Przelewy24,
            common_enums::PaymentMethodType::PromptPay => Self::PromptPay,
            common_enums::PaymentMethodType::Pse => Self::Pse,
            common_enums::PaymentMethodType::RedCompra => Self::RedCompra,
            common_enums::PaymentMethodType::RedPagos => Self::RedPagos,
            common_enums::PaymentMethodType::SamsungPay => Self::SamsungPay,
            common_enums::PaymentMethodType::Sepa => Self::Sepa,
            common_enums::PaymentMethodType::SepaBankTransfer => Self::SepaBankTransfer,
            common_enums::PaymentMethodType::Sofort => Self::Sofort,
            common_enums::PaymentMethodType::Swish => Self::Swish,
            common_enums::PaymentMethodType::TouchNGo => Self::TouchNGo,
            common_enums::PaymentMethodType::Trustly => Self::TrustlyBankRedirect,
            common_enums::PaymentMethodType::Twint => Self::Twint,
            common_enums::PaymentMethodType::UpiCollect => Self::UpiCollect,
            common_enums::PaymentMethodType::UpiIntent => Self::UpiIntent,
            common_enums::PaymentMethodType::UpiQr => Self::UpiQr,
            common_enums::PaymentMethodType::Vipps => Self::Vipps,
            common_enums::PaymentMethodType::VietQr => Self::VietQr,
            common_enums::PaymentMethodType::Venmo => Self::Venmo,
            common_enums::PaymentMethodType::Walley => Self::Walley,
            common_enums::PaymentMethodType::WeChatPay => Self::WeChatPay,
            common_enums::PaymentMethodType::SevenEleven => Self::SevenEleven,
            common_enums::PaymentMethodType::Lawson => Self::Lawson,
            common_enums::PaymentMethodType::MiniStop => Self::MiniStop,
            common_enums::PaymentMethodType::FamilyMart => Self::FamilyMart,
            common_enums::PaymentMethodType::Seicomart => Self::Seicomart,
            common_enums::PaymentMethodType::PayEasy => Self::PayEasy,
            common_enums::PaymentMethodType::LocalBankTransfer => Self::LocalBankTransfer,
            common_enums::PaymentMethodType::OpenBankingPIS => Self::OpenBankingPis,
            common_enums::PaymentMethodType::DirectCarrierBilling => Self::DirectCarrierBilling,
            common_enums::PaymentMethodType::InstantBankTransfer => Self::InstantBankTransfer,
            common_enums::PaymentMethodType::RevolutPay => Self::RevolutPay,
            common_enums::PaymentMethodType::Ted => Self::Ted,
            common_enums::PaymentMethodType::Tes => Self::Tes,
            // Variants that don't have direct proto equivalents
            _ => {
                tracing::warn!(
                    payment_method_type = ?value,
                    "PaymentMethodType does not have a direct proto equivalent, mapping to Unspecified"
                );
                Self::Unspecified
            }
        }
    }
}

impl
    transformers::ForeignTryFrom<(
        payments_grpc::PaymentServiceCreateOrderResponse,
        AttemptStatus,
    )> for Result<(PaymentsResponseData, AttemptStatus), ErrorResponse>
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        (response, prev_status): (
            payments_grpc::PaymentServiceCreateOrderResponse,
            AttemptStatus,
        ),
    ) -> Result<Self, Self::Error> {
        let status_code = convert_connector_service_status_code(response.status_code)?;

        let response = if let Some(error_info) = response.error.as_ref() {
            let attempt_status = match response.status() {
                payments_grpc::PaymentStatus::Unspecified => None,
                _ => Some(AttemptStatus::foreign_try_from((
                    response.status(),
                    prev_status,
                ))?),
            };

            Err(ErrorResponse {
                code: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.code.clone())
                    .ok_or(
                        error_stack::Report::new(
                            UnifiedConnectorServiceError::ResponseDeserializationFailed,
                        )
                        .attach_printable("Missing error code in UCS response ErrorInfo"),
                    )?,
                message: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.message.clone())
                    .ok_or(
                        error_stack::Report::new(
                            UnifiedConnectorServiceError::ResponseDeserializationFailed,
                        )
                        .attach_printable("Missing error message in UCS response ErrorInfo"),
                    )?,
                reason: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.reason.clone()),
                status_code,
                attempt_status,
                connector_transaction_id: None,
                connector_response_reference_id: None,
                network_decline_code: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.decline_code.clone())
                }),
                network_advice_code: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.advice_code.clone())
                }),
                network_error_message: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.error_message.clone())
                }),
                connector_metadata: None,
            })
        } else {
            let order_id = response
                .connector_order_id
                .clone()
                .ok_or(UnifiedConnectorServiceError::MissingRequiredField {
                    field_name: "connector_order_id".into(),
                })
                .attach_printable(
                    "Missing connector_order_id in PaymentServiceCreateOrderResponse response",
                )?;

            let status = AttemptStatus::foreign_try_from((response.status(), prev_status))?;

            let session_token = response
                .session_data
                .map(SessionToken::foreign_try_from)
                .transpose()?;

            // For order creation, we typically return a successful response with the order_id
            // Since this is not a standard payment response, we'll create a simple success response
            Ok((
                PaymentsResponseData::PaymentsCreateOrderResponse {
                    order_id,
                    session_token,
                },
                status,
            ))
        };

        Ok(response)
    }
}

impl transformers::ForeignTryFrom<payments_grpc::PaymentMethodServiceTokenizeResponse>
    for Result<PaymentsResponseData, ErrorResponse>
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        response: payments_grpc::PaymentMethodServiceTokenizeResponse,
    ) -> Result<Self, Self::Error> {
        let status_code = convert_connector_service_status_code(response.status_code)?;

        let response = if let Some(error_info) = response.error.as_ref() {
            Err(ErrorResponse {
                code: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.code.clone())
                    .ok_or(
                        error_stack::Report::new(
                            UnifiedConnectorServiceError::ResponseDeserializationFailed,
                        )
                        .attach_printable("Missing error code in UCS response ErrorInfo"),
                    )?,
                message: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.message.clone())
                    .ok_or(
                        error_stack::Report::new(
                            UnifiedConnectorServiceError::ResponseDeserializationFailed,
                        )
                        .attach_printable("Missing error message in UCS response ErrorInfo"),
                    )?,
                reason: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.reason.clone()),
                status_code,
                attempt_status: None,
                connector_transaction_id: None,
                connector_response_reference_id: None,
                network_decline_code: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.decline_code.clone())
                }),
                network_advice_code: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.advice_code.clone())
                }),
                network_error_message: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.error_message.clone())
                }),
                connector_metadata: None,
            })
        } else {
            Ok(PaymentsResponseData::TokenizationResponse {
                token: response.payment_method_token,
            })
        };

        Ok(response)
    }
}

impl transformers::ForeignTryFrom<payments_grpc::PaymentServiceIncrementalAuthorizationResponse>
    for Result<PaymentsResponseData, ErrorResponse>
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        response: payments_grpc::PaymentServiceIncrementalAuthorizationResponse,
    ) -> Result<Self, Self::Error> {
        let status_code = convert_connector_service_status_code(response.status_code)?;

        let response = if let Some(error_info) = response.error.as_ref() {
            Err(ErrorResponse {
                code: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.code.clone())
                    .ok_or(
                        error_stack::Report::new(
                            UnifiedConnectorServiceError::ResponseDeserializationFailed,
                        )
                        .attach_printable("Missing error code in UCS response ErrorInfo"),
                    )?,
                message: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.message.clone())
                    .ok_or(
                        error_stack::Report::new(
                            UnifiedConnectorServiceError::ResponseDeserializationFailed,
                        )
                        .attach_printable("Missing error message in UCS response ErrorInfo"),
                    )?,
                reason: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.reason.clone()),
                status_code,
                attempt_status: None,
                connector_transaction_id: response.connector_authorization_id.clone(),
                connector_response_reference_id: None,
                network_decline_code: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.decline_code.clone())
                }),
                network_advice_code: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.advice_code.clone())
                }),
                network_error_message: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.error_message.clone())
                }),
                connector_metadata: None,
            })
        } else {
            Ok(PaymentsResponseData::IncrementalAuthorizationResponse {
                status: AuthorizationStatus::foreign_from(response.status()),
                connector_authorization_id: response.connector_authorization_id,
                error_code: response.error.as_ref().and_then(|error_info| {
                    error_info
                        .connector_details
                        .as_ref()
                        .and_then(|cd| cd.code.clone())
                }),
                error_message: response.error.as_ref().and_then(|error_info| {
                    error_info
                        .connector_details
                        .as_ref()
                        .and_then(|cd| cd.message.clone())
                }),
            })
        };

        Ok(response)
    }
}

impl
    transformers::ForeignTryFrom<
        payments_grpc::MerchantAuthenticationServiceCreateClientAuthenticationTokenResponse,
    > for Result<PaymentsResponseData, ErrorResponse>
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        response: payments_grpc::MerchantAuthenticationServiceCreateClientAuthenticationTokenResponse,
    ) -> Result<Self, Self::Error> {
        let status_code = convert_connector_service_status_code(response.status_code)?;

        let response = if let Some(error_info) = response.error.as_ref() {
            Err(ErrorResponse {
                code: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.code.clone())
                    .ok_or(
                        error_stack::Report::new(
                            UnifiedConnectorServiceError::ResponseDeserializationFailed,
                        )
                        .attach_printable("Missing error code in UCS response ErrorInfo"),
                    )?,
                message: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.message.clone())
                    .ok_or(
                        error_stack::Report::new(
                            UnifiedConnectorServiceError::ResponseDeserializationFailed,
                        )
                        .attach_printable("Missing error message in UCS response ErrorInfo"),
                    )?,
                reason: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.reason.clone()),
                status_code,
                attempt_status: None,
                connector_transaction_id: None,
                connector_response_reference_id: None,
                network_decline_code: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.decline_code.clone())
                }),
                network_advice_code: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.advice_code.clone())
                }),
                network_error_message: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.error_message.clone())
                }),
                connector_metadata: None,
            })
        } else {
            let session_token = match response.session_data {
                Some(session_token) => SessionToken::foreign_try_from(session_token),
                None => {
                    router_env::logger::info!(
                        "Missing session_token in UCS Sdk Session Token Response"
                    );
                    Ok(SessionToken::NoSessionTokenReceived)
                }
            }?;

            Ok(PaymentsResponseData::SessionResponse { session_token })
        };

        Ok(response)
    }
}

impl transformers::ForeignTryFrom<payments_grpc::SdkNextAction> for SdkNextAction {
    type Error = error_stack::Report<UnifiedConnectorServiceError>;
    fn foreign_try_from(value: payments_grpc::SdkNextAction) -> Result<Self, Self::Error> {
        let next_action = match value {
            payments_grpc::SdkNextAction::Confirm | payments_grpc::SdkNextAction::Unspecified => {
                NextActionCall::Confirm
            }
            payments_grpc::SdkNextAction::PostSessionTokens => NextActionCall::PostSessionTokens,
        };

        Ok(Self {
            next_action,
            should_block_confirm: None,
        })
    }
}

impl transformers::ForeignTryFrom<payments_grpc::PaypalTransactionInfo> for PaypalTransactionInfo {
    type Error = error_stack::Report<UnifiedConnectorServiceError>;
    fn foreign_try_from(value: payments_grpc::PaypalTransactionInfo) -> Result<Self, Self::Error> {
        let flow = match value.flow() {
            payments_grpc::PaypalFlow::Unspecified => PaypalFlow::Checkout,
            payments_grpc::PaypalFlow::Checkout => PaypalFlow::Checkout,
        };

        let currency_code = common_enums::Currency::foreign_try_from(value.currency_code())?;
        let minor_total_price = MinorUnit::new(value.total_price);
        let required_amount_type = StringMajorUnitForConnector;

        let total_price = required_amount_type
            .convert(minor_total_price, currency_code)
            .change_context(UnifiedConnectorServiceError::CreateSdkSessionTokenFailure)?;

        Ok(Self {
            total_price,
            currency_code,
            flow,
        })
    }
}

impl transformers::ForeignTryFrom<payments_grpc::ClientAuthenticationTokenData> for SessionToken {
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        value: payments_grpc::ClientAuthenticationTokenData,
    ) -> Result<Self, Self::Error> {
        match value.sdk_type {
            Some(client_authentication_token_data::SdkType::GooglePay(
                gpay_session_token_response,
            )) => {
                let gpay_session = gpay_session_token_response
                    .google_pay_session
                    .ok_or(UnifiedConnectorServiceError::CreateSdkSessionTokenFailure)
                    .attach_printable(
                        "Missing Google Pay Session Token Response in UCS SdkSessionToken Response",
                    )?;

                let gpay_response = GooglePaySessionResponse::foreign_try_from(gpay_session)?;

                Ok(Self::GooglePay(Box::new(
                    GpaySessionTokenResponse::GooglePaySession(gpay_response),
                )))
            }
            Some(client_authentication_token_data::SdkType::ApplePay(
                apay_session_token_response,
            )) => {
                let apay_response = ApplepaySessionTokenResponse {
                    session_token_data: apay_session_token_response
                        .session_response
                        .as_ref()
                        .map(ApplePaySessionResponse::foreign_try_from)
                        .transpose()?,
                    payment_request_data: apay_session_token_response
                        .payment_request_data
                        .as_ref()
                        .map(ApplePayPaymentRequest::foreign_try_from)
                        .transpose()?,
                    connector: apay_session_token_response.connector.clone(),
                    sdk_next_action: SdkNextAction::foreign_try_from(
                        apay_session_token_response.sdk_next_action(),
                    )?,
                    delayed_session_token: apay_session_token_response.delayed_session_token,
                    connector_merchant_id: apay_session_token_response.connector_merchant_id,
                    connector_reference_id: apay_session_token_response.connector_reference_id,
                    connector_sdk_public_key: apay_session_token_response.connector_sdk_public_key,
                };

                Ok(Self::ApplePay(Box::new(apay_response)))
            }
            Some(client_authentication_token_data::SdkType::Paypal(
                paypal_session_token_response,
            )) => {
                let paypal_session_token_response = PaypalSessionTokenResponse {
                    session_token: paypal_session_token_response.session_token.clone(),
                    connector: paypal_session_token_response.connector.clone(),
                    sdk_next_action: SdkNextAction::foreign_try_from(
                        paypal_session_token_response.sdk_next_action(),
                    )?,
                    client_token: paypal_session_token_response.client_token,
                    transaction_info: paypal_session_token_response
                        .transaction_info
                        .map(PaypalTransactionInfo::foreign_try_from)
                        .transpose()?,
                    // todo UCS
                    data_user_id_token: None,
                    currency: None,
                    intent: None,
                };

                Ok(Self::Paypal(Box::new(paypal_session_token_response)))
            }
            _ => Err(UnifiedConnectorServiceError::CreateSdkSessionTokenFailure)
                .attach_printable("Missing session_token in UCS Sdk Session Token Response")?,
        }
    }
}

impl transformers::ForeignTryFrom<payments_grpc::ApplePayAddressParameters>
    for ApplePayAddressParameters
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;
    fn foreign_try_from(
        value: payments_grpc::ApplePayAddressParameters,
    ) -> Result<Self, Self::Error> {
        match value {
            payments_grpc::ApplePayAddressParameters::PostalAddress => Ok(Self::PostalAddress),
            payments_grpc::ApplePayAddressParameters::Phone => Ok(Self::Phone),
            payments_grpc::ApplePayAddressParameters::Email => Ok(Self::Email),
            payments_grpc::ApplePayAddressParameters::Unspecified => {
                Err(UnifiedConnectorServiceError::CreateSdkSessionTokenFailure)
                    .attach_printable("Unspecified ApplePayAddressParameters")?
            }
        }
    }
}

impl transformers::ForeignTryFrom<(&payments_grpc::AmountInfo, common_enums::Currency)>
    for AmountInfo
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;
    fn foreign_try_from(
        (value, currency_code): (&payments_grpc::AmountInfo, common_enums::Currency),
    ) -> Result<Self, Self::Error> {
        let minor_amount = MinorUnit::new(value.amount);
        let required_amount_type = StringMajorUnitForConnector;

        let amount = required_amount_type
            .convert(minor_amount, currency_code)
            .change_context(UnifiedConnectorServiceError::CreateSdkSessionTokenFailure)
            .attach_printable("Response amount conversion failed")?;

        Ok(Self {
            label: value.label.clone(),
            total_type: value.total_type.clone(),
            amount,
        })
    }
}

impl transformers::ForeignTryFrom<&payments_grpc::ThirdPartySdkSessionResponse>
    for ThirdPartySdkSessionResponse
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;
    fn foreign_try_from(
        value: &payments_grpc::ThirdPartySdkSessionResponse,
    ) -> Result<Self, Self::Error> {
        let secrets = value
            .secrets
            .as_ref()
            .ok_or(UnifiedConnectorServiceError::ResponseDeserializationFailed)?;

        Ok(Self {
            secrets: SecretInfoToInitiateSdk::foreign_try_from(secrets)?,
        })
    }
}

impl transformers::ForeignTryFrom<&payments_grpc::ApplePaySessionResponse>
    for ApplePaySessionResponse
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;
    fn foreign_try_from(
        value: &payments_grpc::ApplePaySessionResponse,
    ) -> Result<Self, Self::Error> {
        let third_party_sdk = value
            .third_party_sdk
            .as_ref()
            .ok_or(UnifiedConnectorServiceError::ResponseDeserializationFailed)
            .attach_printable("Missing third_party_sdk in ApplePaySessionResponse")?;

        let session_token_data = ThirdPartySdkSessionResponse::foreign_try_from(third_party_sdk)?;

        Ok(Self::ThirdPartySdk(session_token_data))
    }
}

impl transformers::ForeignTryFrom<&payments_grpc::ApplePayPaymentRequest>
    for ApplePayPaymentRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;
    fn foreign_try_from(
        value: &payments_grpc::ApplePayPaymentRequest,
    ) -> Result<Self, Self::Error> {
        let total = value
            .total
            .as_ref()
            .ok_or(UnifiedConnectorServiceError::ResponseDeserializationFailed)
            .attach_printable("Missing total in ApplePayPaymentRequest")?;

        let currency_code = common_enums::Currency::foreign_try_from(value.currency_code())?;
        let country_code = common_enums::CountryAlpha2::foreign_try_from(value.country_code())?;

        Ok(Self {
            country_code,
            currency_code,
            total: AmountInfo::foreign_try_from((total, currency_code))?,
            merchant_capabilities: if value.merchant_capabilities.is_empty() {
                None
            } else {
                Some(value.merchant_capabilities.clone())
            },
            supported_networks: if value.supported_networks.is_empty() {
                None
            } else {
                Some(value.supported_networks.clone())
            },
            merchant_identifier: value.merchant_identifier.clone(),
            required_billing_contact_fields: None,
            required_shipping_contact_fields: None,
            recurring_payment_request: None,
        })
    }
}

impl transformers::ForeignTryFrom<payments_grpc::GooglePaySessionResponse>
    for GooglePaySessionResponse
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;
    fn foreign_try_from(
        value: payments_grpc::GooglePaySessionResponse,
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            merchant_info: value
                .merchant_info
                .clone()
                .map(GpayMerchantInfo::foreign_try_from)
                .transpose()?
                .ok_or(UnifiedConnectorServiceError::CreateSdkSessionTokenFailure)
                .attach_printable("Missing merchant_info in GooglePaySessionResponse")?,
            shipping_address_required: value.shipping_address_required,
            email_required: value.email_required,
            shipping_address_parameters: value
                .shipping_address_parameters
                .map(GpayShippingAddressParameters::foreign_try_from)
                .transpose()?
                .ok_or(UnifiedConnectorServiceError::CreateSdkSessionTokenFailure)
                .attach_printable(
                    "Missing shipping_address_parameters in GooglePaySessionResponse",
                )?,
            allowed_payment_methods: value
                .allowed_payment_methods
                .clone()
                .into_iter()
                .map(GpayAllowedPaymentMethods::foreign_try_from)
                .collect::<Result<Vec<GpayAllowedPaymentMethods>, _>>()?,
            transaction_info: value
                .transaction_info
                .clone()
                .map(GpayTransactionInfo::foreign_try_from)
                .transpose()?
                .ok_or(UnifiedConnectorServiceError::CreateSdkSessionTokenFailure)
                .attach_printable("Missing transaction_info in GooglePaySessionResponse")?,
            delayed_session_token: value.delayed_session_token,
            connector: value.connector.clone(),
            sdk_next_action: SdkNextAction::foreign_try_from(value.sdk_next_action())?,
            secrets: value
                .secrets
                .as_ref()
                .map(SecretInfoToInitiateSdk::foreign_try_from)
                .transpose()?,
        })
    }
}

impl transformers::ForeignTryFrom<&payments_grpc::SecretInfoToInitiateSdk>
    for SecretInfoToInitiateSdk
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;
    fn foreign_try_from(
        value: &payments_grpc::SecretInfoToInitiateSdk,
    ) -> Result<Self, Self::Error> {
        let display = value
            .display
            .clone()
            .map(|display| display.expose().into())
            .ok_or(UnifiedConnectorServiceError::CreateSdkSessionTokenFailure)
            .attach_printable("Missing display in SecretInfoToInitiateSdk")?;
        let payment = value.payment.clone().map(|payment| payment.expose().into());

        Ok(Self { display, payment })
    }
}

impl transformers::ForeignTryFrom<payments_grpc::GpayBillingAddressFormat>
    for GpayBillingAddressFormat
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;
    fn foreign_try_from(
        value: payments_grpc::GpayBillingAddressFormat,
    ) -> Result<Self, Self::Error> {
        match value {
            payments_grpc::GpayBillingAddressFormat::BillingAddressFormatMin => Ok(Self::MIN),
            payments_grpc::GpayBillingAddressFormat::BillingAddressFormatFull => Ok(Self::FULL),
            payments_grpc::GpayBillingAddressFormat::BillingAddressFormatUnspecified => {
                Err(UnifiedConnectorServiceError::CreateSdkSessionTokenFailure)
                    .attach_printable("Unspecified GpayBillingAddressFormat")?
            }
        }
    }
}

impl transformers::ForeignTryFrom<payments_grpc::GpayMerchantInfo> for GpayMerchantInfo {
    type Error = error_stack::Report<UnifiedConnectorServiceError>;
    fn foreign_try_from(value: payments_grpc::GpayMerchantInfo) -> Result<Self, Self::Error> {
        Ok(Self {
            merchant_id: value.merchant_id,
            merchant_name: value.merchant_name,
        })
    }
}

impl transformers::ForeignTryFrom<payments_grpc::GpayShippingAddressParameters>
    for GpayShippingAddressParameters
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;
    fn foreign_try_from(
        value: payments_grpc::GpayShippingAddressParameters,
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            phone_number_required: value.phone_number_required,
        })
    }
}

impl transformers::ForeignTryFrom<payments_grpc::GpayAllowedPaymentMethods>
    for GpayAllowedPaymentMethods
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;
    fn foreign_try_from(
        value: payments_grpc::GpayAllowedPaymentMethods,
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            payment_method_type: value.payment_method_type,
            parameters: value
                .parameters
                .map(GpayAllowedMethodsParameters::foreign_try_from)
                .transpose()?
                .ok_or(UnifiedConnectorServiceError::CreateSdkSessionTokenFailure)
                .attach_printable("Missing GpayAllowedPaymentMethods parameters")?,
            tokenization_specification: value
                .tokenization_specification
                .map(GpayTokenizationSpecification::foreign_try_from)
                .transpose()?
                .ok_or(UnifiedConnectorServiceError::CreateSdkSessionTokenFailure)
                .attach_printable("Missing GpayAllowedPaymentMethods tokenization_specification")?,
        })
    }
}

impl transformers::ForeignTryFrom<payments_grpc::GpayAllowedMethodsParameters>
    for GpayAllowedMethodsParameters
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;
    fn foreign_try_from(
        value: payments_grpc::GpayAllowedMethodsParameters,
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            allowed_auth_methods: value.allowed_auth_methods,
            allowed_card_networks: value.allowed_card_networks,
            billing_address_required: value.billing_address,
            billing_address_parameters: value
                .billing_address_parameters
                .map(GpayBillingAddressParameters::foreign_try_from)
                .transpose()?,
            assurance_details_required: value.assurance_details,
            allow_credit_cards: None,
        })
    }
}

impl transformers::ForeignTryFrom<payments_grpc::GpayBillingAddressParameters>
    for GpayBillingAddressParameters
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;
    fn foreign_try_from(
        value: payments_grpc::GpayBillingAddressParameters,
    ) -> Result<Self, Self::Error> {
        let format = GpayBillingAddressFormat::foreign_try_from(value.format())?;
        Ok(Self {
            phone_number_required: value.phone_number,
            format,
        })
    }
}

impl transformers::ForeignTryFrom<payments_grpc::GpayTokenizationSpecification>
    for GpayTokenizationSpecification
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;
    fn foreign_try_from(
        value: payments_grpc::GpayTokenizationSpecification,
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            token_specification_type: GooglePayTokenizationSpecificationType::from_str(
                &value.token_specification_type,
            )
            .change_context(UnifiedConnectorServiceError::ParsingFailed)
            .attach_printable("invalid gpay token_specification_type received from ucs")?,
            parameters: value
                .parameters
                .map(GpayTokenParameters::foreign_try_from)
                .transpose()?
                .ok_or(UnifiedConnectorServiceError::CreateSdkSessionTokenFailure)
                .attach_printable("Missing GpayTokenizationSpecification parameters")?,
        })
    }
}

impl transformers::ForeignTryFrom<payments_grpc::GpayTokenParameters> for GpayTokenParameters {
    type Error = error_stack::Report<UnifiedConnectorServiceError>;
    fn foreign_try_from(value: payments_grpc::GpayTokenParameters) -> Result<Self, Self::Error> {
        Ok(Self {
            gateway: value.gateway,
            gateway_merchant_id: value.gateway_merchant_id,
            stripe_version: None,
            stripe_publishable_key: None,
            protocol_version: value.protocol_version,
            public_key: value.public_key.map(|pk| pk.expose().into()),
        })
    }
}

impl transformers::ForeignTryFrom<payments_grpc::GpayTransactionInfo> for GpayTransactionInfo {
    type Error = error_stack::Report<UnifiedConnectorServiceError>;
    fn foreign_try_from(value: payments_grpc::GpayTransactionInfo) -> Result<Self, Self::Error> {
        let currency_code = common_enums::Currency::foreign_try_from(value.currency_code())?;
        let country_code = common_enums::CountryAlpha2::foreign_try_from(value.country_code())?;
        let minor_total_price = MinorUnit::new(value.total_price);
        let required_amount_type = StringMajorUnitForConnector;

        let total_price = required_amount_type
            .convert(minor_total_price, currency_code)
            .change_context(UnifiedConnectorServiceError::CreateSdkSessionTokenFailure)
            .attach_printable("Response amount conversion failed")?;

        Ok(Self {
            country_code,
            currency_code,
            total_price_status: value.total_price_status,
            total_price,
        })
    }
}

impl
    transformers::ForeignTryFrom<(
        payments_grpc::PaymentMethodAuthenticationServiceAuthenticateResponse,
        AttemptStatus,
    )> for Result<(PaymentsResponseData, AttemptStatus), ErrorResponse>
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;
    fn foreign_try_from(
        (response, prev_status): (
            payments_grpc::PaymentMethodAuthenticationServiceAuthenticateResponse,
            AttemptStatus,
        ),
    ) -> Result<Self, Self::Error> {
        let authentication_data = response
            .authentication_data
            .clone()
            .map(router_request_types::UcsAuthenticationData::foreign_try_from)
            .transpose()?
            .map(Box::new);

        let connector_transaction_id = response
            .connector_transaction_id
            .as_ref()
            .map(|id| router_request_types::ResponseId::ConnectorTransactionId(id.clone()))
            .unwrap_or(router_request_types::ResponseId::NoResponseId);

        // Connector feature data (e.g. a handle token minted by the authenticate leg) must
        // survive this conversion even when no redirect is returned, so it is parsed
        // independently of redirection_data.
        let feature_metadata = response.connector_feature_data.clone().and_then(|secret| {
            let exposed = secret.expose();
            serde_json::from_str(&exposed)
                .map_err(|e| {
                    tracing::warn!(
                        serialization_error = ?e,
                        metadata = ?response.connector_feature_data,
                        "Failed to parse connector_metadata as JSON value"
                    );
                    e
                })
                .ok()
        });
        let (connector_metadata, redirection_data) = match response.redirection_data.clone() {
            Some(redirection_data) => match redirection_data.form_type {
                Some(ref form_type) => match form_type {
                    payments_grpc::redirect_form::FormType::Uri(uri) => {
                        let sdk_uri_info = api_models::payments::SdkUpiUriInformation {
                            sdk_uri: uri.uri.clone(),
                        };
                        (
                            Some(
                                sdk_uri_info
                                    .encode_to_value()
                                    .change_context(UnifiedConnectorServiceError::ParsingFailed)
                                    .attach_printable(
                                        "Failed to serialize SdkUpiUriInformation to JSON value",
                                    )?,
                            ),
                            None,
                        )
                    }
                    _ => (
                        feature_metadata,
                        Some(RedirectForm::foreign_try_from(redirection_data)).transpose()?,
                    ),
                },
                None => (feature_metadata, None),
            },
            None => (feature_metadata, None),
        };

        let status_code = convert_connector_service_status_code(response.status_code)?;

        let response = if let Some(error_info) = response.error.as_ref() {
            let attempt_status = match response.status() {
                payments_grpc::PaymentStatus::Unspecified => None,
                _ => Some(AttemptStatus::foreign_try_from((
                    response.status(),
                    prev_status,
                ))?),
            };

            Err(ErrorResponse {
                code: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.code.clone())
                    .ok_or(
                        error_stack::Report::new(
                            UnifiedConnectorServiceError::ResponseDeserializationFailed,
                        )
                        .attach_printable("Missing error code in UCS response ErrorInfo"),
                    )?,
                message: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.message.clone())
                    .ok_or(
                        error_stack::Report::new(
                            UnifiedConnectorServiceError::ResponseDeserializationFailed,
                        )
                        .attach_printable("Missing error message in UCS response ErrorInfo"),
                    )?,
                reason: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.reason.clone()),
                status_code,
                attempt_status,
                connector_transaction_id: connector_transaction_id.get_optional_response_id(),
                connector_response_reference_id: response.merchant_order_id.clone(),
                network_decline_code: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.decline_code.clone())
                }),
                network_advice_code: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.advice_code.clone())
                }),
                network_error_message: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.error_message.clone())
                }),
                connector_metadata: None,
            })
        } else {
            let status = AttemptStatus::foreign_try_from((response.status(), prev_status))?;

            Ok((
                PaymentsResponseData::TransactionResponse {
                    resource_id: connector_transaction_id,
                    redirection_data: Box::new(redirection_data),
                    mandate_reference: Box::new(None),
                    connector_metadata,
                    network_txn_id: response.network_transaction_id.clone(),
                    network_txn_link_id: None,
                    connector_response_reference_id: response.merchant_order_id.clone(),
                    payment_account_reference: None,
                    incremental_authorization_allowed: None,
                    authentication_data,
                    charges: None,
                },
                status,
            ))
        };

        Ok(response)
    }
}

impl transformers::ForeignTryFrom<common_types::payments::CustomerAcceptance>
    for payments_grpc::CustomerAcceptance
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        customer_acceptance: common_types::payments::CustomerAcceptance,
    ) -> Result<Self, Self::Error> {
        let acceptance_type = match customer_acceptance.acceptance_type {
            common_types::payments::AcceptanceType::Online => payments_grpc::AcceptanceType::Online,
            common_types::payments::AcceptanceType::Offline => {
                payments_grpc::AcceptanceType::Offline
            }
        };

        let online_mandate_details =
            customer_acceptance
                .online
                .map(|online| payments_grpc::OnlineMandate {
                    ip_address: online.ip_address.map(|ip| ip.peek().to_string()),
                    user_agent: online.user_agent,
                });

        Ok(Self {
            acceptance_type: acceptance_type.into(),
            accepted_at: customer_acceptance
                .accepted_at
                .map(|dt| dt.assume_utc().unix_timestamp())
                .unwrap_or_default(),
            online_mandate_details,
        })
    }
}

impl transformers::ForeignTryFrom<&MandateData> for payments_grpc::SetupMandateDetails {
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(mandate_data: &MandateData) -> Result<Self, Self::Error> {
        let customer_acceptance = mandate_data
            .customer_acceptance
            .clone()
            .map(payments_grpc::CustomerAcceptance::foreign_try_from)
            .transpose()?;

        // Map the mandate_type from domain type to grpc type
        let mandate_type = mandate_data
            .mandate_type
            .as_ref()
            .map(|domain_mandate_type|
                     -> Result<_, error_stack::Report<UnifiedConnectorServiceError>> {
                match domain_mandate_type {
                    MandateDataType::SingleUse(amount_data) => {
                        let currency =
                            payments_grpc::Currency::foreign_try_from(amount_data.currency)?;
                        Ok(payments_grpc::MandateType {
                            mandate_type: Some(
                                payments_grpc::mandate_type::MandateType::SingleUse(
                                    #[allow(deprecated)]
                                    payments_grpc::MandateAmountData {
                                        amount: Some(amount_data.amount.get_amount_as_i64()),
                                        amount_type: None,
                                        amount_money: Some(payments_grpc::Money {
                                            minor_amount: amount_data
                                                .amount
                                                .get_amount_as_i64(),
                                            currency: currency.into(),
                                        }),
                                        frequency: None,
                                        currency: Some(currency.into()),
                                        start_date: amount_data.start_date.map(
                                            |dt: time::PrimitiveDateTime| {
                                                dt.assume_utc().unix_timestamp()
                                            },
                                        ),
                                        end_date: amount_data.end_date.map(
                                            |dt: time::PrimitiveDateTime| {
                                                dt.assume_utc().unix_timestamp()
                                            },
                                        ),
                                        initial_billing_amount: None,
                                        external_subscription_id: None,
                                        billing_cycle: None,
                                        description: None,
                                        next_billing_date: None,
                                        // Hyperswitch setup-mandate requests do not carry mandate status.
                                        mandate_status: payments_grpc::MandateStatus::Unspecified
                                            .into(),
                                    },
                                ),
                            ),
                        })
                    }
                    MandateDataType::MultiUse(amount_data_opt) => {
                        let mandate_type_inner = amount_data_opt
                            .as_ref()
                            .map(|amount_data| {
                                let currency = payments_grpc::Currency::foreign_try_from(
                                    amount_data.currency,
                                )?;
                                Ok::<_, error_stack::Report<UnifiedConnectorServiceError>>(
                                    payments_grpc::mandate_type::MandateType::MultiUse(
                                        #[allow(deprecated)]
                                        payments_grpc::MandateAmountData {
                                            amount: Some(amount_data.amount.get_amount_as_i64()),
                                            amount_type: None,
                                            amount_money: Some(payments_grpc::Money {
                                                minor_amount: amount_data
                                                    .amount
                                                    .get_amount_as_i64(),
                                                currency: currency.into(),
                                            }),
                                            frequency: None,
                                            currency: Some(currency.into()),
                                            start_date: amount_data.start_date.map(
                                                |dt: time::PrimitiveDateTime| {
                                                    dt.assume_utc().unix_timestamp()
                                                },
                                            ),
                                            end_date: amount_data.end_date.map(
                                                |dt: time::PrimitiveDateTime| {
                                                    dt.assume_utc().unix_timestamp()
                                                },
                                            ),
                                            initial_billing_amount: None,
                                            external_subscription_id: None,
                                            billing_cycle: None,
                                            description: None,
                                            next_billing_date: None,
                                            // Hyperswitch setup-mandate requests do not carry mandate status.
                                            mandate_status:
                                                payments_grpc::MandateStatus::Unspecified.into(),
                                        },
                                    ),
                                )
                            })
                            .transpose()?;
                        Ok(payments_grpc::MandateType {
                            mandate_type: mandate_type_inner,
                        })
                    }
                }
            })
            .transpose()?;

        Ok(Self {
            update_mandate_id: mandate_data.update_mandate_id.clone(),
            customer_acceptance,
            mandate_type,
        })
    }
}

impl ForeignFrom<common_enums::MitCategory> for payments_grpc::MitCategory {
    fn foreign_from(mit_category: common_enums::MitCategory) -> Self {
        match mit_category {
            common_enums::MitCategory::Installment => Self::InstallmentMit,
            common_enums::MitCategory::Recurring => Self::RecurringMit,
            common_enums::MitCategory::Subscription => Self::SubscriptionMit,
            common_enums::MitCategory::Resubmission => Self::ResubmissionMit,
            common_enums::MitCategory::Unscheduled => Self::UnscheduledMit,
        }
    }
}

impl ForeignFrom<&SyncRequestType> for payments_grpc::SyncRequestType {
    fn foreign_from(sync_type: &SyncRequestType) -> Self {
        match sync_type {
            SyncRequestType::MultipleCaptureSync(_) => Self::MultipleCaptureSync,
            SyncRequestType::SinglePaymentSync => Self::SinglePaymentSync,
        }
    }
}

impl ForeignFrom<common_enums::Tokenization> for payments_grpc::Tokenization {
    fn foreign_from(tokenization: common_enums::Tokenization) -> Self {
        match tokenization {
            common_enums::Tokenization::TokenizeAtPsp => Self::TokenizeAtPsp,
            common_enums::Tokenization::SkipPsp => Self::SkipPsp,
        }
    }
}

impl ForeignFrom<payments_grpc::AuthorizationStatus> for AuthorizationStatus {
    fn foreign_from(grpc_status: payments_grpc::AuthorizationStatus) -> Self {
        match grpc_status {
            payments_grpc::AuthorizationStatus::AuthorizationSuccess => Self::Success,
            payments_grpc::AuthorizationStatus::AuthorizationFailure => Self::Failure,
            payments_grpc::AuthorizationStatus::AuthorizationProcessing => Self::Processing,
            payments_grpc::AuthorizationStatus::AuthorizationUnresolved => Self::Unresolved,
            payments_grpc::AuthorizationStatus::Unspecified => Self::Processing,
        }
    }
}

impl ForeignFrom<&common_types::payments::BillingDescriptor> for payments_grpc::BillingDescriptor {
    fn foreign_from(billing_descriptor: &common_types::payments::BillingDescriptor) -> Self {
        Self {
            name: billing_descriptor
                .name
                .clone()
                .map(|name| name.expose().into()),
            city: billing_descriptor
                .city
                .clone()
                .map(|city| city.expose().into()),
            phone: billing_descriptor
                .phone
                .clone()
                .map(|phone| phone.expose().into()),
            statement_descriptor: billing_descriptor.statement_descriptor.clone(),
            statement_descriptor_suffix: billing_descriptor.statement_descriptor_suffix.clone(),
            reference: billing_descriptor.reference.clone(),
        }
    }
}

#[cfg(feature = "payouts")]
impl ForeignFrom<&common_types::payouts::PayoutsBillingDescriptor>
    for payments_grpc::BillingDescriptor
{
    fn foreign_from(billing_descriptor: &common_types::payouts::PayoutsBillingDescriptor) -> Self {
        Self {
            name: None,
            city: None,
            phone: None,
            statement_descriptor: billing_descriptor.statement_descriptor.clone(),
            statement_descriptor_suffix: None,
            reference: billing_descriptor.reference.clone(),
        }
    }
}

impl transformers::ForeignTryFrom<&common_enums::PaymentChannel> for payments_grpc::PaymentChannel {
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        payment_channel: &common_enums::PaymentChannel,
    ) -> Result<Self, Self::Error> {
        match payment_channel {
            common_enums::PaymentChannel::MailOrder => Ok(Self::MailOrder),
            common_enums::PaymentChannel::Ecommerce => Ok(Self::Ecommerce),
            common_enums::PaymentChannel::TelephoneOrder => Ok(Self::TelephoneOrder),
            common_enums::PaymentChannel::Other(_) => Err(
                UnifiedConnectorServiceError::RequestEncodingFailedWithReason(
                    "This payment channel variant is not yet supported".to_string(),
                ),
            )?,
        }
    }
}

impl
    transformers::ForeignTryFrom<
        payments_grpc::MerchantAuthenticationServiceCreateServerSessionAuthenticationTokenResponse,
    > for Result<PaymentsResponseData, ErrorResponse>
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        response: payments_grpc::MerchantAuthenticationServiceCreateServerSessionAuthenticationTokenResponse,
    ) -> Result<Self, Self::Error> {
        let status_code = convert_connector_service_status_code(response.status_code)?;

        let response = if let Some(error_info) = response.error.as_ref() {
            Err(ErrorResponse {
                code: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.code.clone())
                    .ok_or(
                        error_stack::Report::new(
                            UnifiedConnectorServiceError::ResponseDeserializationFailed,
                        )
                        .attach_printable("Missing error code in UCS response ErrorInfo"),
                    )?,
                message: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.message.clone())
                    .ok_or(
                        error_stack::Report::new(
                            UnifiedConnectorServiceError::ResponseDeserializationFailed,
                        )
                        .attach_printable("Missing error message in UCS response ErrorInfo"),
                    )?,
                reason: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.reason.clone()),
                status_code,
                attempt_status: None,
                connector_transaction_id: None,
                connector_response_reference_id: None,
                network_decline_code: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.decline_code.clone())
                }),
                network_advice_code: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.advice_code.clone())
                }),
                network_error_message: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.error_message.clone())
                }),
                connector_metadata: None,
            })
        } else {
            Ok(PaymentsResponseData::SessionTokenResponse {
                session_token: response.session_token.clone(),
            })
        };

        Ok(response)
    }
}

impl
    transformers::ForeignTryFrom<
        &hyperswitch_interfaces::webhooks::IncomingWebhookRequestDetails<'_>,
    > for payments_grpc::RequestDetails
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        request_details: &hyperswitch_interfaces::webhooks::IncomingWebhookRequestDetails<'_>,
    ) -> Result<Self, Self::Error> {
        let headers_map = request_details
            .headers
            .iter()
            .map(|(key, value)| {
                let value_string = value.to_str().unwrap_or_default().to_string();
                (key.as_str().to_string(), value_string)
            })
            .collect();

        Ok(Self {
            method: 1, // POST method for webhooks
            uri: Some(request_details.uri.to_string()),
            body: request_details.body.to_vec(),
            headers: headers_map,
            query_params: Some(request_details.query_params.clone()),
        })
    }
}

impl
    transformers::ForeignTryFrom<
        &hyperswitch_interfaces::webhooks::IncomingWebhookRequestDetails<'_>,
    > for EventServiceParseRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        request_details: &hyperswitch_interfaces::webhooks::IncomingWebhookRequestDetails<'_>,
    ) -> Result<Self, Self::Error> {
        let request_details_grpc =
            <payments_grpc::RequestDetails as transformers::ForeignTryFrom<_>>::foreign_try_from(
                request_details,
            )?;
        Ok(Self {
            request_details: Some(request_details_grpc),
        })
    }
}

pub fn build_handle_event_request(
    request_details: &hyperswitch_interfaces::webhooks::IncomingWebhookRequestDetails<'_>,
    webhook_secrets: Option<payments_grpc::WebhookSecrets>,
    event_context: Option<payments_grpc::EventContext>,
    merchant_event_id: String,
) -> Result<EventServiceHandleRequest, error_stack::Report<UnifiedConnectorServiceError>> {
    let request_details_grpc = <payments_grpc::RequestDetails as transformers::ForeignTryFrom<
        _,
    >>::foreign_try_from(request_details)?;
    Ok(EventServiceHandleRequest {
        merchant_event_id: Some(merchant_event_id),
        request_details: Some(request_details_grpc),
        webhook_secrets,
        access_token: None,
        event_context,
    })
}

// ============================================================================
// REFUND TRANSFORMERS
// ============================================================================

/// Transform RouterData for Execute refund into UCS PaymentServiceRefundRequest
impl
    transformers::ForeignTryFrom<(
        &RouterData<Execute, RefundsData, RefundsResponseData>,
        Option<&api_models::payments::MultiCurrencyProcessingAmountData>,
    )> for payments_grpc::PaymentServiceRefundRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        (router_data, settlement): (
            &RouterData<Execute, RefundsData, RefundsResponseData>,
            Option<&api_models::payments::MultiCurrencyProcessingAmountData>,
        ),
    ) -> Result<Self, Self::Error> {
        let currency = payments_grpc::Currency::foreign_try_from(router_data.request.currency)?;

        // Convert connector_metadata to gRPC format
        let connector_metadata = router_data
            .request
            .connector_metadata
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .change_context(UnifiedConnectorServiceError::RequestEncodingFailed)?
            .map(|s| s.into());

        // Convert refund_connector_metadata to gRPC format
        let refund_metadata = router_data
            .request
            .refund_connector_metadata
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .change_context(UnifiedConnectorServiceError::RequestEncodingFailed)?
            .map(|s| s.into());

        let state = router_data
            .access_token
            .as_ref()
            .map(ConnectorState::foreign_from);

        let payment_method_type = router_data
            .payment_method_type
            .map(payments_grpc::PaymentMethodType::foreign_try_from)
            .transpose()?
            .map(|payment_method_type| payment_method_type.into());

        let payment_method = router_data
            .request
            .payment_method_data
            .clone()
            .map(|payment_method_data| {
                unified_connector_service::build_unified_connector_service_payment_method(
                    payment_method_data,
                    router_data.payment_method_type,
                    router_data.payment_method_token.as_ref(),
                    router_data.connector_meta_data.as_ref(),
                )
            })
            .transpose()?;
        let currency_conversion_data = convert_operation_currency_conversion_data(settlement)?;

        let original_authorization_data =
            build_original_authorization_data(OriginalAuthorizationDetails {
                network_transaction_id: router_data.request.network_transaction_id.as_ref(),
                network_transaction_link_id: router_data
                    .request
                    .network_transaction_link_id
                    .as_ref(),
                additional_payment_method_data: router_data
                    .request
                    .additional_payment_method_data
                    .as_ref(),
                setup_future_usage: router_data.request.setup_future_usage,
                customer_acceptance: router_data.request.customer_acceptance.as_ref(),
                mit_category: router_data.request.mit_category,
                off_session: router_data.request.off_session,
                is_stored_credential: router_data.request.is_stored_credential,
            })?;

        Ok(Self {
            split_settlement_refund: None,
            split_refunds: router_data
                .request
                .split_refunds
                .as_ref()
                .map(payments_grpc::SplitRefundsDetails::foreign_from),
            // refund_id for every connector except those that store their own refund reference
            // (e.g. Rapid Connect's numeric RefNum), see construct_refund_router_data
            merchant_refund_id: Some(router_data.connector_request_reference_id.clone()),
            connector_transaction_id: router_data.request.connector_transaction_id.clone(),
            payment_amount: router_data.request.payment_amount,
            refund_amount: Some(payments_grpc::Money {
                minor_amount: router_data.request.minor_refund_amount.get_amount_as_i64(),
                currency: currency.into(),
            }),
            reason: router_data.request.reason.clone(),
            webhook_url: router_data
                .request
                .webhook_url
                .clone()
                .map(ExposeInterface::expose),
            merchant_account_id: router_data
                .request
                .merchant_account_id
                .as_ref()
                .map(|id| id.clone().expose().clone()),
            capture_method: router_data
                .request
                .capture_method
                .map(payments_grpc::CaptureMethod::foreign_try_from)
                .transpose()
                .map_err(|_| {
                    UnifiedConnectorServiceError::RequestEncodingFailedWithReason(
                        "Failed to convert capture method".to_string(),
                    )
                })?
                .map(i32::from),
            connector_feature_data: connector_metadata,
            refund_metadata,
            browser_info: router_data
                .request
                .browser_info
                .clone()
                .map(payments_grpc::BrowserInformation::foreign_try_from)
                .transpose()
                .map_err(|_| {
                    UnifiedConnectorServiceError::RequestEncodingFailedWithReason(
                        "Failed to convert browser info".to_string(),
                    )
                })?,
            state,
            metadata: None,
            test_mode: router_data.test_mode,
            payment_method_type,
            customer_id: router_data
                .customer_id
                .as_ref()
                .map(|id| id.get_string_repr().to_string()),
            merchant_request_id: None,
            // Connector-side identifier of the original payment this refund targets. Mirrors how
            // Capture/Void send `merchant_capture_id`/`merchant_void_id`: the reference the
            // original attempt was sent to the connector with.
            connector_order_id: router_data
                .request
                .payment_connector_request_reference_id
                .clone(),
            payment_method,
            currency_conversion_data,
            original_authorization_data,
        })
    }
}

/// Transform RouterData for RSync refund into UCS RefundServiceGetRequest
impl transformers::ForeignTryFrom<&RouterData<RSync, RefundsData, RefundsResponseData>>
    for payments_grpc::RefundServiceGetRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        router_data: &RouterData<RSync, RefundsData, RefundsResponseData>,
    ) -> Result<Self, Self::Error> {
        let state = router_data
            .access_token
            .as_ref()
            .map(ConnectorState::foreign_from);

        let payment_method_type = router_data
            .payment_method_type
            .map(payments_grpc::PaymentMethodType::foreign_try_from)
            .transpose()?
            .map(|payment_method_type| payment_method_type.into());

        Ok(Self {
            split_refunds: router_data
                .request
                .split_refunds
                .as_ref()
                .map(payments_grpc::SplitRefundsDetails::foreign_from),
            merchant_refund_id: Some(router_data.connector_request_reference_id.clone()),
            connector_transaction_id: router_data.request.connector_transaction_id.clone(),
            refund_id: router_data.request.connector_refund_id.clone().ok_or(
                UnifiedConnectorServiceError::RequestEncodingFailedWithReason(
                    "Missing connector_refund_id for refund sync operation".to_string(),
                ),
            )?,
            refund_amount: Some(payments_grpc::Money {
                minor_amount: router_data.request.minor_refund_amount.get_amount_as_i64(),
                currency: i32::from(payments_grpc::Currency::foreign_try_from(
                    router_data.request.currency,
                )?),
            }),
            connector_refund_id: router_data.request.connector_refund_id.clone().ok_or(
                UnifiedConnectorServiceError::RequestEncodingFailedWithReason(
                    "Missing connector_refund_id for refund sync operation".to_string(),
                ),
            )?,
            refund_reason: router_data.request.reason.clone(),
            browser_info: router_data
                .request
                .browser_info
                .clone()
                .map(payments_grpc::BrowserInformation::foreign_try_from)
                .transpose()
                .map_err(|_| {
                    UnifiedConnectorServiceError::RequestEncodingFailedWithReason(
                        "Failed to convert browser info".to_string(),
                    )
                })?,
            state,
            refund_metadata: router_data
                .request
                .refund_connector_metadata
                .as_ref()
                .map(serde_json::to_string)
                .transpose()
                .change_context(UnifiedConnectorServiceError::RequestEncodingFailed)?
                .map(|s| s.into()),
            test_mode: router_data.test_mode,
            payment_method_type,
            connector_feature_data: None,
            merchant_request_id: None,
            // Connector-side identifier of the original payment this refund sync targets.
            connector_order_id: router_data
                .request
                .payment_connector_request_reference_id
                .clone(),
        })
    }
}

impl transformers::ForeignTryFrom<&RouterData<VoidPostRefund, RefundsData, RefundsResponseData>>
    for payments_grpc::RefundServiceVoidPostRefundRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        router_data: &RouterData<VoidPostRefund, RefundsData, RefundsResponseData>,
    ) -> Result<Self, Self::Error> {
        let state = router_data
            .access_token
            .as_ref()
            .map(ConnectorState::foreign_from);
        let payment_method_type = router_data
            .payment_method_type
            .map(payments_grpc::PaymentMethodType::foreign_try_from)
            .transpose()?
            .map(Into::into);

        Ok(Self {
            merchant_refund_id: Some(router_data.connector_request_reference_id.clone()),
            connector_refund_id: router_data.request.connector_refund_id.clone().ok_or(
                UnifiedConnectorServiceError::RequestEncodingFailedWithReason(
                    "Missing connector_refund_id for refund reverse operation".to_string(),
                ),
            )?,
            cancellation_reason: router_data.request.reason.clone(),
            browser_info: router_data
                .request
                .browser_info
                .clone()
                .map(payments_grpc::BrowserInformation::foreign_try_from)
                .transpose()
                .map_err(|_| {
                    UnifiedConnectorServiceError::RequestEncodingFailedWithReason(
                        "Failed to convert browser info".to_string(),
                    )
                })?,
            refund_metadata: router_data
                .request
                .refund_connector_metadata
                .as_ref()
                .map(serde_json::to_string)
                .transpose()
                .change_context(UnifiedConnectorServiceError::RequestEncodingFailed)?
                .map(Into::into),
            state,
            test_mode: router_data.test_mode,
            payment_method_type,
            connector_feature_data: router_data
                .request
                .connector_metadata
                .as_ref()
                .map(serde_json::to_string)
                .transpose()
                .change_context(UnifiedConnectorServiceError::RequestEncodingFailed)?
                .map(Into::into),
            merchant_request_id: None,
            connector_order_id: Some(router_data.request.connector_transaction_id.clone()),
            payment_method: None,
            refund_amount: None,
        })
    }
}

/// Transform UCS RefundResponse into Result<RefundsResponseData, ErrorResponse>.
/// prev_status is the refund status prior to the UCS call; it is used as a fallback when UCS
/// returns Unspecified (i.e. an unknown connector refund status) so the DB state is not corrupted.
impl transformers::ForeignTryFrom<(payments_grpc::RefundResponse, RefundStatus)>
    for Result<RefundsResponseData, ErrorResponse>
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        (response, prev_status): (payments_grpc::RefundResponse, RefundStatus),
    ) -> Result<Self, Self::Error> {
        let status_code = convert_connector_service_status_code(response.status_code)?;

        let response = if let Some(error_info) = response.error.as_ref() {
            Err(ErrorResponse {
                code: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.code.clone())
                    .ok_or(
                        error_stack::Report::new(
                            UnifiedConnectorServiceError::ResponseDeserializationFailed,
                        )
                        .attach_printable("Missing error code in UCS response ErrorInfo"),
                    )?,
                message: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.message.clone())
                    .ok_or(
                        error_stack::Report::new(
                            UnifiedConnectorServiceError::ResponseDeserializationFailed,
                        )
                        .attach_printable("Missing error message in UCS response ErrorInfo"),
                    )?,
                reason: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.reason.clone()),
                status_code,
                attempt_status: None,
                connector_transaction_id: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.connector_transaction_id.clone()),
                connector_response_reference_id: None,
                network_decline_code: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.decline_code.clone())
                }),
                network_advice_code: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.advice_code.clone())
                }),
                network_error_message: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.error_message.clone())
                }),
                connector_metadata: None,
            })
        } else {
            let refund_status = RefundStatus::foreign_try_from((response.status(), prev_status))?;

            Ok(RefundsResponseData {
                connector_refund_id: response.connector_refund_id,
                refund_status,
            })
        };

        Ok(response)
    }
}

impl transformers::ForeignTryFrom<&RouterData<api::Void, PaymentsCancelData, PaymentsResponseData>>
    for payments_grpc::PaymentServiceVoidRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        router_data: &RouterData<api::Void, PaymentsCancelData, PaymentsResponseData>,
    ) -> Result<Self, Self::Error> {
        let browser_info = router_data
            .request
            .browser_info
            .clone()
            .map(payments_grpc::BrowserInformation::foreign_try_from)
            .transpose()?;

        let currency = payments_grpc::Currency::foreign_try_from(
            router_data.request.currency.unwrap_or_default(),
        )?;
        let state = router_data
            .access_token
            .as_ref()
            .map(ConnectorState::foreign_from);

        let payment_method = router_data
            .request
            .payment_method_data
            .clone()
            .map(|payment_method_data| {
                unified_connector_service::build_unified_connector_service_payment_method(
                    payment_method_data,
                    router_data.payment_method_type,
                    router_data.payment_method_token.as_ref(),
                    router_data.connector_meta_data.as_ref(),
                )
            })
            .transpose()?;

        let original_authorization_data =
            build_original_authorization_data(OriginalAuthorizationDetails {
                network_transaction_id: router_data.request.network_transaction_id.as_ref(),
                network_transaction_link_id: router_data
                    .request
                    .network_transaction_link_id
                    .as_ref(),
                additional_payment_method_data: router_data
                    .request
                    .additional_payment_method_data
                    .as_ref(),
                setup_future_usage: router_data.request.setup_future_usage,
                customer_acceptance: router_data.request.customer_acceptance.as_ref(),
                mit_category: router_data.request.mit_category,
                off_session: router_data.request.off_session,
                is_stored_credential: router_data.request.is_stored_credential,
            })?;

        Ok(Self {
            merchant_void_id: Some(router_data.connector_request_reference_id.clone()),
            original_authorization_data,
            connector_transaction_id: router_data.request.connector_transaction_id.clone(),
            cancellation_reason: router_data.request.cancellation_reason.clone(),
            all_keys_required: None,
            browser_info,
            amount: Some(payments_grpc::Money {
                minor_amount: router_data.request.amount.unwrap_or_default(),
                currency: currency.into(),
            }),
            metadata: router_data
                .request
                .metadata
                .as_ref()
                .map(serde_json::to_string)
                .transpose()
                .change_context(UnifiedConnectorServiceError::RequestEncodingFailed)?
                .map(|s| s.into()),
            state,
            connector_feature_data: router_data
                .request
                .connector_meta
                .as_ref()
                .map(serde_json::to_string)
                .transpose()
                .change_context(UnifiedConnectorServiceError::RequestEncodingFailed)?
                .map(|s| s.into()),
            test_mode: router_data.test_mode,
            merchant_order_id: router_data.request.merchant_order_reference_id.clone(),
            merchant_request_id: None,
            split_payments: router_data
                .request
                .split_payments
                .as_ref()
                .map(payments_grpc::SplitPaymentsDetails::foreign_from),
            payment_method,
        })
    }
}

impl
    transformers::ForeignTryFrom<
        &RouterData<PreAuthorizeVoid, PaymentsPreAuthorizeCancelData, PaymentsResponseData>,
    > for payments_grpc::PaymentServiceVoidRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        router_data: &RouterData<
            PreAuthorizeVoid,
            PaymentsPreAuthorizeCancelData,
            PaymentsResponseData,
        >,
    ) -> Result<Self, Self::Error> {
        let state = router_data
            .access_token
            .as_ref()
            .map(ConnectorState::foreign_from);

        Ok(Self {
            merchant_void_id: Some(router_data.connector_request_reference_id.clone()),
            original_authorization_data: None,
            connector_transaction_id: router_data.request.connector_transaction_id.clone(),
            split_payments: None,
            connector_feature_data: router_data
                .request
                .connector_meta
                .as_ref()
                .map(serde_json::to_string)
                .transpose()
                .change_context(UnifiedConnectorServiceError::RequestEncodingFailed)?
                .map(|s| s.into()),
            merchant_order_id: None,
            merchant_request_id: None,
            cancellation_reason: None,
            all_keys_required: None,
            browser_info: None,
            amount: None,
            metadata: None,
            state,
            test_mode: router_data.test_mode,
            payment_method: None,
        })
    }
}

impl
    transformers::ForeignTryFrom<
        &RouterData<PostCaptureVoid, PaymentsCancelPostCaptureData, PaymentsResponseData>,
    > for payments_grpc::PaymentServiceReverseRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        router_data: &RouterData<
            PostCaptureVoid,
            PaymentsCancelPostCaptureData,
            PaymentsResponseData,
        >,
    ) -> Result<Self, Self::Error> {
        let amount = router_data
            .request
            .minor_amount
            .zip(router_data.request.currency)
            .map(|(minor_amount, currency)| {
                payments_grpc::Currency::foreign_try_from(currency).map(|currency| {
                    payments_grpc::Money {
                        minor_amount: minor_amount.get_amount_as_i64(),
                        currency: currency.into(),
                    }
                })
            })
            .transpose()?;

        let payment_method = router_data
            .request
            .payment_method_data
            .clone()
            .map(|payment_method_data| {
                unified_connector_service::build_unified_connector_service_payment_method(
                    payment_method_data,
                    router_data.payment_method_type,
                    router_data.payment_method_token.as_ref(),
                    router_data.connector_meta_data.as_ref(),
                )
            })
            .transpose()?;

        let capture_method = router_data
            .request
            .capture_method
            .map(payments_grpc::CaptureMethod::foreign_try_from)
            .transpose()?;

        let original_authorization_data =
            build_original_authorization_data(OriginalAuthorizationDetails {
                network_transaction_id: router_data.request.network_transaction_id.as_ref(),
                network_transaction_link_id: router_data
                    .request
                    .network_transaction_link_id
                    .as_ref(),
                additional_payment_method_data: router_data
                    .request
                    .additional_payment_method_data
                    .as_ref(),
                setup_future_usage: router_data.request.setup_future_usage,
                customer_acceptance: router_data.request.customer_acceptance.as_ref(),
                mit_category: router_data.request.mit_category,
                off_session: router_data.request.off_session,
                is_stored_credential: router_data.request.is_stored_credential,
            })?;

        Ok(Self {
            merchant_reverse_id: Some(router_data.connector_request_reference_id.clone()),
            original_authorization_data,
            connector_transaction_id: router_data.request.connector_transaction_id.clone(),
            cancellation_reason: router_data.request.cancellation_reason.clone(),
            all_keys_required: None,
            browser_info: None,
            metadata: None,
            connector_feature_data: router_data
                .request
                .connector_meta
                .as_ref()
                .map(serde_json::to_string)
                .transpose()
                .change_context(UnifiedConnectorServiceError::RequestEncodingFailed)?
                .map(|s| s.into()),
            merchant_request_id: None,
            test_mode: router_data.test_mode,
            amount,
            payment_method,
            capture_method: capture_method.map(Into::into),
            state: router_data
                .access_token
                .as_ref()
                .map(ConnectorState::foreign_from),
        })
    }
}

impl transformers::ForeignTryFrom<(payments_grpc::PaymentServiceReverseResponse, AttemptStatus)>
    for Result<(PaymentsResponseData, AttemptStatus), ErrorResponse>
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        (response, prev_status): (payments_grpc::PaymentServiceReverseResponse, AttemptStatus),
    ) -> Result<Self, Self::Error> {
        let status_code = convert_connector_service_status_code(response.status_code)?;

        let post_capture_void_status = match response.post_capture_void_status() {
            payments_grpc::PostCaptureVoidStatus::Succeeded => {
                common_enums::PostCaptureVoidStatus::Succeeded
            }
            // A 5xx does not tell whether the connector processed the void, so it is left for
            // the sync to resolve
            payments_grpc::PostCaptureVoidStatus::Failed if (500..=511).contains(&status_code) => {
                common_enums::PostCaptureVoidStatus::Pending
            }
            payments_grpc::PostCaptureVoidStatus::Failed => {
                common_enums::PostCaptureVoidStatus::Failed
            }
            payments_grpc::PostCaptureVoidStatus::Pending
            | payments_grpc::PostCaptureVoidStatus::Unspecified => {
                common_enums::PostCaptureVoidStatus::Pending
            }
        };

        // A rejected void is the void's outcome, not a payment failure, so the error is carried
        // as the description and the attempt status is left unchanged.
        let description = response
            .error
            .as_ref()
            .and_then(|error_info| error_info.connector_details.as_ref())
            .and_then(|connector_details| {
                connector_details
                    .message
                    .clone()
                    .or_else(|| connector_details.reason.clone())
            });

        Ok(Ok((
            PaymentsResponseData::PostCaptureVoidResponse {
                post_capture_void_status,
                connector_reference_id: response.connector_reference_id,
                description,
            },
            prev_status,
        )))
    }
}

impl transformers::ForeignTryFrom<(payments_grpc::RefundStatus, Self)> for RefundStatus {
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        (grpc_status, prev_status): (payments_grpc::RefundStatus, Self),
    ) -> Result<Self, Self::Error> {
        match grpc_status {
            payments_grpc::RefundStatus::Unspecified => {
                router_env::logger::warn!(
                    "Received Unspecified refund status from UCS; retaining previous status {:?}",
                    prev_status
                );
                Ok(prev_status)
            }
            payments_grpc::RefundStatus::RefundFailure => Ok(Self::Failure),
            payments_grpc::RefundStatus::RefundManualReview => Ok(Self::ManualReview),
            payments_grpc::RefundStatus::RefundPending => Ok(Self::Pending),
            payments_grpc::RefundStatus::RefundSuccess => Ok(Self::Success),
            payments_grpc::RefundStatus::RefundTransactionFailure => Ok(Self::TransactionFailure),
        }
    }
}

impl transformers::ForeignTryFrom<(payments_grpc::PaymentServiceVoidResponse, AttemptStatus)>
    for Result<(PaymentsResponseData, AttemptStatus), ErrorResponse>
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        (response, prev_status): (payments_grpc::PaymentServiceVoidResponse, AttemptStatus),
    ) -> Result<Self, Self::Error> {
        let connector_transaction_id = router_request_types::ResponseId::ConnectorTransactionId(
            response.connector_transaction_id.clone(),
        );

        let status_code = convert_connector_service_status_code(response.status_code)?;

        // Extract connector_metadata from response if present
        let connector_metadata = response.connector_feature_data.clone().and_then(|secret| {
            let connector_metadata = secret.expose();
            serde_json::from_str(&connector_metadata)
                .map_err(|e| {
                    tracing::warn!(
                        serialization_error=?e,
                        metadata=?response.connector_feature_data,
                        "Failed to serialize connector_metadata from UCS void response"
                    );
                    e
                })
                .ok()
        });

        let response = if let Some(error_info) = response.error.as_ref() {
            let attempt_status = match response.status() {
                payments_grpc::PaymentStatus::Unspecified => None,
                _ => Some(AttemptStatus::foreign_try_from((
                    response.status(),
                    prev_status,
                ))?),
            };

            Err(ErrorResponse {
                code: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.code.clone())
                    .ok_or(
                        error_stack::Report::new(
                            UnifiedConnectorServiceError::ResponseDeserializationFailed,
                        )
                        .attach_printable("Missing error code in UCS response ErrorInfo"),
                    )?,
                message: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.message.clone())
                    .ok_or(
                        error_stack::Report::new(
                            UnifiedConnectorServiceError::ResponseDeserializationFailed,
                        )
                        .attach_printable("Missing error message in UCS response ErrorInfo"),
                    )?,
                reason: error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.reason.clone()),
                status_code,
                attempt_status,
                connector_transaction_id: connector_transaction_id.get_optional_response_id(),
                connector_response_reference_id: response.connector_reference_id.clone(),
                network_decline_code: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.decline_code.clone())
                }),
                network_advice_code: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.advice_code.clone())
                }),
                network_error_message: error_info.issuer_details.as_ref().and_then(|id| {
                    id.network_details
                        .as_ref()
                        .and_then(|network_details| network_details.error_message.clone())
                }),
                connector_metadata: None,
            })
        } else {
            let status = AttemptStatus::foreign_try_from((response.status(), prev_status))?;

            Ok((
                PaymentsResponseData::TransactionResponse {
                    resource_id: connector_transaction_id,
                    redirection_data: Box::new(None),
                    mandate_reference: Box::new(response.mandate_reference_details.map(hyperswitch_domain_models::router_response_types::MandateReference::foreign_try_from).transpose()?),
                    connector_metadata,
                    network_txn_id: None,
                    network_txn_link_id: None,
                    connector_response_reference_id: response.connector_reference_id.clone(),
                    payment_account_reference: response.payment_account_reference,
                    incremental_authorization_allowed: response.incremental_authorization_allowed,
                    authentication_data: None,
                    charges: response.splits.map(common_types::payments::ConnectorChargeResponseData::foreign_try_from).transpose()?,
                },
                status,
            ))
        };

        Ok(response)
    }
}

impl
    transformers::ForeignTryFrom<(
        &RouterData<
            hyperswitch_domain_models::router_flow_types::access_token_auth::AccessTokenAuth,
            router_request_types::AccessTokenRequestData,
            AccessToken,
        >,
        common_enums::CallConnectorAction,
    )> for payments_grpc::MerchantAuthenticationServiceCreateServerAuthenticationTokenRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        (router_data, _call_connector_action): (
            &RouterData<
                hyperswitch_domain_models::router_flow_types::access_token_auth::AccessTokenAuth,
                router_request_types::AccessTokenRequestData,
                AccessToken,
            >,
            common_enums::CallConnectorAction,
        ),
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            merchant_access_token_id: Some(router_data.connector_request_reference_id.clone()),
            // deprecated field we have to remove this/ Default to unspecified connector
            connector: 0_i32,
            metadata: None,
            connector_feature_data: None,
            test_mode: router_data.test_mode,
            merchant_request_id: None,
        })
    }
}

// =============================================================================
// PAYOUT TRANSFORMERS
// =============================================================================

#[cfg(feature = "payouts")]
impl ForeignFrom<common_enums::PayoutSendPriority> for payments_grpc::payout_enums::PayoutPriority {
    fn foreign_from(priority: common_enums::PayoutSendPriority) -> Self {
        match priority {
            common_enums::PayoutSendPriority::Instant => Self::Instant,
            common_enums::PayoutSendPriority::Fast => Self::Fast,
            common_enums::PayoutSendPriority::Regular => Self::Regular,
            common_enums::PayoutSendPriority::Wire => Self::Wire,
            common_enums::PayoutSendPriority::CrossBorder => Self::CrossBorder,
            common_enums::PayoutSendPriority::Internal => Self::Internal,
        }
    }
}

#[cfg(feature = "payouts")]
impl transformers::ForeignTryFrom<(&router_request_types::CustomerDetails, Option<String>)>
    for payments_grpc::Customer
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        (customer, connector_customer_id): (&router_request_types::CustomerDetails, Option<String>),
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            id: customer
                .customer_id
                .clone()
                .map(|id| id.get_string_repr().to_string()),
            connector_customer_id,
            name: customer.name.clone().map(|s| s.expose()),
            email: customer.email.clone().map(|e| e.expose().expose().into()),
            phone_number: customer.phone.clone(),
            phone_country_code: customer.phone_country_code.clone(),
            first_name: None,
            last_name: None,
            salutation: None,
            customer_document_details: None,
            date_of_birth: customer
                .date_of_birth
                .as_ref()
                .map(format_date_of_birth)
                .transpose()?,
        })
    }
}

#[cfg(feature = "payouts")]
impl ForeignFrom<common_enums::PayoutEntityType>
    for payments_grpc::payout_enums::PayoutRecipientType
{
    fn foreign_from(entity: common_enums::PayoutEntityType) -> Self {
        match entity {
            common_enums::PayoutEntityType::Individual => Self::Individual,
            common_enums::PayoutEntityType::Company => Self::Company,
            common_enums::PayoutEntityType::NonProfit => Self::NonProfit,
            common_enums::PayoutEntityType::PublicSector => Self::PublicSector,
            common_enums::PayoutEntityType::NaturalPerson => Self::NaturalPerson,
            common_enums::PayoutEntityType::Business => Self::Business,
            common_enums::PayoutEntityType::Personal => Self::Personal,
        }
    }
}

#[cfg(feature = "payouts")]
impl transformers::ForeignTryFrom<payments_grpc::payout_enums::PayoutStatus>
    for common_enums::PayoutStatus
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        grpc_status: payments_grpc::payout_enums::PayoutStatus,
    ) -> Result<Self, Self::Error> {
        match grpc_status {
            payments_grpc::payout_enums::PayoutStatus::Success => Ok(Self::Success),
            payments_grpc::payout_enums::PayoutStatus::Failed => Ok(Self::Failed),
            payments_grpc::payout_enums::PayoutStatus::Cancelled => Ok(Self::Cancelled),
            payments_grpc::payout_enums::PayoutStatus::Initiated => Ok(Self::Initiated),
            payments_grpc::payout_enums::PayoutStatus::Expired => Ok(Self::Expired),
            payments_grpc::payout_enums::PayoutStatus::Reversed => Ok(Self::Reversed),
            payments_grpc::payout_enums::PayoutStatus::Pending => Ok(Self::Pending),
            payments_grpc::payout_enums::PayoutStatus::Ineligible => Ok(Self::Ineligible),
            payments_grpc::payout_enums::PayoutStatus::NotPermitted => Ok(Self::NotPermitted),
            payments_grpc::payout_enums::PayoutStatus::RequiresCreation => {
                Ok(Self::RequiresCreation)
            }
            payments_grpc::payout_enums::PayoutStatus::RequiresConfirmation => {
                Ok(Self::RequiresConfirmation)
            }
            payments_grpc::payout_enums::PayoutStatus::RequiresPayoutMethodData => {
                Ok(Self::RequiresPayoutMethodData)
            }
            payments_grpc::payout_enums::PayoutStatus::RequiresFulfillment => {
                Ok(Self::RequiresFulfillment)
            }
            payments_grpc::payout_enums::PayoutStatus::RequiresVendorAccountCreation => {
                Ok(Self::RequiresVendorAccountCreation)
            }
            // Prism uses the Refunds-style ManualReview name; HyperSwitch's
            // existing non-terminal payout review state is RequiresReview.
            payments_grpc::payout_enums::PayoutStatus::ManualReview => Ok(Self::RequiresReview),
            payments_grpc::payout_enums::PayoutStatus::Unspecified => {
                Err(error_stack::Report::new(
                    UnifiedConnectorServiceError::ResponseDeserializationFailed,
                )
                .attach_printable("Received unspecified payout status from UCS, cannot map to internal payout status"))
            }
        }
    }
}

#[cfg(feature = "payouts")]
fn payout_method_for_ucs<F>(
    router_data: &RouterData<F, router_request_types::PayoutsData, PayoutsResponseData>,
) -> Result<Option<payments_grpc::PayoutMethod>, error_stack::Report<UnifiedConnectorServiceError>>
{
    match (
        router_data.request.external_vault_pmd.as_ref(),
        router_data.payout_method_data.as_ref(),
    ) {
        (Some(_), Some(_)) => Err(report!(UnifiedConnectorServiceError::RequestEncodingFailed)
            .attach_printable(
                "Normal payout method data and external vault tokens are mutually exclusive",
            )),
        (Some(external_vault_pmd), None) => Ok(Some(payments_grpc::PayoutMethod::foreign_from(
            external_vault_pmd,
        ))),
        (None, Some(payout_method_data)) => {
            transformers::ForeignTryFrom::foreign_try_from(payout_method_data).map(Some)
        }
        (None, None) => Err(report!(UnifiedConnectorServiceError::MissingRequiredField {
            field_name: "payout_method_data".into(),
        })
        .attach_printable("Payout method data or external vault tokens must be provided")),
    }
}

#[cfg(feature = "payouts")]
impl
    transformers::ForeignTryFrom<
        &RouterData<
            hyperswitch_domain_models::router_flow_types::payouts::PoCreate,
            router_request_types::PayoutsData,
            PayoutsResponseData,
        >,
    > for payments_grpc::PayoutServiceCreateRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        router_data: &RouterData<
            hyperswitch_domain_models::router_flow_types::payouts::PoCreate,
            router_request_types::PayoutsData,
            PayoutsResponseData,
        >,
    ) -> Result<Self, Self::Error> {
        let amount = router_data.request.amount;
        let source_currency =
            payments_grpc::Currency::foreign_try_from(router_data.request.source_currency)?;
        let destination_currency =
            payments_grpc::Currency::foreign_try_from(router_data.request.destination_currency)?;

        let money = Some(payments_grpc::Money {
            minor_amount: amount,
            currency: source_currency.into(),
        });

        let customer = router_data
            .request
            .customer_details
            .as_ref()
            .map(|customer| {
                payments_grpc::Customer::foreign_try_from((
                    customer,
                    router_data.connector_customer.clone(),
                ))
            })
            .transpose()?;

        let priority = router_data
            .request
            .priority
            .map(payments_grpc::payout_enums::PayoutPriority::foreign_from)
            .map(i32::from);

        let connector_feature_data = router_data
            .request
            .payout_connector_metadata
            .clone()
            .map(|secret| Secret::new(secret.expose().to_string()));

        let payout_method_data = payout_method_for_ucs(router_data)?;

        let address = Some(payments_grpc::PayoutAddress::foreign_try_from(
            router_data.address.clone(),
        )?);

        let browser_info = router_data
            .request
            .browser_info
            .as_ref()
            .map(|b| payments_grpc::BrowserInformation::foreign_try_from(b.clone()))
            .transpose()?;

        let access_token = router_data.access_token.as_ref().map(|t| t.token.clone());

        Ok(Self {
            // Arrived with the 2026.09.30.2 client bump; the router does not populate
            // it yet, and None reproduces the behaviour from before the field existed.
            payout_connector_metadata: None,
            merchant_payout_id: router_data.payout_id.clone(),
            address,
            connector_feature_data,
            payout_method_data,
            connector_quote_id: router_data.quote_id.clone(),
            connector_payout_id: router_data.request.connector_payout_id.clone(),
            amount: money,
            destination_currency: destination_currency.into(),
            customer,
            priority,
            connector_payout_method_id: router_data.request.connector_transfer_method_id.clone(),
            webhook_url: router_data
                .request
                .webhook_url
                .clone()
                .map(ExposeInterface::expose),
            browser_info,
            access_token,
            source_bank_data: router_data
                .request
                .source_bank_data
                .as_ref()
                .map(payments_grpc::SourceBankData::foreign_try_from)
                .transpose()?,
            description: router_data.description.clone(),
            merchant_request_id: Some(router_data.connector_request_reference_id.clone()),
        })
    }
}
#[cfg(feature = "payouts")]
impl
    transformers::ForeignTryFrom<
        &RouterData<
            hyperswitch_domain_models::router_flow_types::payouts::PoCancel,
            router_request_types::PayoutsData,
            PayoutsResponseData,
        >,
    > for payments_grpc::PayoutServiceVoidRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        router_data: &RouterData<
            hyperswitch_domain_models::router_flow_types::payouts::PoCancel,
            router_request_types::PayoutsData,
            PayoutsResponseData,
        >,
    ) -> Result<Self, Self::Error> {
        let address = payments_grpc::PayoutAddress::foreign_try_from(router_data.address.clone())?;

        let connector_feature_data = router_data
            .request
            .payout_connector_metadata
            .clone()
            .map(|secret| Secret::new(secret.expose().to_string()));

        Ok(Self {
            merchant_payout_id: router_data.payout_id.clone(),
            address: Some(address),
            connector_feature_data,
            connector_payout_id: router_data.request.connector_payout_id.clone(),
            access_token: router_data.access_token.clone().map(|at| at.token),
            merchant_request_id: Some(router_data.connector_request_reference_id.clone()),
        })
    }
}

#[cfg(feature = "payouts")]
impl
    transformers::ForeignTryFrom<
        &RouterData<
            hyperswitch_domain_models::router_flow_types::payouts::PoEligibility,
            router_request_types::PayoutsData,
            PayoutsResponseData,
        >,
    > for payments_grpc::PayoutMethodEligibilityRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        router_data: &RouterData<
            hyperswitch_domain_models::router_flow_types::payouts::PoEligibility,
            router_request_types::PayoutsData,
            PayoutsResponseData,
        >,
    ) -> Result<Self, Self::Error> {
        let address = payments_grpc::PayoutAddress::foreign_try_from(router_data.address.clone())?;
        let source_currency =
            payments_grpc::Currency::foreign_try_from(router_data.request.source_currency)?;
        let destination_currency =
            payments_grpc::Currency::foreign_try_from(router_data.request.destination_currency)?;
        let money = payments_grpc::Money {
            minor_amount: router_data.request.amount,
            currency: source_currency.into(),
        };
        let customer = router_data
            .request
            .customer_details
            .as_ref()
            .map(|customer| payments_grpc::Customer::foreign_try_from((customer, None)))
            .transpose()?
            .ok_or(
                error_stack::Report::new(UnifiedConnectorServiceError::MissingRequiredField {
                    field_name: "customer".into(),
                })
                .attach_printable("Missing customer details in Payout Eligibility Request"),
            )?;
        let payout_method_data = payout_method_for_ucs(router_data)?;
        let source_bank_data = router_data
            .request
            .source_bank_data
            .as_ref()
            .map(payments_grpc::SourceBankData::foreign_try_from)
            .transpose()?;

        let connector_feature_data = router_data
            .request
            .payout_connector_metadata
            .clone()
            .map(|metadata| Secret::new(metadata.expose().to_string()));

        Ok(Self {
            merchant_payout_id: router_data.payout_id.clone(),
            connector_feature_data,
            payout_method_data,
            amount: Some(money),
            connector_payout_id: None,
            destination_currency: destination_currency.into(),
            access_token: router_data.access_token.clone().map(|at| at.token),
            address: Some(address),
            customer: Some(customer),
            source_bank_data,
            merchant_request_id: Some(router_data.connector_request_reference_id.clone()),
        })
    }
}

#[cfg(feature = "payouts")]
impl
    transformers::ForeignTryFrom<
        &RouterData<
            hyperswitch_domain_models::router_flow_types::payouts::PoFulfill,
            router_request_types::PayoutsData,
            PayoutsResponseData,
        >,
    > for payments_grpc::PayoutServiceTransferRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        router_data: &RouterData<
            hyperswitch_domain_models::router_flow_types::payouts::PoFulfill,
            router_request_types::PayoutsData,
            PayoutsResponseData,
        >,
    ) -> Result<Self, Self::Error> {
        let address = payments_grpc::PayoutAddress::foreign_try_from(router_data.address.clone())?;
        let source_currency =
            payments_grpc::Currency::foreign_try_from(router_data.request.source_currency)?;
        let destination_currency =
            payments_grpc::Currency::foreign_try_from(router_data.request.destination_currency)?;
        let money = payments_grpc::Money {
            minor_amount: router_data.request.amount,
            currency: source_currency.into(),
        };
        let customer = router_data
            .request
            .customer_details
            .as_ref()
            .map(|customer| {
                payments_grpc::Customer::foreign_try_from((
                    customer,
                    router_data.connector_customer.clone(),
                ))
            })
            .transpose()?
            .ok_or(
                error_stack::Report::new(UnifiedConnectorServiceError::MissingRequiredField {
                    field_name: "customer".into(),
                })
                .attach_printable("Missing customer details in Payout Transfer Request"),
            )?;
        let payout_method_data = payout_method_for_ucs(router_data)?;
        let browser_info = router_data
            .request
            .browser_info
            .as_ref()
            .map(|b| payments_grpc::BrowserInformation::foreign_try_from(b.clone()))
            .transpose()?;

        Ok(Self {
            funds_transfer_type: router_data
                .request
                .funds_transfer_type
                .map(payments_grpc::PayoutFundsTransferType::foreign_from)
                .map(i32::from),
            purpose: payout_purpose_to_ucs(router_data.request.purpose),
            vendor_account_details: router_data
                .request
                .vendor_details
                .as_ref()
                .map(|details| {
                    payments_grpc::PayoutVendorAccountDetails::foreign_try_from((
                        details,
                        router_data,
                    ))
                })
                .transpose()?,
            merchant_payout_id: router_data.payout_id.clone(),
            address: Some(address),
            amount: Some(money),
            payout_connector_metadata: router_data
                .request
                .payout_connector_metadata
                .as_ref()
                .map(|secret| Secret::new(secret.peek().to_string())),
            destination_currency: destination_currency.into(),
            customer: Some(customer),
            access_token: router_data.access_token.clone().map(|at| at.token),
            connector_payout_id: router_data.request.connector_payout_id.clone(),
            connector_eligibility_reference_id: router_data
                .request
                .connector_eligibility_reference_id
                .clone(),
            payout_method_data,
            connector_quote_id: router_data.quote_id.clone(),
            priority: router_data
                .request
                .priority
                .map(payments_grpc::payout_enums::PayoutPriority::foreign_from)
                .map(i32::from),
            connector_payout_method_id: router_data.request.connector_transfer_method_id.clone(),
            webhook_url: router_data
                .request
                .webhook_url
                .clone()
                .map(ExposeInterface::expose),
            browser_info,
            source_bank_data: router_data
                .request
                .source_bank_data
                .as_ref()
                .map(payments_grpc::SourceBankData::foreign_try_from)
                .transpose()?,
            description: router_data.description.clone(),
            merchant_request_id: Some(router_data.connector_request_reference_id.clone()),
            billing_descriptor: router_data
                .request
                .billing_descriptor
                .as_ref()
                .map(payments_grpc::BillingDescriptor::foreign_from),
        })
    }
}

#[cfg(feature = "payouts")]
impl
    transformers::ForeignTryFrom<
        &RouterData<
            hyperswitch_domain_models::router_flow_types::payouts::PoQuote,
            router_request_types::PayoutsData,
            PayoutsResponseData,
        >,
    > for payments_grpc::PayoutServiceStageRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        router_data: &RouterData<
            hyperswitch_domain_models::router_flow_types::payouts::PoQuote,
            router_request_types::PayoutsData,
            PayoutsResponseData,
        >,
    ) -> Result<Self, Self::Error> {
        let address =
            payments_grpc::PayoutAddress::foreign_try_from(router_data.address.clone()).ok();
        let source_currency =
            payments_grpc::Currency::foreign_try_from(router_data.request.source_currency)?;
        let destination_currency =
            payments_grpc::Currency::foreign_try_from(router_data.request.destination_currency)?;
        let money = payments_grpc::Money {
            minor_amount: router_data.request.amount,
            currency: source_currency.into(),
        };
        let customer = router_data
            .request
            .customer_details
            .as_ref()
            .map(|customer| {
                payments_grpc::Customer::foreign_try_from((
                    customer,
                    router_data.connector_customer.clone(),
                ))
            })
            .transpose()?
            .ok_or(
                error_stack::Report::new(UnifiedConnectorServiceError::MissingRequiredField {
                    field_name: "customer".into(),
                })
                .attach_printable("Missing customer details in Payout Stage Request"),
            )?;
        let browser_info = router_data
            .request
            .browser_info
            .as_ref()
            .map(|b| payments_grpc::BrowserInformation::foreign_try_from(b.clone()))
            .transpose()?;

        Ok(Self {
            // Arrived with the 2026.09.30.2 client bump; the router does not populate
            // it yet, and None reproduces the behaviour from before the field existed.
            payout_method_data: None,
            test_mode: None,
            merchant_quote_id: router_data.quote_id.clone(),
            address,
            amount: Some(money),
            destination_currency: destination_currency.into(),
            customer: Some(customer),
            access_token: router_data.access_token.clone().map(|at| at.token),
            browser_info,
            merchant_request_id: Some(router_data.connector_request_reference_id.clone()),
        })
    }
}

#[cfg(feature = "payouts")]
impl<F>
    transformers::ForeignTryFrom<(
        &api_models::payouts::PayoutVendorAccountDetails,
        &RouterData<F, router_request_types::PayoutsData, PayoutsResponseData>,
    )> for payments_grpc::PayoutVendorAccountDetails
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        (vendor_account_details, _router_data): (
            &api_models::payouts::PayoutVendorAccountDetails,
            &RouterData<F, router_request_types::PayoutsData, PayoutsResponseData>,
        ),
    ) -> Result<Self, Self::Error> {
        let vendor_details = &vendor_account_details.vendor_details;
        let individual_details = &vendor_account_details.individual_details;

        let business_profile_name = vendor_details
            .business_profile_name
            .as_ref()
            .map(|name| name.peek().to_string().into());

        let individual_address = individual_details
            .address
            .as_ref()
            .filter(|address| {
                address.address.is_some()
                    || address.email.is_some()
                    || address
                        .phone
                        .as_ref()
                        .is_some_and(|phone| phone.number.is_some() || phone.country_code.is_some())
            })
            .cloned()
            .map(|address| {
                payments_grpc::Address::foreign_try_from(
                    hyperswitch_domain_models::address::Address::from(address),
                )
            })
            .transpose()?;

        Ok(Self {
            vendor_details: Some(payments_grpc::VendorDetails {
                account_type: match vendor_details.account_type.as_str() {
                    "custom" => Some(i32::from(
                        payments_grpc::payout_enums::PayoutAccountType::Custom,
                    )),
                    "express" => Some(i32::from(
                        payments_grpc::payout_enums::PayoutAccountType::Express,
                    )),
                    "standard" => Some(i32::from(
                        payments_grpc::payout_enums::PayoutAccountType::Standard,
                    )),
                    _ => None,
                },
                vendor_category_code: vendor_details
                    .business_profile_mcc
                    .map(|mcc| mcc.to_string()),
                vendor_url: vendor_details
                    .business_profile_url
                    .as_ref()
                    .map(|url| url.clone().into()),
                vendor_name: business_profile_name.clone(),
                statement_descriptor: business_profile_name,
                owners_provided: vendor_details.company_owners_provided,
                vendor_type: match vendor_details.business_type.as_str() {
                    "company" => Some(i32::from(payments_grpc::BankHolderType::Business)),
                    "individual" => Some(i32::from(payments_grpc::BankHolderType::Personal)),
                    _ => None,
                },
                card_payments_enabled: vendor_details.capabilities_card_payments,
                transfers_enabled: vendor_details.capabilities_transfers,
                company_tax_id: vendor_details.company_tax_id.clone(),
                address: Some(payments_grpc::Address {
                    first_name: None,
                    last_name: None,
                    line1: vendor_details.company_address_line1.clone(),
                    line2: vendor_details.company_address_line2.clone(),
                    line3: None,
                    city: vendor_details.company_address_city.clone(),
                    state: vendor_details.company_address_state.clone(),
                    zip_code: vendor_details.company_address_postal_code.clone(),
                    origin_zip: None,
                    country_alpha2_code: vendor_details
                        .company_address_country
                        .and_then(|country| {
                            payments_grpc::CountryAlpha2::from_str_name(&country.to_string())
                        })
                        .map(i32::from),
                    email: vendor_details
                        .email
                        .as_ref()
                        .map(|email| Secret::new(email.peek().clone())),
                    phone_number: vendor_details.company_phone.clone(),
                    phone_country_code: vendor_details.phone_country_code.clone(),
                    state_code_iso: None,
                }),
                merchant_sender_reference_id: vendor_details.reference_id.clone(),
                source_of_funds: vendor_details
                    .source_of_funds
                    .map(payments_grpc::PayoutSourceOfFunds::foreign_from)
                    .map(i32::from),
            }),
            individual_details: Some(payments_grpc::IndividualDetails {
                first_name: individual_details.first_name.clone(),
                last_name: individual_details.last_name.clone(),
                phone: individual_details
                    .address
                    .as_ref()
                    .and_then(|address| address.phone.as_ref())
                    .and_then(|phone| phone.number.clone()),
                ssn_last_4: individual_details
                    .individual_ssn_last_4
                    .as_ref()
                    .map(|ssn| ssn.peek().to_string().into()),
                id_number: individual_details
                    .individual_id_number
                    .as_ref()
                    .map(|id_number| id_number.peek().to_string().into()),
                date_of_birth: individual_details
                    .date_of_birth
                    .as_ref()
                    .map(format_date_of_birth)
                    .transpose()?,
                tos_acceptance_ip: individual_details
                    .tos_acceptance_ip
                    .as_ref()
                    .map(|ip| ip.peek().to_string().into()),
                external_account_account_holder_type: match individual_details
                    .external_account_account_holder_type
                    .as_deref()
                {
                    Some("individual") => Some(i32::from(payments_grpc::BankHolderType::Personal)),
                    Some("company") => Some(i32::from(payments_grpc::BankHolderType::Business)),
                    _ => None,
                },
                tos_acceptance_date: individual_details.tos_acceptance_date,
                address: individual_address,
                merchant_sender_reference_id: individual_details.reference_id.clone(),
                source_of_funds: individual_details
                    .source_of_funds
                    .map(payments_grpc::PayoutSourceOfFunds::foreign_from)
                    .map(i32::from),
            }),
        })
    }
}

#[cfg(feature = "payouts")]
impl
    transformers::ForeignTryFrom<
        &RouterData<
            hyperswitch_domain_models::router_flow_types::payouts::PoRecipient,
            router_request_types::PayoutsData,
            PayoutsResponseData,
        >,
    > for payments_grpc::PayoutServiceCreateRecipientRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        router_data: &RouterData<
            hyperswitch_domain_models::router_flow_types::payouts::PoRecipient,
            router_request_types::PayoutsData,
            PayoutsResponseData,
        >,
    ) -> Result<Self, Self::Error> {
        let address =
            payments_grpc::PayoutAddress::foreign_try_from(router_data.address.clone()).ok();
        let customer = router_data
            .request
            .customer_details
            .as_ref()
            .map(|customer| payments_grpc::Customer::foreign_try_from((customer, None)))
            .transpose()?
            .ok_or(
                error_stack::Report::new(UnifiedConnectorServiceError::MissingRequiredField {
                    field_name: "customer".into(),
                })
                .attach_printable("Missing customer details in Payout Create Recipient Request"),
            )?;
        let payout_method_data = payout_method_for_ucs(router_data)?;
        let source_currency =
            payments_grpc::Currency::foreign_try_from(router_data.request.source_currency)?;
        let amount = payments_grpc::Money {
            minor_amount: router_data.request.amount,
            currency: source_currency.into(),
        };

        let vendor_account_details = router_data
            .request
            .vendor_details
            .as_ref()
            .map(|vendor_details| {
                payments_grpc::PayoutVendorAccountDetails::foreign_try_from((
                    vendor_details,
                    router_data,
                ))
            })
            .transpose()?;

        let sender_details = router_data
            .request
            .sender_details
            .as_ref()
            .map(payments_grpc::SenderDetails::foreign_try_from)
            .transpose()?;

        Ok(Self {
            merchant_payout_id: router_data.payout_id.clone(),
            address,
            customer: Some(customer),
            access_token: router_data.access_token.clone().map(|at| at.token),
            payout_method_data,
            amount: Some(amount),
            recipient_type: i32::from(
                payments_grpc::payout_enums::PayoutRecipientType::foreign_from(
                    router_data.request.entity_type,
                ),
            ),
            vendor_account_details,
            sender_details,
            merchant_request_id: Some(router_data.connector_request_reference_id.clone()),
        })
    }
}

#[cfg(feature = "payouts")]
impl
    transformers::ForeignTryFrom<
        &RouterData<
            hyperswitch_domain_models::router_flow_types::payouts::PoRecipientAccount,
            router_request_types::PayoutsData,
            PayoutsResponseData,
        >,
    > for payments_grpc::PayoutServiceEnrollDisburseAccountRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        router_data: &RouterData<
            hyperswitch_domain_models::router_flow_types::payouts::PoRecipientAccount,
            router_request_types::PayoutsData,
            PayoutsResponseData,
        >,
    ) -> Result<Self, Self::Error> {
        let address =
            payments_grpc::PayoutAddress::foreign_try_from(router_data.address.clone()).ok();
        let payout_method_data = payout_method_for_ucs(router_data)?;

        let source_currency =
            payments_grpc::Currency::foreign_try_from(router_data.request.source_currency)?;
        let money = payments_grpc::Money {
            minor_amount: router_data.request.amount,
            currency: source_currency.into(),
        };
        let customer = router_data
            .request
            .customer_details
            .as_ref()
            .map(|customer| {
                payments_grpc::Customer::foreign_try_from((
                    customer,
                    router_data.connector_customer.clone(),
                ))
            })
            .transpose()?
            .ok_or(
                error_stack::Report::new(UnifiedConnectorServiceError::MissingRequiredField {
                    field_name: "customer".into(),
                })
                .attach_printable(
                    "Missing customer details in Payout Enroll Disburse Account Request",
                ),
            )?;

        let vendor_account_details = router_data
            .request
            .vendor_details
            .as_ref()
            .map(|vendor_details| {
                payments_grpc::PayoutVendorAccountDetails::foreign_try_from((
                    vendor_details,
                    router_data,
                ))
            })
            .transpose()?;

        let destination_currency =
            payments_grpc::Currency::foreign_try_from(router_data.request.destination_currency)?;

        Ok(Self {
            merchant_payout_id: router_data.payout_id.clone(),
            address,
            payout_method_data,
            amount: Some(money),
            customer: Some(customer),
            access_token: router_data.access_token.clone().map(|at| at.token),
            vendor_account_details,
            destination_currency: Some(destination_currency.into()),
            merchant_request_id: Some(router_data.connector_request_reference_id.clone()),
        })
    }
}

#[cfg(feature = "payouts")]
impl
    transformers::ForeignTryFrom<
        &RouterData<
            hyperswitch_domain_models::router_flow_types::payouts::PoSync,
            router_request_types::PayoutsData,
            PayoutsResponseData,
        >,
    > for payments_grpc::PayoutServiceGetRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        router_data: &RouterData<
            hyperswitch_domain_models::router_flow_types::payouts::PoSync,
            router_request_types::PayoutsData,
            PayoutsResponseData,
        >,
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            merchant_payout_id: router_data.payout_id.clone(),
            connector_payout_id: router_data.request.connector_payout_id.clone(),
            access_token: router_data.access_token.clone().map(|at| at.token),
            customer: Some(payments_grpc::Customer::foreign_try_from((
                router_data
                    .request
                    .customer_details
                    .as_ref()
                    .unwrap_or(&router_request_types::CustomerDetails::default()),
                router_data.connector_customer.clone(),
            ))?),
            // Debtor account for connectors that need it to perform a status enquiry
            source_bank_data: router_data
                .request
                .source_bank_data
                .as_ref()
                .map(payments_grpc::SourceBankData::foreign_try_from)
                .transpose()?,
            merchant_request_id: Some(router_data.connector_request_reference_id.clone()),
            payout_method_type: router_data
                .payment_method_type
                .map(|pmt| payments_grpc::PaymentMethodType::foreign_from(pmt).into()),
        })
    }
}

fn build_ucs_connector_error_response(
    error_info: &payments_grpc::ErrorInfo,
    status_code: u16,
    connector_transaction_id: Option<String>,
) -> ErrorResponse {
    let connector_details = error_info.connector_details.as_ref();

    ErrorResponse {
        code: connector_details
            .and_then(|details| details.code.clone())
            .unwrap_or_else(|| interface_consts::NO_ERROR_CODE.to_string()),
        message: connector_details
            .and_then(|details| details.message.clone())
            .unwrap_or_else(|| interface_consts::NO_ERROR_MESSAGE.to_string()),
        reason: connector_details.and_then(|details| details.reason.clone()),
        status_code,
        attempt_status: None,
        connector_transaction_id,
        connector_response_reference_id: None,
        network_decline_code: error_info.issuer_details.as_ref().and_then(|details| {
            details
                .network_details
                .as_ref()
                .and_then(|network| network.decline_code.clone())
        }),
        network_advice_code: error_info.issuer_details.as_ref().and_then(|details| {
            details
                .network_details
                .as_ref()
                .and_then(|network| network.advice_code.clone())
        }),
        network_error_message: error_info.issuer_details.as_ref().and_then(|details| {
            details
                .network_details
                .as_ref()
                .and_then(|network| network.error_message.clone())
        }),
        connector_metadata: None,
    }
}

#[cfg(feature = "payouts")]
macro_rules! impl_ucs_payout_response_transformation {
    ($response_type:ty, $merchant_id_field:ident) => {
        impl_ucs_payout_response_transformation!($response_type, $merchant_id_field, |_response| {
            None
        });
    };
    ($response_type:ty, $merchant_id_field:ident, $connector_metadata:expr) => {
        impl transformers::ForeignTryFrom<($response_type, common_enums::PayoutStatus)>
            for Result<PayoutsResponseData, ErrorResponse>
        {
            type Error = error_stack::Report<UnifiedConnectorServiceError>;

            fn foreign_try_from(
                (response, prev_status): ($response_type, common_enums::PayoutStatus),
            ) -> Result<Self, Self::Error> {
                let status_code = convert_connector_service_status_code(response.status_code)?;
                let status = common_enums::PayoutStatus::foreign_try_from(response.payout_status())
                    .unwrap_or(prev_status);

                let connector_metadata: fn(&$response_type) -> Option<&Secret<String>> =
                    $connector_metadata;
                let payout_connector_metadata = connector_metadata(&response)
                    .and_then(|metadata| {
                        serde_json::from_str::<serde_json::Value>(metadata.peek()).ok()
                    })
                    .filter(|value| value.as_object().is_some_and(|details| !details.is_empty()))
                    .map(Secret::new);

                let router_response = if let Some(error_info) = response.error.as_ref() {
                    if (400..=599).contains(&status_code) {
                        Err(build_ucs_connector_error_response(
                            error_info,
                            status_code,
                            response.connector_payout_id.clone(),
                        ))
                    } else {
                        Ok(PayoutsResponseData {
                            status: Some(status),
                            connector_payout_id: response.connector_payout_id,
                            payout_eligible: None,
                            should_add_next_step_to_process_tracker: false,
                            error_code: error_info
                                .connector_details
                                .as_ref()
                                .and_then(|cd| cd.code.clone()),
                            error_message: error_info
                                .connector_details
                                .as_ref()
                                .and_then(|cd| cd.message.clone()),
                            payout_connector_metadata: None,
                            connector_eligibility_reference_id: None,
                        })
                    }
                } else {
                    Ok(PayoutsResponseData {
                        status: Some(status),
                        connector_payout_id: response.connector_payout_id,
                        payout_eligible: None,
                        should_add_next_step_to_process_tracker: false,
                        error_code: None,
                        error_message: None,
                        payout_connector_metadata,
                        connector_eligibility_reference_id: None,
                    })
                };

                Ok(router_response)
            }
        }
    };
}

#[cfg(feature = "payouts")]
impl_ucs_payout_response_transformation!(
    payments_grpc::PayoutServiceCreateResponse,
    merchant_payout_id
);

#[cfg(feature = "payouts")]
impl
    transformers::ForeignTryFrom<(
        payments_grpc::PayoutMethodEligibilityResponse,
        common_enums::PayoutStatus,
    )> for Result<PayoutsResponseData, ErrorResponse>
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        (response, prev_status): (
            payments_grpc::PayoutMethodEligibilityResponse,
            common_enums::PayoutStatus,
        ),
    ) -> Result<Self, Self::Error> {
        let status_code = convert_connector_service_status_code(response.status_code)?;
        let status = common_enums::PayoutStatus::foreign_try_from(response.payout_status())
            .unwrap_or(prev_status);

        let connector_details = response
            .error
            .as_ref()
            .and_then(|error_info| error_info.connector_details.as_ref());

        if let Some(error_info) = response.error.as_ref() {
            if (400..=599).contains(&status_code) {
                return Ok(Err(build_ucs_connector_error_response(
                    error_info,
                    status_code,
                    response.connector_payout_id.clone(),
                )));
            }
        }

        Ok(Ok(PayoutsResponseData {
            status: Some(status),
            connector_payout_id: response.connector_payout_id,
            payout_eligible: response.payout_eligible,
            should_add_next_step_to_process_tracker: false,
            error_code: connector_details.and_then(|details| details.code.clone()),
            error_message: connector_details.and_then(|details| details.message.clone()),
            payout_connector_metadata: response
                .connector_metadata
                .as_ref()
                .and_then(|metadata| {
                    serde_json::from_str::<serde_json::Value>(metadata.peek()).ok()
                })
                .filter(|value| value.as_object().is_some_and(|details| !details.is_empty()))
                .map(Secret::new),
            connector_eligibility_reference_id: response.connector_eligibility_reference_id,
        }))
    }
}

#[cfg(feature = "payouts")]
impl_ucs_payout_response_transformation!(
    payments_grpc::PayoutServiceTransferResponse,
    merchant_payout_id
);
#[cfg(feature = "payouts")]
impl_ucs_payout_response_transformation!(
    payments_grpc::PayoutServiceGetResponse,
    merchant_payout_id
);
#[cfg(feature = "payouts")]
impl_ucs_payout_response_transformation!(
    payments_grpc::PayoutServiceVoidResponse,
    merchant_payout_id
);
#[cfg(feature = "payouts")]
impl_ucs_payout_response_transformation!(
    payments_grpc::PayoutServiceStageResponse,
    merchant_payout_id
);

#[cfg(feature = "payouts")]
impl_ucs_payout_response_transformation!(
    payments_grpc::PayoutServiceCreateRecipientResponse,
    merchant_payout_id,
    |response| response.connector_metadata.as_ref()
);

#[cfg(feature = "payouts")]
impl_ucs_payout_response_transformation!(
    payments_grpc::PayoutServiceEnrollDisburseAccountResponse,
    merchant_payout_id
);

#[cfg(feature = "payouts")]
impl ForeignFrom<&proxy::ExternalVaultPayoutMethodData> for payments_grpc::PayoutMethod {
    fn foreign_from(item: &proxy::ExternalVaultPayoutMethodData) -> Self {
        let payout_method_data = match item {
            proxy::ExternalVaultPayoutMethodData::Card(card) => {
                payments_grpc::payout_method::PayoutMethodData::CardProxy(
                    payments_grpc::CardProxyPayout {
                        card_number: Some(card.card_number.clone()),
                        card_exp_month: Some(card.expiry_month.clone()),
                        card_exp_year: Some(card.expiry_year.clone()),
                        card_holder_name: card.card_holder_name.clone(),
                        card_network: card
                            .card_network
                            .clone()
                            .map(payments_grpc::CardNetwork::foreign_from)
                            .map(i32::from),
                    },
                )
            }
        };

        Self {
            payout_method_data: Some(payout_method_data),
        }
    }
}

#[cfg(feature = "payouts")]
impl transformers::ForeignTryFrom<&api_models::payouts::PayoutMethodData>
    for payments_grpc::PayoutMethod
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(item: &api_models::payouts::PayoutMethodData) -> Result<Self, Self::Error> {
        let payout_method_data = match item {
            api_models::payouts::PayoutMethodData::Card(card) => {
                payments_grpc::payout_method::PayoutMethodData::Card(
                    payments_grpc::CardPayout::foreign_try_from(card)?,
                )
            }
            api_models::payouts::PayoutMethodData::Bank(bank) => match bank {
                api_models::payouts::Bank::Ach(ach) => {
                    payments_grpc::payout_method::PayoutMethodData::Ach(
                        payments_grpc::AchBankTransferPayout::foreign_try_from(ach)?,
                    )
                }
                api_models::payouts::Bank::Bacs(bacs) => {
                    payments_grpc::payout_method::PayoutMethodData::Bacs(
                        payments_grpc::BacsBankTransferPayout::foreign_try_from(bacs)?,
                    )
                }
                api_models::payouts::Bank::Sepa(sepa) => {
                    payments_grpc::payout_method::PayoutMethodData::Sepa(
                        payments_grpc::SepaBankTransferPayout::foreign_try_from(sepa)?,
                    )
                }
                api_models::payouts::Bank::Pix(pix) => {
                    payments_grpc::payout_method::PayoutMethodData::Pix(
                        payments_grpc::PixBankTransferPayout::foreign_try_from(pix)?,
                    )
                }
                api_models::payouts::Bank::Trustly(trustly) => {
                    payments_grpc::payout_method::PayoutMethodData::Trustly(
                        payments_grpc::TrustlyBankTransferPayout::foreign_try_from(trustly)?,
                    )
                }
                api_models::payouts::Bank::OpenBanking(open_banking) => {
                    payments_grpc::payout_method::PayoutMethodData::OpenBanking(
                        payments_grpc::OpenBankingPayout::foreign_try_from(open_banking)?,
                    )
                }
                api_models::payouts::Bank::Payshap(payshap) => {
                    payments_grpc::payout_method::PayoutMethodData::Payshap(
                        payments_grpc::PayshapBankTransferPayout::foreign_try_from(payshap)?,
                    )
                }
                api_models::payouts::Bank::PayshapProxy(payshap_proxy) => {
                    payments_grpc::payout_method::PayoutMethodData::PayshapProxy(
                        payments_grpc::PayshapProxyBankTransferPayout::foreign_from(payshap_proxy),
                    )
                }
                api_models::payouts::Bank::Ted(ted) => {
                    payments_grpc::payout_method::PayoutMethodData::Ted(
                        payments_grpc::TedBankTransferPayout::foreign_try_from(ted)?,
                    )
                }
                api_models::payouts::Bank::Tes(tes) => {
                    payments_grpc::payout_method::PayoutMethodData::Tes(
                        payments_grpc::TesBankTransferPayout::foreign_from(tes),
                    )
                }
            },
            api_models::payouts::PayoutMethodData::BankTransfer(bank_transfer) => {
                match bank_transfer {
                    api_models::payouts::BankTransfer::Ach(ach) => {
                        payments_grpc::payout_method::PayoutMethodData::Ach(
                            payments_grpc::AchBankTransferPayout::foreign_try_from(ach)?,
                        )
                    }
                    api_models::payouts::BankTransfer::Bacs(bacs) => {
                        payments_grpc::payout_method::PayoutMethodData::Bacs(
                            payments_grpc::BacsBankTransferPayout::foreign_try_from(bacs)?,
                        )
                    }
                    api_models::payouts::BankTransfer::Sepa(sepa) => {
                        payments_grpc::payout_method::PayoutMethodData::Sepa(
                            payments_grpc::SepaBankTransferPayout::foreign_try_from(sepa)?,
                        )
                    }
                    api_models::payouts::BankTransfer::Pix(pix) => {
                        payments_grpc::payout_method::PayoutMethodData::Pix(
                            payments_grpc::PixBankTransferPayout::foreign_try_from(pix)?,
                        )
                    }
                    api_models::payouts::BankTransfer::Trustly(trustly) => {
                        payments_grpc::payout_method::PayoutMethodData::Trustly(
                            payments_grpc::TrustlyBankTransferPayout::foreign_try_from(trustly)?,
                        )
                    }
                    api_models::payouts::BankTransfer::PixKey(pix_key) => {
                        payments_grpc::payout_method::PayoutMethodData::PixKey(
                            payments_grpc::PixKeyBankTransferPayout::foreign_from(pix_key),
                        )
                    }
                    api_models::payouts::BankTransfer::PixEmv(pix_emv) => {
                        payments_grpc::payout_method::PayoutMethodData::PixEmv(
                            payments_grpc::PixEmvBankTransferPayout::foreign_from(pix_emv),
                        )
                    }
                    api_models::payouts::BankTransfer::OpenBanking(open_banking) => {
                        payments_grpc::payout_method::PayoutMethodData::OpenBanking(
                            payments_grpc::OpenBankingPayout::foreign_try_from(open_banking)?,
                        )
                    }
                    api_models::payouts::BankTransfer::Payshap(payshap) => {
                        payments_grpc::payout_method::PayoutMethodData::Payshap(
                            payments_grpc::PayshapBankTransferPayout::foreign_try_from(payshap)?,
                        )
                    }
                    api_models::payouts::BankTransfer::PayshapProxy(payshap_proxy) => {
                        payments_grpc::payout_method::PayoutMethodData::PayshapProxy(
                            payments_grpc::PayshapProxyBankTransferPayout::foreign_from(
                                payshap_proxy,
                            ),
                        )
                    }
                    api_models::payouts::BankTransfer::Ted(ted) => {
                        payments_grpc::payout_method::PayoutMethodData::Ted(
                            payments_grpc::TedBankTransferPayout::foreign_try_from(ted)?,
                        )
                    }
                    api_models::payouts::BankTransfer::Tes(tes) => {
                        payments_grpc::payout_method::PayoutMethodData::Tes(
                            payments_grpc::TesBankTransferPayout::foreign_from(tes),
                        )
                    }
                }
            }
            api_models::payouts::PayoutMethodData::Wallet(wallet) => match wallet {
                api_models::payouts::Wallet::ApplePayDecrypt(apple_pay) => {
                    payments_grpc::payout_method::PayoutMethodData::ApplePayDecrypt(
                        payments_grpc::ApplePayDecrypt::foreign_try_from(apple_pay)?,
                    )
                }
                api_models::payouts::Wallet::GooglePayDecrypt(google_pay) => {
                    payments_grpc::payout_method::PayoutMethodData::GooglePayDecrypt(
                        payments_grpc::GooglePayDecrypt::foreign_try_from(google_pay)?,
                    )
                }
                api_models::payouts::Wallet::Paypal(paypal) => {
                    payments_grpc::payout_method::PayoutMethodData::Paypal(
                        payments_grpc::Paypal::foreign_try_from(paypal)?,
                    )
                }
                api_models::payouts::Wallet::Venmo(venmo) => {
                    payments_grpc::payout_method::PayoutMethodData::Venmo(
                        payments_grpc::Venmo::foreign_try_from(venmo)?,
                    )
                }
                api_models::payouts::Wallet::Mifinity(mifinity) => {
                    payments_grpc::payout_method::PayoutMethodData::Mifinity(
                        payments_grpc::Mifinity::foreign_from(mifinity),
                    )
                }
            },
            api_models::payouts::PayoutMethodData::BankRedirect(bank_redirect) => {
                match bank_redirect {
                    api_models::payouts::BankRedirect::Interac(interac) => {
                        payments_grpc::payout_method::PayoutMethodData::Interac(
                            payments_grpc::InteracPayout::foreign_try_from(interac)?,
                        )
                    }
                    api_models::payouts::BankRedirect::OpenBankingUk(open_banking) => {
                        payments_grpc::payout_method::PayoutMethodData::OpenBankingUk(
                            payments_grpc::OpenBankingUkPayout::foreign_try_from(open_banking)?,
                        )
                    }
                }
            }
            api_models::payouts::PayoutMethodData::Passthrough(passthrough) => {
                payments_grpc::payout_method::PayoutMethodData::Passthrough(
                    payments_grpc::Passthrough::foreign_try_from(passthrough)?,
                )
            }
            api_models::payouts::PayoutMethodData::GiftCard(gift_card) => match gift_card {
                api_models::payouts::GiftCardPayout::PaySafeCard(paysafe_card) => {
                    payments_grpc::payout_method::PayoutMethodData::GiftCard(
                        payments_grpc::GiftCardPayoutData {
                            gift_card_type: Some(
                                payments_grpc::gift_card_payout_data::GiftCardType::PaysafeCard(
                                    payments_grpc::PaysafeCardData {
                                        paysafecard_account_id: paysafe_card.paysafecard_id.clone(),
                                    },
                                ),
                            ),
                        },
                    )
                }
            },
        };

        Ok(Self {
            payout_method_data: Some(payout_method_data),
        })
    }
}

#[cfg(feature = "payouts")]
impl transformers::ForeignTryFrom<&api_models::payouts::CardPayout> for payments_grpc::CardPayout {
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(item: &api_models::payouts::CardPayout) -> Result<Self, Self::Error> {
        Ok(Self {
            card_number: Some(
                CardNumber::from_str(&item.card_number.get_card_no()).change_context(
                    UnifiedConnectorServiceError::RequestEncodingFailedWithReason(
                        "Failed to parse card number".to_string(),
                    ),
                )?,
            ),
            card_exp_month: Some(item.expiry_month.clone()),
            card_exp_year: Some(item.expiry_year.clone()),
            card_holder_name: item.card_holder_name.clone(),
            card_network: item
                .card_network
                .clone()
                .map(payments_grpc::CardNetwork::foreign_from)
                .map(i32::from),
        })
    }
}

#[cfg(feature = "payouts")]
impl transformers::ForeignTryFrom<&api_models::payouts::AchBankTransfer>
    for payments_grpc::AchBankTransferPayout
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(item: &api_models::payouts::AchBankTransfer) -> Result<Self, Self::Error> {
        Ok(Self {
            bank_name: None,
            bank_country_code: item
                .bank_country_code
                .and_then(|c| payments_grpc::CountryAlpha2::from_str_name(&c.to_string()))
                .map(|country| country.into()),
            bank_city: item.bank_city.clone(),
            bank_account_number: Some(item.bank_account_number.clone()),
            bank_routing_number: Some(item.bank_routing_number.clone()),
        })
    }
}

#[cfg(feature = "payouts")]
impl transformers::ForeignTryFrom<&api_models::payouts::BacsBankTransfer>
    for payments_grpc::BacsBankTransferPayout
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(item: &api_models::payouts::BacsBankTransfer) -> Result<Self, Self::Error> {
        Ok(Self {
            bank_name: None,
            bank_country_code: item
                .bank_country_code
                .and_then(|c| payments_grpc::CountryAlpha2::from_str_name(&c.to_string()))
                .map(|country| country.into()),
            bank_city: item.bank_city.clone(),
            bank_account_number: Some(item.bank_account_number.clone()),
            bank_sort_code: Some(item.bank_sort_code.clone()),
        })
    }
}

#[cfg(feature = "payouts")]
impl transformers::ForeignTryFrom<&api_models::payouts::SepaBankTransfer>
    for payments_grpc::SepaBankTransferPayout
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(item: &api_models::payouts::SepaBankTransfer) -> Result<Self, Self::Error> {
        Ok(Self {
            bank_name: None,
            bank_country_code: item
                .bank_country_code
                .and_then(|c| payments_grpc::CountryAlpha2::from_str_name(&c.to_string()))
                .map(|country| country.into()),
            bank_city: item.bank_city.clone(),
            iban: Some(item.iban.clone()),
            bic: item.bic.clone(),
            account_holder_name: item.account_holder_name.clone(),
        })
    }
}

#[cfg(feature = "payouts")]
impl transformers::ForeignTryFrom<&api_models::payouts::TrustlyBankTransfer>
    for payments_grpc::TrustlyBankTransferPayout
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        item: &api_models::payouts::TrustlyBankTransfer,
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            iban: item.iban.clone(),
            bank_account_number: item.account_number.clone(),
            bank_number: item.bank_number.clone(),
            bank_country_code: payments_grpc::CountryAlpha2::from_str_name(
                &item.country_code.to_string(),
            )
            .map(|country| country.into())
            .ok_or_else(|| {
                error_stack::Report::new(
                    UnifiedConnectorServiceError::RequestEncodingFailedWithReason(format!(
                        "Unsupported bank country code for Trustly payout: {}",
                        item.country_code
                    )),
                )
            })?,
        })
    }
}

#[cfg(feature = "payouts")]
impl transformers::ForeignTryFrom<&api_models::payouts::TrustlyBankTransferData>
    for payments_grpc::TrustlyBankTransferPayout
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        item: &api_models::payouts::TrustlyBankTransferData,
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            iban: item.iban.clone(),
            bank_account_number: item.bank_account_number.clone(),
            bank_number: item.bank_number.clone(),
            bank_country_code: payments_grpc::CountryAlpha2::from_str_name(
                &item.bank_country_code.to_string(),
            )
            .map(|country| country.into())
            .ok_or_else(|| {
                error_stack::Report::new(
                    UnifiedConnectorServiceError::RequestEncodingFailedWithReason(format!(
                        "Unsupported bank country code for Trustly payout: {}",
                        item.bank_country_code
                    )),
                )
            })?,
        })
    }
}

#[cfg(feature = "payouts")]
impl ForeignFrom<&common_enums::BankType> for payments_grpc::BankType {
    fn foreign_from(item: &common_enums::BankType) -> Self {
        match item {
            common_enums::BankType::Checking => Self::Checking,
            common_enums::BankType::Savings => Self::Savings,
            common_enums::BankType::Salary => Self::Salary,
            common_enums::BankType::Payment => Self::Payment,
            common_enums::BankType::Bond => Self::Bond,
            common_enums::BankType::Current => Self::Current,
            common_enums::BankType::Transmission => Self::Transmission,
            common_enums::BankType::SubscriptionShare => Self::SubscriptionShare,
        }
    }
}

#[cfg(feature = "payouts")]
impl transformers::ForeignTryFrom<&api_models::payouts::PixBankTransfer>
    for payments_grpc::PixBankTransferPayout
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(item: &api_models::payouts::PixBankTransfer) -> Result<Self, Self::Error> {
        Ok(Self {
            bank_name: None,
            bank_branch: item.bank_branch.clone(),
            bank_account_number: item.bank_account_number.clone(),
            tax_id: item.tax_id.clone(),
            ispb: item.ispb.clone().map(Secret::new),
            bank_code: item.bank_code.clone(),
            bank_account_type: item
                .bank_account_type
                .as_ref()
                .map(|bank_type| i32::from(payments_grpc::BankType::foreign_from(bank_type))),
            account_holder_name: item.account_holder_name.clone(),
        })
    }
}

#[cfg(feature = "payouts")]
impl transformers::ForeignTryFrom<&api_models::payouts::PixAccountBankTransfer>
    for payments_grpc::PixBankTransferPayout
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        item: &api_models::payouts::PixAccountBankTransfer,
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            bank_name: None,
            bank_branch: item.bank_branch.clone(),
            bank_account_number: Some(item.bank_account_number.clone()),
            tax_id: item.tax_id.clone(),
            ispb: item.ispb.clone().map(Secret::new),
            bank_code: item.bank_code.clone(),
            bank_account_type: item
                .bank_account_type
                .as_ref()
                .map(|bank_type| i32::from(payments_grpc::BankType::foreign_from(bank_type))),
            account_holder_name: item.account_holder_name.clone(),
        })
    }
}

#[cfg(feature = "payouts")]
impl transformers::ForeignTryFrom<&api_models::payouts::TedBankTransfer>
    for payments_grpc::TedBankTransferPayout
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(item: &api_models::payouts::TedBankTransfer) -> Result<Self, Self::Error> {
        let bank_name = item
            .bank_name
            .map(payments_grpc::BankNames::foreign_try_from)
            .transpose()?;

        Ok(Self {
            bank_name: bank_name.map(Into::into),
            bank_code: item.bank_code.clone(),
            ispb: item.ispb.clone().map(Secret::new),
            bank_branch: item.bank_branch.clone(),
            bank_account_number: Some(item.bank_account_number.clone()),
            bank_account_type: item
                .bank_account_type
                .as_ref()
                .map(|bank_type| i32::from(payments_grpc::BankType::foreign_from(bank_type))),
            tax_id: item.tax_id.clone(),
            account_holder_name: item.account_holder_name.clone(),
        })
    }
}

#[cfg(feature = "payouts")]
impl transformers::ForeignTryFrom<&api_models::payouts::ApplePayDecrypt>
    for payments_grpc::ApplePayDecrypt
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(item: &api_models::payouts::ApplePayDecrypt) -> Result<Self, Self::Error> {
        Ok(Self {
            dpan: Some(
                CardNumber::from_str(&item.dpan.get_card_no()).change_context(
                    UnifiedConnectorServiceError::RequestEncodingFailedWithReason(
                        "Failed to parse card number".to_string(),
                    ),
                )?,
            ),
            expiry_month: Some(item.expiry_month.clone()),
            expiry_year: Some(item.expiry_year.clone()),
            card_holder_name: item.card_holder_name.clone(),
            card_network: item
                .card_network
                .clone()
                .map(payments_grpc::CardNetwork::foreign_from)
                .map(i32::from),
        })
    }
}

#[cfg(feature = "payouts")]
impl transformers::ForeignTryFrom<&api_models::payouts::GooglePayDecrypt>
    for payments_grpc::GooglePayDecrypt
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(item: &api_models::payouts::GooglePayDecrypt) -> Result<Self, Self::Error> {
        Ok(Self {
            application_primary_account_number: Some(
                CardNumber::from_str(&item.application_primary_account_number.get_card_no())
                    .change_context(
                        UnifiedConnectorServiceError::RequestEncodingFailedWithReason(
                            "Failed to parse card number".to_string(),
                        ),
                    )?,
            ),
            expiry_month: Some(item.expiry_month.clone()),
            expiry_year: Some(item.expiry_year.clone()),
            card_holder_name: item.card_holder_name.clone(),
            card_network: item
                .card_network
                .clone()
                .map(payments_grpc::CardNetwork::foreign_from)
                .map(i32::from),
        })
    }
}

#[cfg(feature = "payouts")]
impl transformers::ForeignTryFrom<&api_models::payouts::Paypal> for payments_grpc::Paypal {
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(item: &api_models::payouts::Paypal) -> Result<Self, Self::Error> {
        Ok(Self {
            email: item
                .email
                .as_ref()
                .map(|e| Secret::new(e.clone().expose().expose())),
            telephone_number: item.telephone_number.clone(),
            paypal_id: item.paypal_id.clone(),
        })
    }
}

#[cfg(feature = "payouts")]
impl transformers::ForeignTryFrom<&api_models::payouts::Venmo> for payments_grpc::Venmo {
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(item: &api_models::payouts::Venmo) -> Result<Self, Self::Error> {
        Ok(Self {
            telephone_number: item.telephone_number.clone(),
        })
    }
}

#[cfg(feature = "payouts")]
impl ForeignFrom<&api_models::payouts::Mifinity> for payments_grpc::Mifinity {
    fn foreign_from(item: &api_models::payouts::Mifinity) -> Self {
        Self {
            destination_account: Some(item.destination_account.clone()),
        }
    }
}

#[cfg(feature = "payouts")]
impl transformers::ForeignTryFrom<&api_models::payouts::Interac> for payments_grpc::InteracPayout {
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(item: &api_models::payouts::Interac) -> Result<Self, Self::Error> {
        Ok(Self {
            email: Some(Secret::new(item.email.clone().expose().expose())),
        })
    }
}

#[cfg(feature = "payouts")]
impl transformers::ForeignTryFrom<&api_models::payouts::OpenBanking>
    for payments_grpc::OpenBankingPayout
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(item: &api_models::payouts::OpenBanking) -> Result<Self, Self::Error> {
        Ok(Self {
            account_holder_name: Some(item.account_holder_name.clone()),
            iban: Some(item.iban.clone()),
        })
    }
}

#[cfg(feature = "payouts")]
impl transformers::ForeignTryFrom<&api_models::payouts::OpenBankingUk>
    for payments_grpc::OpenBankingUkPayout
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(item: &api_models::payouts::OpenBankingUk) -> Result<Self, Self::Error> {
        Ok(Self {
            account_holder_name: Some(item.account_holder_name.clone()),
            iban: Some(item.iban.clone()),
        })
    }
}

#[cfg(feature = "payouts")]
impl transformers::ForeignTryFrom<&api_models::payouts::Passthrough>
    for payments_grpc::Passthrough
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(item: &api_models::payouts::Passthrough) -> Result<Self, Self::Error> {
        Ok(Self {
            psp_token: item.psp_token.clone().expose(),
            token_type: payments_grpc::PaymentMethodType::foreign_from(item.token_type).into(),
            psp_customer_id: item.psp_customer_id.clone(),
        })
    }
}
#[cfg(feature = "payouts")]
impl transformers::ForeignTryFrom<&api_models::payouts::BankTransfer>
    for payments_grpc::SourceBankData
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(item: &api_models::payouts::BankTransfer) -> Result<Self, Self::Error> {
        let source_bank_data = match item {
            api_models::payouts::BankTransfer::Ach(ach) => {
                Some(payments_grpc::source_bank_data::SourceBankData::Ach(
                    payments_grpc::AchBankTransferPayout::foreign_try_from(ach)?,
                ))
            }
            api_models::payouts::BankTransfer::Bacs(bacs) => {
                Some(payments_grpc::source_bank_data::SourceBankData::Bacs(
                    payments_grpc::BacsBankTransferPayout::foreign_try_from(bacs)?,
                ))
            }
            api_models::payouts::BankTransfer::Sepa(sepa) => {
                Some(payments_grpc::source_bank_data::SourceBankData::Sepa(
                    payments_grpc::SepaBankTransferPayout::foreign_try_from(sepa)?,
                ))
            }
            api_models::payouts::BankTransfer::Pix(pix) => {
                Some(payments_grpc::source_bank_data::SourceBankData::Pix(
                    payments_grpc::PixBankTransferPayout::foreign_try_from(pix)?,
                ))
            }
            api_models::payouts::BankTransfer::PixKey(pix_key) => {
                Some(payments_grpc::source_bank_data::SourceBankData::PixKey(
                    payments_grpc::PixKeyBankTransferPayout::foreign_from(pix_key),
                ))
            }
            api_models::payouts::BankTransfer::PixEmv(pix_emv) => {
                Some(payments_grpc::source_bank_data::SourceBankData::PixEmv(
                    payments_grpc::PixEmvBankTransferPayout::foreign_from(pix_emv),
                ))
            }
            api_models::payouts::BankTransfer::Trustly(trustly) => {
                Some(payments_grpc::source_bank_data::SourceBankData::Trustly(
                    payments_grpc::TrustlyBankTransferPayout::foreign_try_from(trustly)?,
                ))
            }
            api_models::payouts::BankTransfer::OpenBanking(_) => Err(error_stack::Report::new(
                UnifiedConnectorServiceError::RequestEncodingFailedWithReason(
                    "OpenBanking bank transfer not supported for Unified Connector Service"
                        .to_string(),
                ),
            ))?,
            api_models::payouts::BankTransfer::Payshap(payshap) => {
                Some(payments_grpc::source_bank_data::SourceBankData::Payshap(
                    payments_grpc::PayshapBankTransferPayout::foreign_try_from(payshap)?,
                ))
            }
            api_models::payouts::BankTransfer::PayshapProxy(payshap_proxy) => Some(
                payments_grpc::source_bank_data::SourceBankData::PayshapProxy(
                    payments_grpc::PayshapProxyBankTransferPayout::foreign_from(payshap_proxy),
                ),
            ),
            api_models::payouts::BankTransfer::Ted(ted) => {
                Some(payments_grpc::source_bank_data::SourceBankData::Ted(
                    payments_grpc::TedBankTransferPayout::foreign_try_from(ted)?,
                ))
            }
            api_models::payouts::BankTransfer::Tes(tes) => {
                Some(payments_grpc::source_bank_data::SourceBankData::Tes(
                    payments_grpc::TesBankTransferPayout::foreign_from(tes),
                ))
            }
        };
        Ok(Self { source_bank_data })
    }
}

#[cfg(feature = "payouts")]
impl ForeignFrom<&api_models::payouts::PixKeyBankTransfer>
    for payments_grpc::PixKeyBankTransferPayout
{
    fn foreign_from(item: &api_models::payouts::PixKeyBankTransfer) -> Self {
        Self {
            pix_key: Some(item.pix_key.clone()),
        }
    }
}

#[cfg(feature = "payouts")]
impl ForeignFrom<&api_models::payouts::PixEmvBankTransfer>
    for payments_grpc::PixEmvBankTransferPayout
{
    fn foreign_from(item: &api_models::payouts::PixEmvBankTransfer) -> Self {
        Self {
            emv: Some(item.emv.clone()),
        }
    }
}

#[cfg(feature = "payouts")]
impl transformers::ForeignTryFrom<&api_models::payouts::PayshapBankTransfer>
    for payments_grpc::PayshapBankTransferPayout
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        item: &api_models::payouts::PayshapBankTransfer,
    ) -> Result<Self, Self::Error> {
        let bank_name = item
            .bank_name
            .map(payments_grpc::BankNames::foreign_try_from)
            .transpose()?;

        Ok(Self {
            bank_account_number: Some(item.bank_account_number.clone()),
            account_holder_name: item.account_holder_name.clone(),
            bank_name: bank_name.map(Into::into),
        })
    }
}

#[cfg(feature = "payouts")]
impl ForeignFrom<&api_models::payouts::PayshapProxyBankTransfer>
    for payments_grpc::PayshapProxyBankTransferPayout
{
    fn foreign_from(item: &api_models::payouts::PayshapProxyBankTransfer) -> Self {
        Self {
            cellphone: item.cellphone.clone(),
            shap_id: item.shap_id.clone(),
        }
    }
}

use hyperswitch_domain_models::{
    router_flow_types::payments::CalculateSurcharge,
    router_request_types::PaymentsSurchargeCalculationData,
    router_response_types::SurchargeCalculationResponseData,
};

impl
    transformers::ForeignTryFrom<(
        &RouterData<
            CalculateSurcharge,
            PaymentsSurchargeCalculationData,
            SurchargeCalculationResponseData,
        >,
    )> for payments_grpc::SurchargeServiceCalculateRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        (router_data,): (
            &RouterData<
                CalculateSurcharge,
                PaymentsSurchargeCalculationData,
                SurchargeCalculationResponseData,
            >,
        ),
    ) -> Result<Self, Self::Error> {
        let amount = payments_grpc::Money {
            minor_amount: router_data.request.amount.get_amount_as_i64(),
            currency: payments_grpc::Currency::foreign_try_from(router_data.request.currency)?
                .into(),
        };

        let postal_code = router_data
            .request
            .postal_code
            .clone()
            .map(|code| code.expose().into());

        Ok(Self {
            merchant_surcharge_id: Some(router_data.payment_id.clone()),
            amount: Some(amount),
            card_bin: router_data.request.card_iin.clone(),
            postal_code,
            previous_connector_surcharge_id: router_data
                .request
                .previous_connector_surcharge_id
                .clone(),
            country: router_data
                .request
                .country
                .as_ref()
                .and_then(|c| payments_grpc::CountryAlpha2::from_str_name(&c.to_string()))
                .map(|country| country.into()),
            surcharge_strategy: router_data
                .request
                .external_surcharge_strategy
                .map(|s| payments_grpc::SurchargeStrategy::foreign_from(s).into()),
        })
    }
}

impl ForeignFrom<common_enums::SurchargeStrategy> for payments_grpc::SurchargeStrategy {
    fn foreign_from(strategy: common_enums::SurchargeStrategy) -> Self {
        match strategy {
            common_enums::SurchargeStrategy::Apply => Self::Apply,
            common_enums::SurchargeStrategy::Waive => Self::Waive,
        }
    }
}

impl transformers::ForeignTryFrom<payments_grpc::SurchargeServiceCalculateResponse>
    for Result<SurchargeCalculationResponseData, ErrorResponse>
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        grpc_response: payments_grpc::SurchargeServiceCalculateResponse,
    ) -> Result<Self, Self::Error> {
        let status_code = convert_connector_service_status_code(grpc_response.status_code)?;

        match grpc_response.error.as_ref() {
            Some(error_info) => Ok(Err(build_ucs_connector_error_response(
                error_info,
                status_code,
                grpc_response.connector_surcharge_id.clone().or_else(|| {
                    error_info
                        .connector_details
                        .as_ref()
                        .and_then(|details| details.connector_transaction_id.clone())
                }),
            ))),
            None => {
                let surcharge_amount = grpc_response
                    .surcharge_amount
                    .map(|money| MinorUnit::new(money.minor_amount))
                    .unwrap_or_else(MinorUnit::zero);

                let external_surcharge_transaction_id = grpc_response
                    .connector_surcharge_id
                    .unwrap_or_else(|| common_types::consts::NO_SURCHARGE_ID_FOUND.to_string());

                let surcharge_fee_percent = grpc_response
                    .surcharge_percentage
                    .map(|percent| {
                        types::Percentage::<2>::from_string(percent.to_string())
                            .change_context(UnifiedConnectorServiceError::ParsingFailed)
                            .attach_printable("Failed to parse surcharge percentage")
                    })
                    .transpose()?;

                Ok(Ok(SurchargeCalculationResponseData {
                    surcharge_amount,
                    connector_surcharge_id: external_surcharge_transaction_id,
                    surcharge_fee_percent,
                    error_code: None,
                    error_message: None,
                }))
            }
        }
    }
}

/// AVS / CVV results the connector returned, repeated on follow-ups. Connectors such as Rapid
/// Connect store them as `{"avs_result_code": …, "cvv_result_code": …}`.
fn payment_checks_to_grpc(
    payment_checks: Option<serde_json::Value>,
) -> Option<payments_grpc::CardPaymentChecks> {
    let checks = payment_checks?;
    let code = |key: &str| {
        checks
            .get(key)
            .and_then(|value| value.as_str())
            .map(str::to_owned)
    };
    Some(payments_grpc::CardPaymentChecks {
        avs_result_code: code("avs_result_code"),
        cvv_result_code: code("cvv_result_code"),
    })
}

impl ForeignFrom<AdditionalCardInfo> for payments_grpc::AdditionalCardInfo {
    fn foreign_from(value: AdditionalCardInfo) -> Self {
        Self {
            card_issuer: value.card_issuer,
            last4: value.last4,
            card_isin: value.card_isin,
            card_extended_bin: value.card_extended_bin,
            card_exp_month: value.card_exp_month,
            card_exp_year: value.card_exp_year,
            card_holder_name: value.card_holder_name,
            card_bin: None,
            card_type: None,
            auth_code: value.auth_code,
            card_subtype: value.card_subtype,
            card_segment_type: value
                .card_segment_type
                .map(|cst| payments_grpc::CardSegmentType::foreign_from(cst).into()),
            funding_source: value
                .funding_source
                .map(|fs| payments_grpc::FundingSource::foreign_from(fs).into()),
            issuer_country: value
                .card_issuing_country_code
                .and_then(|c| payments_grpc::CountryAlpha2::from_str_name(&c))
                .map(|c| c.into()),
            card_network: value.card_network.map(|cn| cn.to_string()),
            payment_checks: payment_checks_to_grpc(value.payment_checks),
        }
    }
}

impl ForeignFrom<ApplepayPaymentMethod> for payments_grpc::AdditionalApplePayInfo {
    fn foreign_from(apple_pay: ApplepayPaymentMethod) -> Self {
        let card_info = payments_grpc::AdditionalCardInfo {
            card_issuer: apple_pay.issuer_name,
            last4: None,
            card_isin: None,
            card_extended_bin: None,
            card_exp_month: apple_pay.card_exp_month,
            card_exp_year: apple_pay.card_exp_year,
            card_holder_name: None,
            card_bin: apple_pay.card_bin,
            card_type: apple_pay
                .card_type
                .map(|card_type| payments_grpc::CardType::foreign_from(card_type).into()),
            auth_code: apple_pay.auth_code,
            card_subtype: apple_pay.card_subtype,
            card_segment_type: apple_pay
                .card_segment_type
                .map(|cst| payments_grpc::CardSegmentType::foreign_from(cst).into()),
            funding_source: apple_pay
                .funding_source
                .map(|fs| payments_grpc::FundingSource::foreign_from(fs).into()),
            issuer_country: apple_pay
                .issuer_country
                .and_then(|country| {
                    payments_grpc::CountryAlpha2::from_str_name(&country.to_string())
                })
                .map(|country_code| country_code.into()),
            card_network: Some(apple_pay.network),
            payment_checks: payment_checks_to_grpc(apple_pay.payment_checks),
        };
        Self {
            display_name: apple_pay.display_name,
            card_info: Some(card_info),
            device_pan_bin: apple_pay.device_pan_bin,
        }
    }
}

impl ForeignFrom<WalletAdditionalDataForCard> for payments_grpc::AdditionalGooglePayInfo {
    fn foreign_from(wallet_card: WalletAdditionalDataForCard) -> Self {
        let card_info = payments_grpc::AdditionalCardInfo {
            card_issuer: wallet_card.issuer_name,
            last4: wallet_card.last4,
            card_isin: None,
            card_extended_bin: None,
            card_exp_month: wallet_card.card_exp_month,
            card_exp_year: wallet_card.card_exp_year,
            card_holder_name: None,
            card_bin: wallet_card.card_bin,
            card_type: wallet_card
                .card_type
                .map(|card_type| payments_grpc::CardType::foreign_from(card_type).into()),
            auth_code: wallet_card.auth_code,
            card_subtype: wallet_card.card_subtype,
            card_segment_type: wallet_card
                .card_segment_type
                .map(|cst| payments_grpc::CardSegmentType::foreign_from(cst).into()),
            funding_source: wallet_card
                .funding_source
                .map(|fs| payments_grpc::FundingSource::foreign_from(fs).into()),
            issuer_country: wallet_card
                .issuer_country
                .and_then(|country| {
                    payments_grpc::CountryAlpha2::from_str_name(&country.to_string())
                })
                .map(|country_code| country_code.into()),
            card_network: wallet_card.card_network,
            payment_checks: payment_checks_to_grpc(wallet_card.payment_checks),
        };
        Self {
            payment_method_data_type: wallet_card.payment_method_data_type,
            email: wallet_card
                .email
                .map(|email| Secret::new(email.expose().expose())),
            card_info: Some(card_info),
            device_pan_bin: wallet_card.device_pan_bin,
        }
    }
}

impl ForeignFrom<AdditionalPaymentData> for payments_grpc::AdditionalPaymentData {
    fn foreign_from(value: AdditionalPaymentData) -> Self {
        match value {
            AdditionalPaymentData::Card(card_info) => {
                Self {
                    payment_method_data: Some(
                        payments_grpc::additional_payment_data::PaymentMethodData::Card(
                            ForeignFrom::<AdditionalCardInfo>::foreign_from(*card_info),
                        ),
                    ),
                }
            }
            AdditionalPaymentData::Wallet {
                apple_pay,
                google_pay,
                ..
            } => {
                let wallet_data = match (apple_pay, google_pay) {
                    (Some(apple_pay_method), _) => {
                        Some(payments_grpc::additional_wallet_info::WalletData::ApplePay(
                            ForeignFrom::<ApplepayPaymentMethod>::foreign_from(*apple_pay_method),
                        ))
                    }
                    (None, Some(wallet_card_data)) => Some(
                        payments_grpc::additional_wallet_info::WalletData::GooglePay(
                            ForeignFrom::<WalletAdditionalDataForCard>::foreign_from(
                                *wallet_card_data,
                            ),
                        ),
                    ),
                    (None, None) => None,
                };
                Self {
                    payment_method_data: Some(
                        payments_grpc::additional_payment_data::PaymentMethodData::Wallet(
                            payments_grpc::AdditionalWalletInfo { wallet_data },
                        ),
                    ),
                }
            }
            // Sent as card info so follow-ups can repeat the auth code and payment checks.
            AdditionalPaymentData::NetworkToken(network_token) => Self {
                payment_method_data: Some(
                    payments_grpc::additional_payment_data::PaymentMethodData::Card(
                        payments_grpc::AdditionalCardInfo {
                            card_issuer: network_token.card_issuer,
                            last4: network_token.last4,
                            card_isin: None,
                            card_extended_bin: None,
                            card_exp_month: network_token.token_exp_month,
                            card_exp_year: network_token.token_exp_year,
                            card_holder_name: network_token.card_holder_name,
                            card_bin: None,
                            card_type: None,
                            auth_code: network_token.auth_code,
                            card_subtype: None,
                            card_segment_type: None,
                            funding_source: None,
                            issuer_country: network_token
                                .card_issuing_country
                                .and_then(|country| {
                                    payments_grpc::CountryAlpha2::from_str_name(&country)
                                })
                                .map(|country| country.into()),
                            card_network: network_token
                                .card_network
                                .map(|card_network| card_network.to_string()),
                            payment_checks: payment_checks_to_grpc(network_token.payment_checks),
                        },
                    ),
                ),
            },
            _ => Self {
                payment_method_data: None,
            },
        }
    }
}

// ============================================================================
// SPLIT REFUND TYPES
// ============================================================================

impl ForeignFrom<&router_request_types::SplitRefundsRequest>
    for payments_grpc::SplitRefundsDetails
{
    fn foreign_from(split_refunds: &router_request_types::SplitRefundsRequest) -> Self {
        let split_refund_type = match split_refunds {
            router_request_types::SplitRefundsRequest::StripeSplitRefund(stripe) => Some(
                payments_grpc::split_refunds_details::SplitRefundType::StripeSplitRefund(
                    payments_grpc::StripeSplitRefundData::foreign_from(stripe),
                ),
            ),
            router_request_types::SplitRefundsRequest::AdyenSplitRefund(adyen) => Some(
                payments_grpc::split_refunds_details::SplitRefundType::AdyenSplitRefund(
                    payments_grpc::AdyenSplitData::foreign_from(adyen),
                ),
            ),
            router_request_types::SplitRefundsRequest::XenditSplitRefund(_) => None,
        };
        Self { split_refund_type }
    }
}

impl ForeignFrom<&router_request_types::StripeSplitRefund>
    for payments_grpc::StripeSplitRefundData
{
    fn foreign_from(stripe: &router_request_types::StripeSplitRefund) -> Self {
        Self {
            // `charge_id` is a plain proto3 string, so prost leaves an empty value off the wire
            // entirely - which is how an unresolved charge id reaches connector-service as an
            // absent field. Requires the connector-service side to read it as optional
            // (juspay/connector-service `optional string charge_id`), so that deploys first.
            charge_id: stripe.charge_id.clone().unwrap_or_default(),
            transfer_account_id: stripe.transfer_account_id.clone(),
            charge_type: payments_grpc::PaymentChargeType::foreign_from(&stripe.charge_type).into(),
            options: Some(payments_grpc::ChargeRefundsOptions::foreign_from(
                &stripe.options,
            )),
        }
    }
}

impl ForeignFrom<&api_models::enums::PaymentChargeType> for payments_grpc::PaymentChargeType {
    fn foreign_from(charge_type: &api_models::enums::PaymentChargeType) -> Self {
        match charge_type {
            api_models::enums::PaymentChargeType::Stripe(
                common_enums::StripeChargeType::Direct,
            ) => Self::StripeDirect,
            api_models::enums::PaymentChargeType::Stripe(
                common_enums::StripeChargeType::Destination,
            ) => Self::StripeDestination,
        }
    }
}

impl ForeignFrom<&router_request_types::ChargeRefundsOptions>
    for payments_grpc::ChargeRefundsOptions
{
    fn foreign_from(options: &router_request_types::ChargeRefundsOptions) -> Self {
        let charge_option = match options {
            router_request_types::ChargeRefundsOptions::Destination(dest) => Some(
                payments_grpc::charge_refunds_options::ChargeOption::Destination(
                    payments_grpc::DestinationChargeRefund::foreign_from(dest),
                ),
            ),
            router_request_types::ChargeRefundsOptions::Direct(direct) => {
                Some(payments_grpc::charge_refunds_options::ChargeOption::Direct(
                    payments_grpc::DirectChargeRefund::foreign_from(direct),
                ))
            }
        };
        Self { charge_option }
    }
}

impl ForeignFrom<&router_request_types::DestinationChargeRefund>
    for payments_grpc::DestinationChargeRefund
{
    fn foreign_from(dest: &router_request_types::DestinationChargeRefund) -> Self {
        Self {
            revert_platform_fee: dest.revert_platform_fee,
            revert_transfer: dest.revert_transfer,
        }
    }
}

impl ForeignFrom<&router_request_types::DirectChargeRefund> for payments_grpc::DirectChargeRefund {
    fn foreign_from(direct: &router_request_types::DirectChargeRefund) -> Self {
        Self {
            revert_platform_fee: direct.revert_platform_fee,
        }
    }
}

impl ForeignFrom<&common_types::domain::AdyenSplitData> for payments_grpc::AdyenSplitData {
    fn foreign_from(adyen: &common_types::domain::AdyenSplitData) -> Self {
        Self {
            store: adyen.store.clone(),
            split_items: adyen
                .split_items
                .iter()
                .map(payments_grpc::AdyenSplitItem::foreign_from)
                .collect(),
        }
    }
}

impl ForeignFrom<&common_types::domain::AdyenSplitItem> for payments_grpc::AdyenSplitItem {
    fn foreign_from(item: &common_types::domain::AdyenSplitItem) -> Self {
        Self {
            amount: item.amount.map(|a| a.get_amount_as_i64()),
            split_type: payments_grpc::AdyenSplitType::foreign_from(&item.split_type).into(),
            account: item.account.clone(),
            reference: item.reference.clone(),
            description: item.description.clone(),
        }
    }
}

impl ForeignFrom<&common_enums::AdyenSplitType> for payments_grpc::AdyenSplitType {
    fn foreign_from(split_type: &common_enums::AdyenSplitType) -> Self {
        match split_type {
            common_enums::AdyenSplitType::BalanceAccount => Self::BalanceAccount,
            common_enums::AdyenSplitType::AcquiringFees => Self::AcquiringFees,
            common_enums::AdyenSplitType::PaymentFee => Self::PaymentFee,
            common_enums::AdyenSplitType::AdyenFees => Self::AdyenFees,
            common_enums::AdyenSplitType::AdyenCommission => Self::AdyenCommission,
            common_enums::AdyenSplitType::AdyenMarkup => Self::AdyenMarkup,
            common_enums::AdyenSplitType::Interchange => Self::Interchange,
            common_enums::AdyenSplitType::SchemeFee => Self::SchemeFee,
            common_enums::AdyenSplitType::Commission => Self::Commission,
            common_enums::AdyenSplitType::TopUp => Self::TopUp,
            common_enums::AdyenSplitType::Vat => Self::Vat,
        }
    }
}

// ============================================================================
// SPLIT PAYMENT TYPES
// ============================================================================

impl ForeignFrom<&common_types::payments::SplitPaymentsRequest>
    for payments_grpc::SplitPaymentsDetails
{
    fn foreign_from(split_payments: &common_types::payments::SplitPaymentsRequest) -> Self {
        let split_payment_type = match split_payments {
            common_types::payments::SplitPaymentsRequest::StripeSplitPayment(stripe) => Some(
                payments_grpc::split_payments_details::SplitPaymentType::StripeSplitPayment(
                    payments_grpc::StripeSplitPaymentData::foreign_from(stripe),
                ),
            ),
            common_types::payments::SplitPaymentsRequest::AdyenSplitPayment(adyen) => Some(
                payments_grpc::split_payments_details::SplitPaymentType::AdyenSplitPayment(
                    payments_grpc::AdyenSplitData::foreign_from(adyen),
                ),
            ),
            common_types::payments::SplitPaymentsRequest::XenditSplitPayment(_) => None,
            common_types::payments::SplitPaymentsRequest::PayloadSplitPayment(_) => None,
        };
        Self { split_payment_type }
    }
}

impl ForeignFrom<&common_types::payments::StripeSplitPaymentRequest>
    for payments_grpc::StripeSplitPaymentData
{
    fn foreign_from(stripe: &common_types::payments::StripeSplitPaymentRequest) -> Self {
        Self {
            charge_type: payments_grpc::PaymentChargeType::foreign_from(&stripe.charge_type).into(),
            application_fees: stripe.application_fees.map(|fee| fee.get_amount_as_i64()),
            transfer_account_id: stripe.transfer_account_id.clone(),
            on_behalf_of: stripe.on_behalf_of.clone(),
        }
    }
}

impl transformers::ForeignTryFrom<payments_grpc::NotifyConnectorResponse>
    for NotifyConnectorResponseData
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        grpc_response: payments_grpc::NotifyConnectorResponse,
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            status_code: u16::try_from(grpc_response.status_code)
                .change_context(UnifiedConnectorServiceError::ParsingFailed)
                .attach_printable("Failed to parse status code from UCS response")?,
            error_code: grpc_response.error.as_ref().and_then(|error_info| {
                error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.code.clone())
            }),
            error_message: grpc_response.error.as_ref().and_then(|error_info| {
                error_info
                    .connector_details
                    .as_ref()
                    .and_then(|cd| cd.message.clone())
            }),
        })
    }
}

/// Build the pre-risk-check request from the FRM `Checkout` router data.
///
/// Everything the risk provider needs is already on the router data: the
/// request carries the instrument and buyer details, and the top-level fields
/// carry address, token, access token and `frm_metadata`.
impl
    transformers::ForeignTryFrom<
        &RouterData<frm_api::Checkout, FraudCheckCheckoutData, FraudCheckResponseData>,
    > for payments_grpc::FrmServicePreRiskCheckRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        router_data: &RouterData<frm_api::Checkout, FraudCheckCheckoutData, FraudCheckResponseData>,
    ) -> Result<Self, Self::Error> {
        let request = &router_data.request;

        let currency = request.currency.ok_or_else(|| {
            error_stack::report!(UnifiedConnectorServiceError::MissingRequiredField {
                field_name: "currency".into(),
            })
        })?;
        let grpc_currency = payments_grpc::Currency::foreign_try_from(currency)?;

        let amount = payments_grpc::Money {
            minor_amount: request.amount.get_amount_as_i64(),
            currency: grpc_currency.into(),
        };

        // `customer_id` is the stable merchant-side key risk providers use to
        // build cross-transaction history for the buyer; the contact details
        // alongside it are what they match on when the id is new.
        let has_customer = request.customer_id.is_some()
            || request.customer_name.is_some()
            || request.email.is_some()
            || request.phone.is_some();
        let customer_info = has_customer.then(|| payments_grpc::Customer {
            id: request
                .customer_id
                .as_ref()
                .map(|id| id.get_string_repr().to_owned()),
            // Sent as the full name; providers that want the parts split it
            // themselves, since Hyperswitch does not store them apart.
            name: request
                .customer_name
                .as_ref()
                .map(|name| name.peek().to_owned()),
            email: request
                .email
                .as_ref()
                .map(|email| Secret::new(email.peek().to_owned())),
            phone_number: request
                .phone
                .as_ref()
                .map(|phone| Secret::new(phone.peek().to_owned())),
            phone_country_code: request.phone_country_code.clone(),
            ..Default::default()
        });

        // Reuses the same builder the payments UCS path uses, so the instrument
        // is encoded identically for a risk check and for the authorization that
        // follows it.
        //
        // A payment method Hyperswitch cannot encode degrades to `None` rather
        // than failing: the FRM pre-check propagates its error with `?` in
        // `pre_payment_frm_core`, so returning `Err` here would fail the payment
        // outright over a risk-signal encoding problem.
        let payment_method =
            request
                .payment_method_data_full
                .as_ref()
                .and_then(|payment_method_data| {
                    unified_connector_service::build_unified_connector_service_payment_method(
                        payment_method_data.clone(),
                        router_data.payment_method_type,
                        router_data.payment_method_token.as_ref(),
                        None,
                    )
                    .inspect_err(|error| {
                        router_env::logger::warn!(
                            ?error,
                            "Failed to encode the payment method for the FRM pre risk check; \
                         the provider will score this transaction without instrument details"
                        )
                    })
                    .ok()
                });

        // Merchant identity for risk scoring. The MCC lives on the business
        // profile, which this path does not load, so it is left unset rather
        // than issuing an extra fetch for a field no current provider reads.
        let merchant_details = Some(payments_grpc::MerchantDetails {
            merchant_id: Some(router_data.merchant_id.get_string_repr().to_owned()),
            merchant_category_code: None,
            merchant_country_code: None,
            merchant_name: None,
        });

        // Same converter the payments flows use, so the provider gets the full
        // device fingerprint (screen, timezone, OS, device model, referer) rather
        // than a user-agent/IP subset. Fail-soft for the same reason as the
        // payment method above: a malformed browser_info must not fail the check.
        let browser_info = request.browser_info.as_ref().and_then(|info| {
            payments_grpc::BrowserInformation::foreign_try_from(info.clone())
                .inspect_err(|error| {
                    router_env::logger::warn!(
                        ?error,
                        "Failed to encode browser info for the FRM pre risk check; \
                         the provider will score this transaction without device details"
                    )
                })
                .ok()
        });

        let order_details = build_ucs_order_details(request.order_details.as_deref());

        Ok(Self {
            amount: Some(amount),
            customer_info,
            payment_method,
            browser_info,
            // Carries the `fraud_check` row id (see the checkout flow), which
            // providers key their dedup/correlation on.
            merchant_transaction_id: Some(router_data.connector_request_reference_id.clone()),
            order_details,
            address: Some(payments_grpc::PaymentAddress::foreign_try_from(
                router_data.address.clone(),
            )?),
            merchant_details,
            connector_feature_data: router_data
                .frm_metadata
                .as_ref()
                .map(|metadata| Secret::new(metadata.clone().expose().to_string())),
            // Bearer-authenticated providers read the token from
            // `state.access_token`; the connector-service threads it onto FrmFlowData.
            state: router_data
                .access_token
                .as_ref()
                .map(ConnectorState::foreign_from),
            ..Default::default()
        })
    }
}

/// Parses an evidence date into unix seconds. Accepts unix seconds, an RFC 3339
/// timestamp or an ISO 8601 calendar date (taken as midnight UTC); anything else is
/// refused rather than dropped.
fn parse_dispute_evidence_date(
    value: Option<&String>,
    field_name: &'static str,
) -> Result<Option<i64>, error_stack::Report<UnifiedConnectorServiceError>> {
    value
        .map(|raw| {
            let raw = raw.trim();
            raw.parse::<i64>()
                .ok()
                .or_else(|| {
                    time::OffsetDateTime::parse(raw, &time::format_description::well_known::Rfc3339)
                        .ok()
                        .map(|date_time| date_time.unix_timestamp())
                })
                .or_else(|| {
                    time::Date::parse(raw, &time::format_description::well_known::Iso8601::DATE)
                        .ok()
                        .map(|date| date.midnight().assume_utc().unix_timestamp())
                })
                .ok_or(
                    UnifiedConnectorServiceError::InvalidDataFormat {
                        field_name: field_name.into(),
                    }
                    .into(),
                )
        })
        .transpose()
}

fn build_dispute_evidence_document(
    evidence_type: payments_grpc::EvidenceType,
    file_content: Option<&Vec<u8>>,
    file_mime_type: Option<&String>,
    provider_file_id: Option<&String>,
    text_content: Option<&String>,
) -> Option<payments_grpc::EvidenceDocument> {
    (file_content.is_some()
        || file_mime_type.is_some()
        || provider_file_id.is_some()
        || text_content.is_some())
    .then(|| payments_grpc::EvidenceDocument {
        evidence_type: evidence_type.into(),
        file_content: file_content.cloned(),
        file_mime_type: file_mime_type.cloned(),
        provider_file_id: provider_file_id.cloned(),
        text_content: text_content.cloned(),
    })
}

impl transformers::ForeignTryFrom<(&crate::types::AcceptDisputeRouterData, Option<String>)>
    for payments_grpc::DisputeServiceAcceptRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        (router_data, connector_transaction_id): (
            &crate::types::AcceptDisputeRouterData,
            Option<String>,
        ),
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            merchant_dispute_id: Some(router_data.request.dispute_id.clone()),
            // UCS Accept does not use the transaction ID; proto3 default when absent.
            connector_transaction_id: connector_transaction_id.unwrap_or_default(),
            connector_dispute_id: router_data.request.connector_dispute_id.clone(),
        })
    }
}

impl transformers::ForeignTryFrom<(&crate::types::DefendDisputeRouterData, Option<String>)>
    for payments_grpc::DisputeServiceDefendRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        (router_data, connector_transaction_id): (
            &crate::types::DefendDisputeRouterData,
            Option<String>,
        ),
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            merchant_dispute_id: Some(router_data.request.dispute_id.clone()),
            // UCS Defend does not use the transaction ID; proto3 default when absent.
            connector_transaction_id: connector_transaction_id.unwrap_or_default(),
            connector_dispute_id: router_data.request.connector_dispute_id.clone(),
            // DefendDisputeRequestData carries no reason code.
            reason_code: None,
        })
    }
}

impl transformers::ForeignTryFrom<(&crate::types::SubmitEvidenceRouterData, Option<String>)>
    for payments_grpc::DisputeServiceSubmitEvidenceRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;

    fn foreign_try_from(
        (router_data, connector_transaction_id): (
            &crate::types::SubmitEvidenceRouterData,
            Option<String>,
        ),
    ) -> Result<Self, Self::Error> {
        let request = &router_data.request;
        let evidence_documents = [
            build_dispute_evidence_document(
                payments_grpc::EvidenceType::CancellationPolicy,
                request.cancellation_policy.as_ref(),
                request.cancellation_policy_file_type.as_ref(),
                request.cancellation_policy_provider_file_id.as_ref(),
                None,
            ),
            build_dispute_evidence_document(
                payments_grpc::EvidenceType::CustomerCommunication,
                request.customer_communication.as_ref(),
                request.customer_communication_file_type.as_ref(),
                request.customer_communication_provider_file_id.as_ref(),
                None,
            ),
            build_dispute_evidence_document(
                payments_grpc::EvidenceType::CustomerSignature,
                request.customer_signature.as_ref(),
                request.customer_signature_file_type.as_ref(),
                request.customer_signature_provider_file_id.as_ref(),
                None,
            ),
            build_dispute_evidence_document(
                payments_grpc::EvidenceType::Receipt,
                request.receipt.as_ref(),
                request.receipt_file_type.as_ref(),
                request.receipt_provider_file_id.as_ref(),
                None,
            ),
            build_dispute_evidence_document(
                payments_grpc::EvidenceType::RefundPolicy,
                request.refund_policy.as_ref(),
                request.refund_policy_file_type.as_ref(),
                request.refund_policy_provider_file_id.as_ref(),
                None,
            ),
            build_dispute_evidence_document(
                payments_grpc::EvidenceType::ServiceDocumentation,
                request.service_documentation.as_ref(),
                request.service_documentation_file_type.as_ref(),
                request.service_documentation_provider_file_id.as_ref(),
                None,
            ),
            build_dispute_evidence_document(
                payments_grpc::EvidenceType::ShippingDocumentation,
                request.shipping_documentation.as_ref(),
                request.shipping_documentation_file_type.as_ref(),
                request.shipping_documentation_provider_file_id.as_ref(),
                None,
            ),
            build_dispute_evidence_document(
                payments_grpc::EvidenceType::InvoiceShowingDistinctTransactions,
                request.invoice_showing_distinct_transactions.as_ref(),
                request
                    .invoice_showing_distinct_transactions_file_type
                    .as_ref(),
                request
                    .invoice_showing_distinct_transactions_provider_file_id
                    .as_ref(),
                None,
            ),
            build_dispute_evidence_document(
                payments_grpc::EvidenceType::RecurringTransactionAgreement,
                request.recurring_transaction_agreement.as_ref(),
                request.recurring_transaction_agreement_file_type.as_ref(),
                request
                    .recurring_transaction_agreement_provider_file_id
                    .as_ref(),
                None,
            ),
            build_dispute_evidence_document(
                payments_grpc::EvidenceType::UncategorizedFile,
                request.uncategorized_file.as_ref(),
                request.uncategorized_file_type.as_ref(),
                request.uncategorized_file_provider_file_id.as_ref(),
                request.uncategorized_text.as_ref(),
            ),
        ]
        .into_iter()
        .flatten()
        .collect();

        Ok(Self {
            merchant_dispute_id: Some(request.dispute_id.clone()),
            // proto field is optional and unused by UCS SubmitEvidenceData.
            connector_transaction_id,
            connector_dispute_id: request.connector_dispute_id.clone(),
            service_date: parse_dispute_evidence_date(
                request.service_date.as_ref(),
                "service_date",
            )?,
            shipping_date: parse_dispute_evidence_date(
                request.shipping_date.as_ref(),
                "shipping_date",
            )?,
            evidence_documents,
            access_activity_log: request.access_activity_log.clone(),
            billing_address: request.billing_address.as_ref().map(|address| {
                payments_grpc::Address {
                    line1: Some(Secret::new(address.clone())),
                    ..Default::default()
                }
            }),
            cancellation_policy_disclosure: request.cancellation_policy_disclosure.clone(),
            cancellation_rebuttal: request.cancellation_rebuttal.clone(),
            customer_email_address: request
                .customer_email_address
                .as_ref()
                .map(|email| Secret::new(email.peek().to_owned())),
            customer_name: request
                .customer_name
                .as_ref()
                .map(|name| Secret::new(name.clone())),
            customer_purchase_ip: request
                .customer_purchase_ip
                .as_ref()
                .map(|ip| Secret::new(ip.clone())),
            product_description: request.product_description.clone(),
            refund_policy_disclosure: request.refund_policy_disclosure.clone(),
            refund_refusal_explanation: request.refund_refusal_explanation.clone(),
            shipping_address: request.shipping_address.as_ref().map(|address| {
                payments_grpc::Address {
                    line1: Some(Secret::new(address.clone())),
                    ..Default::default()
                }
            }),
            shipping_carrier: request.shipping_carrier.clone(),
            shipping_tracking_number: request.shipping_tracking_number.clone(),
        })
    }
}

impl transformers::ForeignTryFrom<&PaymentsSurchargeRefundInitData>
    for payments_grpc::SurchargeServiceSurchargeRefundInitRequest
{
    type Error = error_stack::Report<UnifiedConnectorServiceError>;
    fn foreign_try_from(data: &PaymentsSurchargeRefundInitData) -> Result<Self, Self::Error> {
        Ok(Self {
            merchant_surcharge_refund_id: Some(data.refund_id.clone()),
            connector_surcharge_id: data.original_surcharge_id.clone(),
            amount: Some(payments_grpc::Money {
                minor_amount: data.order_amount.get_amount_as_i64(),
                currency:
                    <payments_grpc::Currency as transformers::ForeignTryFrom<_>>::foreign_try_from(
                        data.currency,
                    )?
                    .into(),
            }),
        })
    }
}

impl ForeignFrom<&PaymentsSurchargeRefundCompleteData>
    for payments_grpc::SurchargeServiceSurchargeRefundCompleteRequest
{
    fn foreign_from(data: &PaymentsSurchargeRefundCompleteData) -> Self {
        Self {
            merchant_surcharge_refund_id: Some(data.refund_id.clone()),
            connector_surcharge_refund_id: data.connector_surcharge_refund_id.clone(),
        }
    }
}

impl
    transformers::ForeignTryFrom<(
        &payments_grpc::SurchargeServiceSurchargeRefundInitResponse,
        &str,
        common_enums::Currency,
    )> for SurchargeRefundInitResponseData
{
    type Error = &'static str;
    fn foreign_try_from(
        (response, reference, payment_currency): (
            &payments_grpc::SurchargeServiceSurchargeRefundInitResponse,
            &str,
            common_enums::Currency,
        ),
    ) -> Result<Self, Self::Error> {
        if response.error.is_some() || !(200..300).contains(&response.status_code) {
            return Err("Surcharge Init returned a connector error");
        }
        if response.merchant_surcharge_refund_id.as_deref() != Some(reference) {
            return Err("Surcharge Init reference mismatch");
        }
        if response
            .connector_surcharge_refund_id
            .as_ref()
            .is_none_or(|id| id.trim().is_empty())
        {
            return Err("Surcharge Init is missing the new refund ID");
        }
        let currency: i32 =
            <payments_grpc::Currency as transformers::ForeignTryFrom<_>>::foreign_try_from(
                payment_currency,
            )
            .map_err(|_| "Unknown currency")?
            .into();
        let fee = response
            .refund_amount
            .as_ref()
            .ok_or("Surcharge Init is missing refund_amount")?;
        for money in [
            Some(fee),
            response.original_transaction_fee.as_ref(),
            response.previously_refunded_transaction_fees.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            if money.currency != currency || money.minor_amount < 0 {
                return Err("Invalid surcharge fee or currency");
            }
        }
        Ok(Self {
            refund_surcharge_amount: MinorUnit::new(fee.minor_amount),
            original_transaction_fee: response
                .original_transaction_fee
                .as_ref()
                .map(|m| MinorUnit::new(m.minor_amount)),
            previously_refunded_transaction_fees: response
                .previously_refunded_transaction_fees
                .as_ref()
                .map(|m| MinorUnit::new(m.minor_amount)),
        })
    }
}

impl
    transformers::ForeignTryFrom<(
        &payments_grpc::SurchargeServiceSurchargeRefundCompleteResponse,
        &str,
        &str,
    )> for SurchargeRefundCompleteResponseData
{
    type Error = &'static str;
    fn foreign_try_from(
        (response, reference, refund_id): (
            &payments_grpc::SurchargeServiceSurchargeRefundCompleteResponse,
            &str,
            &str,
        ),
    ) -> Result<Self, Self::Error> {
        if response.error.is_some() || !(200..300).contains(&response.status_code) {
            return Err("Surcharge Complete returned a connector error");
        }
        if reference.is_empty()
            || response.merchant_surcharge_refund_id.as_deref() != Some(reference)
        {
            return Err("Surcharge Complete reference mismatch");
        }
        if refund_id.trim().is_empty()
            || response.connector_surcharge_refund_id.as_deref() != Some(refund_id)
        {
            return Err("Surcharge Complete refund ID mismatch");
        }
        Ok(Self)
    }
}

#[cfg(test)]
mod tests;

#[cfg(feature = "payouts")]
impl ForeignFrom<&api_models::payouts::TesBankTransfer> for payments_grpc::TesBankTransferPayout {
    fn foreign_from(item: &api_models::payouts::TesBankTransfer) -> Self {
        Self {
            bank_account_number: Some(item.bank_account_number.clone()),
            bank_code: item.bank_code.clone(),
            bank_account_type: item
                .bank_account_type
                .as_ref()
                .map(|bank_type| i32::from(payments_grpc::BankType::foreign_from(bank_type))),
            account_holder_name: item.account_holder_name.clone(),
            tax_id: item.tax_id.clone(),
        }
    }
}
