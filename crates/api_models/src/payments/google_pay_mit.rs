use common_types::payments::{
    GooglePayDeferredDetails, GooglePayMitDetails, GooglePayRecurrenceItem,
    GooglePayRecurringDetails,
};
use common_utils::{
    errors::{CustomResult, ParsingError},
    types::{AmountConvertor, MinorUnit, StringMajorUnit, StringMajorUnitForConnector, Url},
};
use smithy::SmithyModel;
use time::PrimitiveDateTime;
use utoipa::ToSchema;

use crate::enums as api_enums;

/// The recurring charges shown in Google Pay. When present, pass it to Google Pay as `recurringTransactionInfo` instead of `transactionInfo`.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct GpayRecurringTransactionInfo {
    /// The country code
    #[schema(value_type = CountryAlpha2, example = "US")]
    #[smithy(value_type = "CountryAlpha2")]
    pub country_code: api_enums::CountryAlpha2,
    /// The currency code
    #[schema(value_type = Currency, example = "USD")]
    #[smithy(value_type = "Currency")]
    pub currency_code: api_enums::Currency,
    /// The total due today, in major units, for example `38.02`.
    #[schema(value_type = String, example = "38.02")]
    #[smithy(value_type = "String")]
    pub immediate_total_price: StringMajorUnit,
    /// The recurring charges
    #[smithy(value_type = "Vec<GpayRecurrenceItem>")]
    pub recurrence_items: Vec<GpayRecurrenceItem>,
    /// The billing and cancellation terms shown to the customer
    #[serde(skip_serializing_if = "Option::is_none")]
    #[smithy(value_type = "Option<String>")]
    pub billing_agreement: Option<String>,
    /// The page where the customer manages or cancels these charges
    #[schema(value_type = Option<String>, example = "https://example.com/account/billing")]
    #[serde(skip_serializing_if = "Option::is_none")]
    #[smithy(value_type = "Option<String>")]
    pub management_url: Option<Url>,
}

/// One recurring charge shown in Google Pay.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct GpayRecurrenceItem {
    /// What the customer is paying for
    #[schema(example = "Monthly subscription")]
    #[smithy(value_type = "String")]
    pub label: String,
    /// The amount of each charge, in major units. Absent when it is not known yet.
    #[schema(value_type = Option<String>, example = "38.02")]
    #[serde(skip_serializing_if = "Option::is_none")]
    #[smithy(value_type = "Option<String>")]
    pub price: Option<StringMajorUnit>,
    /// The price status: `FINAL`, `ESTIMATED` or `NOT_CURRENTLY_KNOWN`
    #[schema(example = "FINAL")]
    #[smithy(value_type = "String")]
    pub price_status: String,
    /// The calendar unit of the billing interval: `YEAR`, `MONTH`, `WEEK` or `DAY`
    #[schema(example = "MONTH")]
    #[smithy(value_type = "String")]
    pub recurrence_period: String,
    /// The number of `recurrence_period` units between two charges
    #[schema(example = 1)]
    #[smithy(value_type = "i32")]
    pub recurrence_period_count: u16,
    /// The date of the first charge, as an ISO 8601 date-time
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "common_utils::custom_serde::iso8601::option"
    )]
    #[smithy(value_type = "Option<String>")]
    pub billing_initial_date_time: Option<PrimitiveDateTime>,
    /// The date of the last charge, as an ISO 8601 date-time. Absent when the charges continue until the customer cancels.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "common_utils::custom_serde::iso8601::option"
    )]
    #[smithy(value_type = "Option<String>")]
    pub billing_final_date_time: Option<PrimitiveDateTime>,
}

