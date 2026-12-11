use common_enums::{enums, Currency};
use common_utils::{
    ext_traits::OptionExt as _,
    pii::Email,
    types::{MinorUnit, MinorUnitInConnectorDecimals},
};
use error_stack::ResultExt;
use hyperswitch_domain_models::types::{PayoutsResponseData, PayoutsRouterData};
use hyperswitch_interfaces::errors;
use hyperswitch_masking::{PeekInterface, Secret};
use serde::{Deserialize, Serialize};

use super::{ErrorDetails, StripeCurrencyDecimals};
use crate::{
    types::{PayoutIndividualDetailsExt as _, PayoutsResponseRouterData},
    utils::{convert_amount, CustomerDetails as _, PayoutsData as _, RouterData},
};
type Error = error_stack::Report<errors::ConnectorError>;

/// Converts payout amounts between core and Stripe, which takes whole units only for HUF and TWD
const STRIPE_PAYOUT_AMOUNT_CONVERTOR: MinorUnitInConnectorDecimals<StripeCurrencyDecimals> =
    MinorUnitInConnectorDecimals::new(StripeCurrencyDecimals::Payouts);

fn payout_amount_to_stripe(amount: i64, currency: Currency) -> Result<i64, Error> {
    convert_amount(
        &STRIPE_PAYOUT_AMOUNT_CONVERTOR,
        MinorUnit::new(amount),
        currency,
    )
    .map(MinorUnit::get_amount_as_i64)
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StripeConnectPayoutStatus {
    Canceled,
    Failed,
    InTransit,
    Paid,
    Pending,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct StripeConnectErrorResponse {
    pub error: ErrorDetails,
}

// Payouts
#[derive(Clone, Debug, Serialize)]
pub struct StripeConnectPayoutCreateRequest {
    amount: i64,
    currency: Currency,
    destination: String,
    transfer_group: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StripeConnectPayoutCreateResponse {
    id: String,
    description: Option<String>,
    source_transaction: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TransferReversals {
    object: String,
    has_more: bool,
    total_count: i32,
    url: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct StripeConnectPayoutFulfillRequest {
    amount: i64,
    currency: Currency,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StripeConnectPayoutFulfillResponse {
    id: String,
    currency: String,
    description: Option<String>,
    failure_balance_transaction: Option<String>,
    failure_code: Option<String>,
    failure_message: Option<String>,
    original_payout: Option<String>,
    reversed_by: Option<String>,
    statement_descriptor: Option<String>,
    status: StripeConnectPayoutStatus,
}

#[derive(Clone, Debug, Serialize)]
pub struct StripeConnectReversalRequest {
    amount: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StripeConnectReversalResponse {
    id: String,
    source_refund: Option<String>,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum PayoutAccountType {
    Custom,
    Express,
    Standard,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum PayoutBusinessType {
    Company,
    Individual,
}

impl TryFrom<&str> for PayoutAccountType {
    type Error = Error;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            "custom" => Ok(Self::Custom),
            "express" => Ok(Self::Express),
            "standard" => Ok(Self::Standard),
            _ => Err(error_stack::report!(
                errors::ConnectorError::InvalidDataFormat {
                    field_name: "vendor_details.account_type".into(),
                }
            )),
        }
    }
}

impl TryFrom<&str> for PayoutBusinessType {
    type Error = Error;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            "company" => Ok(Self::Company),
            "individual" => Ok(Self::Individual),
            _ => Err(error_stack::report!(
                errors::ConnectorError::InvalidDataFormat {
                    field_name: "business_type".into(),
                }
            )),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct StripeConnectRecipientCreateRequest {
    #[serde(rename = "type")]
    account_type: PayoutAccountType,
    country: Option<enums::CountryAlpha2>,
    email: Option<Email>,
    #[serde(rename = "capabilities[card_payments][requested]")]
    capabilities_card_payments: Option<bool>,
    #[serde(rename = "capabilities[transfers][requested]")]
    capabilities_transfers: Option<bool>,
    #[serde(rename = "tos_acceptance[date]")]
    tos_acceptance_date: Option<i64>,
    #[serde(rename = "tos_acceptance[ip]")]
    tos_acceptance_ip: Option<Secret<String>>,
    business_type: PayoutBusinessType,
    #[serde(rename = "business_profile[mcc]")]
    business_profile_mcc: Option<i32>,
    #[serde(rename = "business_profile[url]")]
    business_profile_url: Option<String>,
    #[serde(rename = "business_profile[name]")]
    business_profile_name: Option<Secret<String>>,
    #[serde(rename = "company[name]")]
    company_name: Option<Secret<String>>,
    #[serde(rename = "company[address][line1]")]
    company_address_line1: Option<Secret<String>>,
    #[serde(rename = "company[address][line2]")]
    company_address_line2: Option<Secret<String>>,
    #[serde(rename = "company[address][postal_code]")]
    company_address_postal_code: Option<Secret<String>>,
    #[serde(rename = "company[address][city]")]
    company_address_city: Option<Secret<String>>,
    #[serde(rename = "company[address][state]")]
    company_address_state: Option<Secret<String>>,
    #[serde(rename = "company[phone]")]
    company_phone: Option<Secret<String>>,
    #[serde(rename = "company[tax_id]")]
    company_tax_id: Option<Secret<String>>,
    #[serde(rename = "company[owners_provided]")]
    company_owners_provided: Option<bool>,
    #[serde(rename = "individual[first_name]")]
    individual_first_name: Option<Secret<String>>,
    #[serde(rename = "individual[last_name]")]
    individual_last_name: Option<Secret<String>>,
    #[serde(rename = "individual[dob][day]")]
    individual_dob_day: Option<Secret<String>>,
    #[serde(rename = "individual[dob][month]")]
    individual_dob_month: Option<Secret<String>>,
    #[serde(rename = "individual[dob][year]")]
    individual_dob_year: Option<Secret<String>>,
    #[serde(rename = "individual[address][line1]")]
    individual_address_line1: Option<Secret<String>>,
    #[serde(rename = "individual[address][line2]")]
    individual_address_line2: Option<Secret<String>>,
    #[serde(rename = "individual[address][postal_code]")]
    individual_address_postal_code: Option<Secret<String>>,
    #[serde(rename = "individual[address][city]")]
    individual_address_city: Option<String>,
    #[serde(rename = "individual[address][state]")]
    individual_address_state: Option<Secret<String>>,
    #[serde(rename = "individual[email]")]
    individual_email: Option<Email>,
    #[serde(rename = "individual[phone]")]
    individual_phone: Option<Secret<String>>,
    #[serde(rename = "individual[id_number]")]
    individual_id_number: Option<Secret<String>>,
    #[serde(rename = "individual[ssn_last_4]")]
    individual_ssn_last_4: Option<Secret<String>>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct StripeConnectRecipientCreateResponse {
    id: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub enum StripeConnectRecipientAccountCreateRequest {
    Bank(RecipientBankAccountRequest),
    Card(RecipientCardAccountRequest),
    Token(RecipientTokenRequest),
}

#[derive(Clone, Debug, Serialize)]
pub struct RecipientTokenRequest {
    external_account: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct RecipientCardAccountRequest {
    #[serde(rename = "external_account[object]")]
    external_account_object: String,
    #[serde(rename = "external_account[number]")]
    external_account_number: Secret<String>,
    #[serde(rename = "external_account[exp_month]")]
    external_account_exp_month: Secret<String>,
    #[serde(rename = "external_account[exp_year]")]
    external_account_exp_year: Secret<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct RecipientBankAccountRequest {
    #[serde(rename = "external_account[object]")]
    external_account_object: String,
    #[serde(rename = "external_account[country]")]
    external_account_country: enums::CountryAlpha2,
    #[serde(rename = "external_account[currency]")]
    external_account_currency: Currency,
    #[serde(rename = "external_account[account_holder_name]")]
    external_account_account_holder_name: Secret<String>,
    #[serde(rename = "external_account[account_number]")]
    external_account_account_number: Secret<String>,
    #[serde(rename = "external_account[account_holder_type]")]
    external_account_account_holder_type: PayoutBusinessType,
    #[serde(rename = "external_account[routing_number]")]
    external_account_routing_number: Secret<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StripeConnectRecipientAccountCreateResponse {
    id: String,
}

// Payouts create/transfer request transform
impl<F> TryFrom<&PayoutsRouterData<F>> for StripeConnectPayoutCreateRequest {
    type Error = Error;
    fn try_from(item: &PayoutsRouterData<F>) -> Result<Self, Self::Error> {
        let request = item.request.to_owned();
        let connector_customer_id = item.get_connector_customer_id()?;
        Ok(Self {
            amount: payout_amount_to_stripe(request.amount, request.destination_currency)?,
            currency: request.destination_currency,
            destination: connector_customer_id,
            transfer_group: item.connector_request_reference_id.clone(),
        })
    }
}

// Payouts create response transform
impl<F> TryFrom<PayoutsResponseRouterData<F, StripeConnectPayoutCreateResponse>>
    for PayoutsRouterData<F>
{
    type Error = Error;
    fn try_from(
        item: PayoutsResponseRouterData<F, StripeConnectPayoutCreateResponse>,
    ) -> Result<Self, Self::Error> {
        let response: StripeConnectPayoutCreateResponse = item.response;

        Ok(Self {
            response: Ok(PayoutsResponseData {
                status: Some(enums::PayoutStatus::RequiresFulfillment),
                connector_payout_id: Some(response.id),
                payout_eligible: None,
                should_add_next_step_to_process_tracker: false,
                error_code: None,
                error_message: None,
                payout_connector_metadata: None,
                connector_eligibility_reference_id: None,
            }),
            ..item.data
        })
    }
}

// Payouts fulfill request transform
impl<F> TryFrom<&PayoutsRouterData<F>> for StripeConnectPayoutFulfillRequest {
    type Error = Error;
    fn try_from(item: &PayoutsRouterData<F>) -> Result<Self, Self::Error> {
        let request = item.request.to_owned();
        Ok(Self {
            amount: payout_amount_to_stripe(request.amount, request.destination_currency)?,
            currency: request.destination_currency,
        })
    }
}

// Payouts fulfill response transform
impl<F> TryFrom<PayoutsResponseRouterData<F, StripeConnectPayoutFulfillResponse>>
    for PayoutsRouterData<F>
{
    type Error = Error;
    fn try_from(
        item: PayoutsResponseRouterData<F, StripeConnectPayoutFulfillResponse>,
    ) -> Result<Self, Self::Error> {
        let response: StripeConnectPayoutFulfillResponse = item.response;

        Ok(Self {
            response: Ok(PayoutsResponseData {
                status: Some(enums::PayoutStatus::from(response.status)),
                connector_payout_id: Some(response.id),
                payout_eligible: None,
                should_add_next_step_to_process_tracker: false,
                error_code: None,
                error_message: None,
                payout_connector_metadata: None,
                connector_eligibility_reference_id: None,
            }),
            ..item.data
        })
    }
}

// Payouts reversal request transform
impl<F> TryFrom<&PayoutsRouterData<F>> for StripeConnectReversalRequest {
    type Error = Error;
    fn try_from(item: &PayoutsRouterData<F>) -> Result<Self, Self::Error> {
        Ok(Self {
            amount: payout_amount_to_stripe(
                item.request.amount,
                item.request.destination_currency,
            )?,
        })
    }
}

// Payouts reversal response transform
impl<F> TryFrom<PayoutsResponseRouterData<F, StripeConnectReversalResponse>>
    for PayoutsRouterData<F>
{
    type Error = Error;
    fn try_from(
        item: PayoutsResponseRouterData<F, StripeConnectReversalResponse>,
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            response: Ok(PayoutsResponseData {
                status: Some(enums::PayoutStatus::Cancelled),
                connector_payout_id: item.data.request.connector_payout_id.clone(),
                payout_eligible: None,
                should_add_next_step_to_process_tracker: false,
                error_code: None,
                error_message: None,
                payout_connector_metadata: None,
                connector_eligibility_reference_id: None,
            }),
            ..item.data
        })
    }
}

// Recipient creation request transform
impl<F> TryFrom<&PayoutsRouterData<F>> for StripeConnectRecipientCreateRequest {
    type Error = Error;
    fn try_from(item: &PayoutsRouterData<F>) -> Result<Self, Self::Error> {
        let request = item.request.to_owned();
        let customer_details = request.get_customer_details()?;
        let customer_email = customer_details.get_customer_email()?;
        let address = item.get_billing_address()?.clone();
        let payout_vendor_details = request.get_vendor_details()?;
        let (vendor_details, individual_details) = (
            payout_vendor_details.vendor_details,
            payout_vendor_details.individual_details,
        );
        let date_of_birth = individual_details
            .date_of_birth
            .as_ref()
            .map(|date| date.peek());
        Ok(Self {
            account_type: PayoutAccountType::try_from(vendor_details.account_type.as_str())?,
            country: address.country,
            email: Some(customer_email.clone()),
            capabilities_card_payments: vendor_details.capabilities_card_payments,
            capabilities_transfers: vendor_details.capabilities_transfers,
            tos_acceptance_date: individual_details.tos_acceptance_date,
            tos_acceptance_ip: individual_details.tos_acceptance_ip,
            business_type: PayoutBusinessType::try_from(vendor_details.business_type.as_str())?,
            business_profile_mcc: vendor_details.business_profile_mcc,
            business_profile_url: vendor_details.business_profile_url,
            business_profile_name: vendor_details.business_profile_name.clone(),
            company_name: vendor_details.business_profile_name,
            company_address_line1: vendor_details.company_address_line1,
            company_address_line2: vendor_details.company_address_line2,
            company_address_postal_code: vendor_details.company_address_postal_code,
            company_address_city: vendor_details.company_address_city,
            company_address_state: vendor_details.company_address_state,
            company_phone: vendor_details.company_phone,
            company_tax_id: vendor_details.company_tax_id,
            company_owners_provided: vendor_details.company_owners_provided,
            individual_first_name: address.first_name,
            individual_last_name: address.last_name,
            individual_dob_day: date_of_birth
                .map(|date| Secret::new(date.day().to_string()))
                .or(individual_details.individual_dob_day),
            individual_dob_month: date_of_birth
                .map(|date| Secret::new(u8::from(date.month()).to_string()))
                .or(individual_details.individual_dob_month),
            individual_dob_year: date_of_birth
                .map(|date| Secret::new(date.year().to_string()))
                .or(individual_details.individual_dob_year),
            individual_address_line1: address.line1,
            individual_address_line2: address.line2,
            individual_address_postal_code: address.zip,
            individual_address_city: address.city,
            individual_address_state: address.state,
            individual_email: Some(customer_email),
            individual_phone: customer_details.phone,
            individual_id_number: individual_details.individual_id_number,
            individual_ssn_last_4: individual_details.individual_ssn_last_4,
        })
    }
}

// Recipient creation response transform
impl<F> TryFrom<PayoutsResponseRouterData<F, StripeConnectRecipientCreateResponse>>
    for PayoutsRouterData<F>
{
    type Error = Error;
    fn try_from(
        item: PayoutsResponseRouterData<F, StripeConnectRecipientCreateResponse>,
    ) -> Result<Self, Self::Error> {
        let response: StripeConnectRecipientCreateResponse = item.response;
        Ok(Self {
            response: Ok(PayoutsResponseData {
                status: Some(enums::PayoutStatus::RequiresVendorAccountCreation),
                connector_payout_id: Some(response.id),
                payout_eligible: None,
                should_add_next_step_to_process_tracker: true,
                error_code: None,
                error_message: None,
                payout_connector_metadata: None,
                connector_eligibility_reference_id: None,
            }),
            ..item.data
        })
    }
}

// Recipient account's creation request
impl<F> TryFrom<&PayoutsRouterData<F>> for StripeConnectRecipientAccountCreateRequest {
    type Error = Error;
    fn try_from(item: &PayoutsRouterData<F>) -> Result<Self, Self::Error> {
        let request = item.request.to_owned();
        let payout_method_data = item.get_payout_method_data()?;
        let customer_details = request.get_customer_details()?;
        let customer_name = customer_details.get_customer_name()?;
        let payout_vendor_details = request.get_vendor_details()?;
        match payout_method_data {
            api_models::payouts::PayoutMethodData::Card(_) => {
                Ok(Self::Token(RecipientTokenRequest {
                    external_account: "tok_visa_debit".to_string(),
                }))
            }
            api_models::payouts::PayoutMethodData::BankTransfer(bank) => match bank {
                api_models::payouts::BankTransfer::Ach(bank_details) => {
                    Ok(Self::Bank(RecipientBankAccountRequest {
                        external_account_object: "bank_account".to_string(),
                        external_account_country: bank_details
                            .bank_country_code
                            .get_required_value("bank_country_code")
                            .change_context(errors::ConnectorError::MissingRequiredField {
                                field_name: "bank_country_code".into(),
                            })?,
                        external_account_currency: request.destination_currency.to_owned(),
                        external_account_account_holder_name: customer_name,
                        external_account_account_holder_type: PayoutBusinessType::try_from(
                            payout_vendor_details
                                .individual_details
                                .get_external_account_account_holder_type()?
                                .as_str(),
                        )?,
                        external_account_account_number: bank_details.bank_account_number,
                        external_account_routing_number: bank_details.bank_routing_number,
                    }))
                }
                api_models::payouts::BankTransfer::Bacs(_) => {
                    Err(errors::ConnectorError::NotSupported {
                        message: "BACS payouts are not supported".to_string(),
                        connector: "stripe".into(),
                    }
                    .into())
                }
                api_models::payouts::BankTransfer::Sepa(_) => {
                    Err(errors::ConnectorError::NotSupported {
                        message: "SEPA payouts are not supported".to_string(),
                        connector: "stripe".into(),
                    }
                    .into())
                }
                api_models::payouts::BankTransfer::Pix(_)
                | api_models::payouts::BankTransfer::PixKey(_)
                | api_models::payouts::BankTransfer::PixEmv(_) => {
                    Err(errors::ConnectorError::NotSupported {
                        message: "PIX payouts are not supported".to_string(),
                        connector: "stripe".into(),
                    }
                    .into())
                }
                api_models::payouts::BankTransfer::OpenBanking(..) => {
                    Err(errors::ConnectorError::NotSupported {
                        message: "OpenBanking payouts are not supported".to_string(),
                        connector: "stripe".into(),
                    }
                    .into())
                }
                api_models::payouts::BankTransfer::Trustly(_) => {
                    Err(errors::ConnectorError::NotSupported {
                        message: "Trustly payouts are not supported".to_string(),
                        connector: "stripe".into(),
                    }
                    .into())
                }
                api_models::payouts::BankTransfer::Payshap(_)
                | api_models::payouts::BankTransfer::PayshapProxy(_) => {
                    Err(errors::ConnectorError::NotSupported {
                        message: "PayShap payouts are not supported".to_string(),
                        connector: "stripe".into(),
                    }
                    .into())
                }
                api_models::payouts::BankTransfer::Ted(_) => {
                    Err(errors::ConnectorError::NotSupported {
                        message: "TED payouts are not supported".to_string(),
                        connector: std::borrow::Cow::Borrowed("stripe"),
                    }
                    .into())
                }
            },
            api_models::payouts::PayoutMethodData::Wallet(_) => {
                Err(errors::ConnectorError::NotSupported {
                    message: "Payouts via wallets are not supported".to_string(),
                    connector: "stripe".into(),
                }
                .into())
            }
            api_models::payouts::PayoutMethodData::BankRedirect(_) => {
                Err(errors::ConnectorError::NotSupported {
                    message: "Payouts via BankRedirect are not supported".to_string(),
                    connector: "stripe".into(),
                }
                .into())
            }
            api_models::payouts::PayoutMethodData::Passthrough(_) => {
                Err(errors::ConnectorError::NotSupported {
                    message: "Payouts via Passthrough are not supported".to_string(),
                    connector: "stripe".into(),
                }
                .into())
            }
            api_models::payouts::PayoutMethodData::GiftCard(_) => {
                Err(errors::ConnectorError::NotSupported {
                    message: "Payouts via GiftCard are not supported".to_string(),
                    connector: "stripe".into(),
                }
                .into())
            }
            api_models::payouts::PayoutMethodData::Bank(_) => {
                Err(errors::ConnectorError::GenericError {
                    error_message: "Payout method 'Bank' should have been normalized to 'BankTransfer'. This is an unexpected state.".to_string(),
                    error_object: serde_json::Value::Null,
                }
                .into())
            }
        }
    }
}

// Recipient account's creation response
impl<F> TryFrom<PayoutsResponseRouterData<F, StripeConnectRecipientAccountCreateResponse>>
    for PayoutsRouterData<F>
{
    type Error = Error;
    fn try_from(
        item: PayoutsResponseRouterData<F, StripeConnectRecipientAccountCreateResponse>,
    ) -> Result<Self, Self::Error> {
        Ok(Self {
            response: Ok(PayoutsResponseData {
                status: Some(enums::PayoutStatus::RequiresCreation),
                connector_payout_id: item.data.request.connector_payout_id.clone(),
                payout_eligible: None,
                should_add_next_step_to_process_tracker: false,
                error_code: None,
                error_message: None,
                payout_connector_metadata: None,
                connector_eligibility_reference_id: None,
            }),
            ..item.data
        })
    }
}

impl From<StripeConnectPayoutStatus> for enums::PayoutStatus {
    fn from(stripe_connect_status: StripeConnectPayoutStatus) -> Self {
        match stripe_connect_status {
            StripeConnectPayoutStatus::Paid => Self::Success,
            StripeConnectPayoutStatus::Failed => Self::Failed,
            StripeConnectPayoutStatus::Canceled => Self::Cancelled,
            StripeConnectPayoutStatus::Pending | StripeConnectPayoutStatus::InTransit => {
                Self::Pending
            }
        }
    }
}