/// The later charge shown in Google Pay. When present, pass it to Google Pay as `deferredTransactionInfo` instead of `transactionInfo`.
#[derive(
    Debug, Clone, Eq, PartialEq, serde::Serialize, serde::Deserialize, ToSchema, SmithyModel,
)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct GpayDeferredTransactionInfo {
    /// The country code
    #[schema(value_type = CountryAlpha2, example = "US")]
    #[smithy(value_type = "CountryAlpha2")]
    pub country_code: api_enums::CountryAlpha2,
    /// The currency code
    #[schema(value_type = Currency, example = "USD")]
    #[smithy(value_type = "Currency")]
    pub currency_code: api_enums::Currency,
    /// The total due today, in major units, for example `38.02`.
    #[schema(value_type = String, example = "0.00")]
    #[smithy(value_type = "String")]
    pub immediate_total_price: StringMajorUnit,
    /// What the customer is paying for
    #[schema(example = "Hotel reservation")]
    #[smithy(value_type = "String")]
    pub label: String,
    /// The amount of the later charge, in major units. Absent when it is not known yet.
    #[schema(value_type = Option<String>, example = "38.02")]
    #[serde(skip_serializing_if = "Option::is_none")]
    #[smithy(value_type = "Option<String>")]
    pub price: Option<StringMajorUnit>,
    /// The price status: `FINAL`, `ESTIMATED` or `NOT_CURRENTLY_KNOWN`
    #[schema(example = "FINAL")]
    #[smithy(value_type = "String")]
    pub price_status: String,
    /// The date of the later charge, as an ISO 8601 date-time
    #[serde(with = "common_utils::custom_serde::iso8601")]
    #[smithy(value_type = "String")]
    pub billing_date_time: PrimitiveDateTime,
    /// The billing and cancellation terms shown to the customer
    #[serde(skip_serializing_if = "Option::is_none")]
    #[smithy(value_type = "Option<String>")]
    pub billing_agreement: Option<String>,
    /// The page where the customer manages or cancels this charge
    #[schema(value_type = Option<String>, example = "https://example.com/account/billing")]
    #[serde(skip_serializing_if = "Option::is_none")]
    #[smithy(value_type = "Option<String>")]
    pub management_url: Option<Url>,
}

/// The Google Pay transaction object for merchant-initiated charges. Google Pay accepts only one of them in a request.
#[derive(Debug, Clone, Eq, PartialEq)]
pub enum GpayMitTransactionInfo {
    Recurring(GpayRecurringTransactionInfo),
    Deferred(GpayDeferredTransactionInfo),
}

impl GpayMitTransactionInfo {
    /// `default_country_code` is used when the merchant doesn't send a country.
    pub fn try_new(
        details: GooglePayMitDetails,
        default_country_code: api_enums::CountryAlpha2,
        currency_code: api_enums::Currency,
    ) -> CustomResult<Self, ParsingError> {
        match details {
            GooglePayMitDetails::Recurring(details) => {
                GpayRecurringTransactionInfo::try_new(details, default_country_code, currency_code)
                    .map(Self::Recurring)
            }
            GooglePayMitDetails::Deferred(details) => {
                GpayDeferredTransactionInfo::try_new(details, default_country_code, currency_code)
                    .map(Self::Deferred)
            }
        }
    }
}

impl GpayRecurringTransactionInfo {
    fn try_new(
        details: GooglePayRecurringDetails,
        default_country_code: api_enums::CountryAlpha2,
        currency_code: api_enums::Currency,
    ) -> CustomResult<Self, ParsingError> {
        let GooglePayRecurringDetails {
            country_code,
            immediate_total_price,
            recurrence_items,
            billing_agreement,
            management_url,
        } = details;

        Ok(Self {
            country_code: country_code.unwrap_or(default_country_code),
            currency_code,
            immediate_total_price: to_major_unit(immediate_total_price, currency_code)?,
            recurrence_items: recurrence_items
                .into_iter()
                .map(|item| GpayRecurrenceItem::try_new(item, currency_code))
                .collect::<Result<Vec<_>, _>>()?,
            billing_agreement,
            management_url,
        })
    }
}

impl GpayRecurrenceItem {
    fn try_new(
        item: GooglePayRecurrenceItem,
        currency_code: api_enums::Currency,
    ) -> CustomResult<Self, ParsingError> {
        let GooglePayRecurrenceItem {
            label,
            price,
            price_status,
            recurrence_period,
            recurrence_period_count,
            billing_initial_date_time,
            billing_final_date_time,
        } = item;

        Ok(Self {
            label,
            price: price
                .map(|price| to_major_unit(price, currency_code))
                .transpose()?,
            price_status: price_status.to_string(),
            recurrence_period: recurrence_period.to_string(),
            recurrence_period_count,
            billing_initial_date_time,
            billing_final_date_time,
        })
    }
}

impl GpayDeferredTransactionInfo {
    fn try_new(
        details: GooglePayDeferredDetails,
        default_country_code: api_enums::CountryAlpha2,
        currency_code: api_enums::Currency,
    ) -> CustomResult<Self, ParsingError> {
        let GooglePayDeferredDetails {
            country_code,
            immediate_total_price,
            label,
            price,
            price_status,
            billing_date_time,
            billing_agreement,
            management_url,
        } = details;

        Ok(Self {
            country_code: country_code.unwrap_or(default_country_code),
            currency_code,
            immediate_total_price: to_major_unit(immediate_total_price, currency_code)?,
            label,
            price: price
                .map(|price| to_major_unit(price, currency_code))
                .transpose()?,
            price_status: price_status.to_string(),
            billing_date_time,
            billing_agreement,
            management_url,
        })
    }
}

fn to_major_unit(
    amount: MinorUnit,
    currency: api_enums::Currency,
) -> CustomResult<StringMajorUnit, ParsingError> {
    StringMajorUnitForConnector.convert(amount, currency)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use serde_json::{json, Value};

    use super::*;

    fn transaction_info(details: Value, currency: api_enums::Currency) -> Value {
        let details = serde_json::from_value(details).unwrap();
        match GpayMitTransactionInfo::try_new(details, api_enums::CountryAlpha2::US, currency)
            .unwrap()
        {
            GpayMitTransactionInfo::Recurring(info) => json!({ "recurring": info }),
            GpayMitTransactionInfo::Deferred(info) => json!({ "deferred": info }),
        }
    }

    #[test]
    fn recurring_details_use_google_pay_values() {
        let details = json!({
            "recurring": {
                "immediate_total_price": 2550,
                "recurrence_items": [
                    {
                        "label": "Monthly subscription",
                        "price": 12500,
                        "price_status": "estimated",
                        "recurrence_period": "month",
                        "recurrence_period_count": 1,
                        "billing_final_date_time": "2027-12-10T00:00:00.000Z"
                    },
                    {
                        "label": "Usage-based subscription",
                        "price_status": "not_currently_known",
                        "recurrence_period": "week",
                        "recurrence_period_count": 2,
                        "billing_initial_date_time": "2028-01-10T00:00:00.000Z"
                    }
                ],
                "billing_agreement": "Billed monthly until you cancel.",
                "management_url": "https://example.com/account/billing"
            }
        });

        assert_eq!(
            transaction_info(details, api_enums::Currency::USD),
            json!({
                "recurring": {
                    "country_code": "US",
                    "currency_code": "USD",
                    "immediate_total_price": "25.50",
                    "recurrence_items": [
                        {
                            "label": "Monthly subscription",
                            "price": "125.00",
                            "price_status": "ESTIMATED",
                            "recurrence_period": "MONTH",
                            "recurrence_period_count": 1,
                            "billing_final_date_time": "2027-12-10T00:00:00.000Z"
                        },
                        {
                            "label": "Usage-based subscription",
                            "price_status": "NOT_CURRENTLY_KNOWN",
                            "recurrence_period": "WEEK",
                            "recurrence_period_count": 2,
                            "billing_initial_date_time": "2028-01-10T00:00:00.000Z"
                        }
                    ],
                    "billing_agreement": "Billed monthly until you cancel.",
                    "management_url": "https://example.com/account/billing"
                }
            })
        );
    }

    #[test]
    fn deferred_details_use_google_pay_values() {
        let details = json!({
            "deferred": {
                "country_code": "CA",
                "immediate_total_price": 0,
                "label": "Hotel reservation",
                "price": 2000,
                "price_status": "final",
                "billing_date_time": "2027-01-10T00:00:00.000Z"
            }
        });

        assert_eq!(
            transaction_info(details.clone(), api_enums::Currency::USD),
            json!({
                "deferred": {
                    "country_code": "CA",
                    "currency_code": "USD",
                    "immediate_total_price": "0.00",
                    "label": "Hotel reservation",
                    "price": "20.00",
                    "price_status": "FINAL",
                    "billing_date_time": "2027-01-10T00:00:00.000Z"
                }
            })
        );
        assert_eq!(
            transaction_info(details, api_enums::Currency::JPY).pointer("/deferred/price"),
            Some(&json!("2000"))
        );
    }
}
