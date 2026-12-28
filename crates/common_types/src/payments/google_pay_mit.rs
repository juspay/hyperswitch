//! Details of the future merchant-initiated charges that Google Pay shows on its payment sheet

use common_enums::enums;
use common_utils::{
    date_time,
    errors::{CustomResult, ValidationError},
    fp_utils::when,
    types::{MinorUnit, Url},
};
use serde::{Deserialize, Serialize};
use smithy::SmithyModel;
use time::PrimitiveDateTime;
use utoipa::ToSchema;

const MAX_LABEL_LENGTH: usize = 100;
const MAX_BILLING_AGREEMENT_LENGTH: usize = 300;

/// The future charges that the customer agrees to when they save Google Pay. Google Pay shows them on its payment sheet instead of a single total.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema, SmithyModel)]
#[serde(rename_all = "snake_case")]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub enum GooglePayMitDetails {
    /// Charges that repeat on a fixed schedule, such as a subscription
    #[schema(title = "Recurring")]
    #[smithy(value_type = "GooglePayRecurringDetails")]
    Recurring(GooglePayRecurringDetails),
    /// One charge on a known later date, such as a reservation that is billed on arrival
    #[schema(title = "Deferred")]
    #[smithy(value_type = "GooglePayDeferredDetails")]
    Deferred(GooglePayDeferredDetails),
}

/// Charges that repeat on a fixed schedule, shown on the Google Pay sheet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct GooglePayRecurringDetails {
    /// The country of the bank that acquires your payments. Defaults to the country of the billing address.
    #[schema(value_type = Option<CountryAlpha2>, example = "US")]
    #[serde(skip_serializing_if = "Option::is_none")]
    #[smithy(value_type = "Option<CountryAlpha2>")]
    pub country_code: Option<enums::CountryAlpha2>,
    /// The total that the customer owes today, in the smallest currency unit (for example, cents for USD). It is only displayed: it can differ from the payment `amount`, for example when a zero-amount mandate setup is followed by a charge on the same day. Send `0` only when nothing is charged today.
    #[schema(value_type = i64, example = 2500)]
    #[smithy(value_type = "i64")]
    pub immediate_total_price: MinorUnit,
    /// The recurring charges. At least one is required. Send more than one only for billing phases that follow each other, for example a lower price for the first year.
    #[smithy(value_type = "Vec<GooglePayRecurrenceItem>")]
    pub recurrence_items: Vec<GooglePayRecurrenceItem>,
    /// The billing and cancellation terms shown to the customer
    #[schema(max_length = 300, example = "Billed monthly until you cancel.")]
    #[serde(skip_serializing_if = "Option::is_none")]
    #[smithy(value_type = "Option<String>")]
    pub billing_agreement: Option<String>,
    /// The page where the customer manages or cancels these charges. It must be an `https` URL without a trailing slash, query parameters or a fragment.
    #[schema(value_type = Option<String>, example = "https://example.com/account/billing")]
    #[serde(skip_serializing_if = "Option::is_none")]
    #[smithy(value_type = "Option<String>")]
    pub management_url: Option<Url>,
}

/// One recurring charge shown on the Google Pay sheet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct GooglePayRecurrenceItem {
    /// What the customer is paying for
    #[schema(max_length = 100, example = "Monthly subscription")]
    #[smithy(value_type = "String")]
    pub label: String,
    /// The amount of each charge, in the smallest currency unit (for example, cents for USD). Required unless `price_status` is `not_currently_known`, in which case it must be left out.
    #[schema(value_type = Option<i64>, example = 2500)]
    #[serde(skip_serializing_if = "Option::is_none")]
    #[smithy(value_type = "Option<i64>")]
    pub price: Option<MinorUnit>,
    /// Whether `price` is final, estimated or not known yet
    #[schema(value_type = GooglePayMitPriceStatus)]
    #[smithy(value_type = "GooglePayMitPriceStatus")]
    pub price_status: enums::GooglePayMitPriceStatus,
    /// The calendar unit of the billing interval
    #[schema(value_type = GooglePayRecurrencePeriod)]
    #[smithy(value_type = "GooglePayRecurrencePeriod")]
    pub recurrence_period: enums::GooglePayRecurrencePeriod,
    /// The number of `recurrence_period` units between two charges. For example, `month` with `3` is a quarterly charge.
    #[schema(minimum = 1, example = 1)]
    #[smithy(value_type = "i32")]
    pub recurrence_period_count: u16,
    /// The date of the first charge, as an ISO 8601 date-time. It must be in the future. Leave it out when billing starts today; only the first phase can leave it out.
    #[schema(example = "2027-01-10T00:00:00Z")]
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "common_utils::custom_serde::iso8601::option"
    )]
    #[smithy(value_type = "Option<String>")]
    pub billing_initial_date_time: Option<PrimitiveDateTime>,
    /// The date of the last charge, as an ISO 8601 date-time. Leave it out when the charges continue until the customer cancels; only the last phase can leave it out.
    #[schema(example = "2027-12-10T00:00:00Z")]
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "common_utils::custom_serde::iso8601::option"
    )]
    #[smithy(value_type = "Option<String>")]
    pub billing_final_date_time: Option<PrimitiveDateTime>,
}

/// One charge on a known later date, shown on the Google Pay sheet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema, SmithyModel)]
#[smithy(namespace = "com.hyperswitch.smithy.types")]
pub struct GooglePayDeferredDetails {
    /// The country of the bank that acquires your payments. Defaults to the country of the billing address.
    #[schema(value_type = Option<CountryAlpha2>, example = "US")]
    #[serde(skip_serializing_if = "Option::is_none")]
    #[smithy(value_type = "Option<CountryAlpha2>")]
    pub country_code: Option<enums::CountryAlpha2>,
    /// The total that the customer owes today, in the smallest currency unit (for example, cents for USD). It is only displayed: it can differ from the payment `amount`. Send `0` only when nothing is charged today.
    #[schema(value_type = i64, example = 0)]
    #[smithy(value_type = "i64")]
    pub immediate_total_price: MinorUnit,
    /// What the customer is paying for
    #[schema(max_length = 100, example = "Hotel reservation")]
    #[smithy(value_type = "String")]
    pub label: String,
    /// The amount of the later charge, in the smallest currency unit (for example, cents for USD). Required unless `price_status` is `not_currently_known`, in which case it must be left out.
    #[schema(value_type = Option<i64>, example = 20000)]
    #[serde(skip_serializing_if = "Option::is_none")]
    #[smithy(value_type = "Option<i64>")]
    pub price: Option<MinorUnit>,
    /// Whether `price` is final, estimated or not known yet
    #[schema(value_type = GooglePayMitPriceStatus)]
    #[smithy(value_type = "GooglePayMitPriceStatus")]
    pub price_status: enums::GooglePayMitPriceStatus,
    /// The date of the later charge, as an ISO 8601 date-time. It must be in the future.
    #[schema(example = "2027-01-10T00:00:00Z")]
    #[serde(with = "common_utils::custom_serde::iso8601")]
    #[smithy(value_type = "String")]
    pub billing_date_time: PrimitiveDateTime,
    /// The billing and cancellation terms shown to the customer
    #[schema(max_length = 300, example = "Free cancellation until the day before.")]
    #[serde(skip_serializing_if = "Option::is_none")]
    #[smithy(value_type = "Option<String>")]
    pub billing_agreement: Option<String>,
    /// The page where the customer manages or cancels this charge. It must be an `https` URL without a trailing slash, query parameters or a fragment.
    #[schema(value_type = Option<String>, example = "https://example.com/account/billing")]
    #[serde(skip_serializing_if = "Option::is_none")]
    #[smithy(value_type = "Option<String>")]
    pub management_url: Option<Url>,
}

impl GooglePayMitDetails {
    /// Checks the rules that Google Pay sets for these fields, so that a mistake fails the API request instead of the payment sheet.
    pub fn validate(&self) -> CustomResult<(), ValidationError> {
        match self {
            Self::Recurring(details) => details.validate(),
            Self::Deferred(details) => details.validate(),
        }
    }
}

impl GooglePayRecurringDetails {
    fn validate(&self) -> CustomResult<(), ValidationError> {
        validate_immediate_total_price(self.immediate_total_price)?;
        validate_billing_agreement(self.billing_agreement.as_deref())?;
        validate_management_url(self.management_url.as_ref())?;
        when(self.recurrence_items.is_empty(), || {
            Err(invalid_value("recurrence_items must not be empty"))
        })?;
        self.recurrence_items
            .iter()
            .try_for_each(GooglePayRecurrenceItem::validate)?;
        validate_billing_phases(&self.recurrence_items)
    }
}

impl GooglePayRecurrenceItem {
    fn validate(&self) -> CustomResult<(), ValidationError> {
        validate_label(&self.label)?;
        validate_price(self.price, self.price_status)?;
        when(self.recurrence_period_count == 0, || {
            Err(invalid_value(
                "recurrence_period_count must be greater than 0",
            ))
        })?;
        let starts_in_the_past = self
            .billing_initial_date_time
            .is_some_and(|initial| initial <= date_time::now());
        when(starts_in_the_past, || {
            Err(invalid_value(
                "billing_initial_date_time must be in the future, or left out when billing starts today",
            ))
        })?;
        let ends_before_it_starts = self
            .billing_initial_date_time
            .zip(self.billing_final_date_time)
            .is_some_and(|(initial, last)| last < initial);
        when(ends_before_it_starts, || {
            Err(invalid_value(
                "billing_final_date_time must not be before billing_initial_date_time",
            ))
        })
    }
}

impl GooglePayDeferredDetails {
    fn validate(&self) -> CustomResult<(), ValidationError> {
        validate_immediate_total_price(self.immediate_total_price)?;
        validate_label(&self.label)?;
        validate_price(self.price, self.price_status)?;
        validate_billing_agreement(self.billing_agreement.as_deref())?;
        validate_management_url(self.management_url.as_ref())?;
        when(self.billing_date_time <= date_time::now(), || {
            Err(invalid_value("billing_date_time must be in the future"))
        })
    }
}

/// Google Pay treats several recurrence items as billing phases. Only the phase that ends first can
/// leave out its start, and only the phase that starts last can leave out its end.
fn validate_billing_phases(items: &[GooglePayRecurrenceItem]) -> CustomResult<(), ValidationError> {
    let are_valid = items.iter().enumerate().all(|(index, item)| {
        let mut other_items = items
            .iter()
            .enumerate()
            .filter(|(other_index, _)| *other_index != index)
            .map(|(_, other)| other);

        match (item.billing_initial_date_time, item.billing_final_date_time) {
            (Some(_), Some(_)) => true,
            (None, Some(last)) => other_items.all(|other| {
                other.billing_initial_date_time.is_some()
                    && other
                        .billing_final_date_time
                        .is_none_or(|other_last| last <= other_last)
            }),
            (Some(initial), None) => other_items.all(|other| {
                other.billing_final_date_time.is_some()
                    && other
                        .billing_initial_date_time
                        .is_none_or(|other_initial| other_initial <= initial)
            }),
            (None, None) => items.len() == 1,
        }
    });
    when(!are_valid, || {
        Err(invalid_value(
            "only the first of several recurrence_items can leave out billing_initial_date_time, and only the last can leave out billing_final_date_time",
        ))
    })
}

fn invalid_value(message: &str) -> error_stack::Report<ValidationError> {
    error_stack::report!(ValidationError::InvalidValue {
        message: message.to_string(),
    })
}

fn validate_immediate_total_price(price: MinorUnit) -> CustomResult<(), ValidationError> {
    when(price < MinorUnit::zero(), || {
        Err(invalid_value("immediate_total_price must not be negative"))
    })
}

fn validate_label(label: &str) -> CustomResult<(), ValidationError> {
    let length = label.chars().count();
    when(label.trim().is_empty() || length > MAX_LABEL_LENGTH, || {
        Err(invalid_value(&format!(
            "label must have between 1 and {MAX_LABEL_LENGTH} characters"
        )))
    })
}

fn validate_price(
    price: Option<MinorUnit>,
    price_status: enums::GooglePayMitPriceStatus,
) -> CustomResult<(), ValidationError> {
    match (price_status, price) {
        (enums::GooglePayMitPriceStatus::NotCurrentlyKnown, None) => Ok(()),
        (enums::GooglePayMitPriceStatus::NotCurrentlyKnown, Some(_)) => Err(invalid_value(
            "price must be left out when price_status is not_currently_known",
        )),
        (
            enums::GooglePayMitPriceStatus::Final | enums::GooglePayMitPriceStatus::Estimated,
            Some(price),
        ) if price > MinorUnit::zero() => Ok(()),
        (enums::GooglePayMitPriceStatus::Final | enums::GooglePayMitPriceStatus::Estimated, _) => {
            Err(invalid_value(
                "price must be greater than 0 when price_status is final or estimated",
            ))
        }
    }
}

fn validate_billing_agreement(
    billing_agreement: Option<&str>,
) -> CustomResult<(), ValidationError> {
    let is_too_long =
        billing_agreement.is_some_and(|text| text.chars().count() > MAX_BILLING_AGREEMENT_LENGTH);
    when(is_too_long, || {
        Err(invalid_value(&format!(
            "billing_agreement must have at most {MAX_BILLING_AGREEMENT_LENGTH} characters"
        )))
    })
}

fn validate_management_url(management_url: Option<&Url>) -> CustomResult<(), ValidationError> {
    let is_valid = management_url.is_none_or(|url| {
        let url = url.get_string_repr();
        url.starts_with("https://") && !url.ends_with('/') && !url.contains(['?', '#'])
    });
    when(!is_valid, || {
        Err(invalid_value(
            "management_url must be an https URL with a path, and without a trailing slash, query parameters or a fragment",
        ))
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use serde_json::{json, Value};

    use super::*;

    fn recurring() -> Value {
        json!({
            "recurring": {
                "immediate_total_price": 2500,
                "recurrence_items": [{
                    "label": "Monthly subscription",
                    "price": 2500,
                    "price_status": "estimated",
                    "recurrence_period": "month",
                    "recurrence_period_count": 1,
                    "billing_initial_date_time": "2999-01-10T00:00:00.000Z"
                }],
                "billing_agreement": "Billed monthly until you cancel.",
                "management_url": "https://example.com/account/billing"
            }
        })
    }

    fn deferred() -> Value {
        json!({
            "deferred": {
                "immediate_total_price": 0,
                "label": "Hotel reservation",
                "price": 20000,
                "price_status": "final",
                "billing_date_time": "2999-01-10T00:00:00.000Z"
            }
        })
    }

    /// Replaces the value at `pointer`, or removes the field when `value` is null.
    fn with(mut details: Value, pointer: &str, value: Value) -> Value {
        let (parent, field) = pointer.rsplit_once('/').unwrap();
        let parent = details
            .pointer_mut(parent)
            .and_then(Value::as_object_mut)
            .expect("the parent object exists");
        if value.is_null() {
            parent.remove(field);
        } else {
            parent.insert(field.to_string(), value);
        }
        details
    }

    fn is_valid(details: Value) -> bool {
        serde_json::from_value::<GooglePayMitDetails>(details)
            .expect("the details deserialize")
            .validate()
            .is_ok()
    }

    #[test]
    fn accepted_details_serialize_back_unchanged() {
        for details in [recurring(), deferred()] {
            let parsed: GooglePayMitDetails = serde_json::from_value(details.clone()).unwrap();
            assert!(parsed.validate().is_ok());
            assert_eq!(serde_json::to_value(parsed).unwrap(), details);
        }
    }

    #[test]
    fn nothing_due_today_is_accepted_but_a_negative_amount_is_not() {
        let pointer = "/recurring/immediate_total_price";
        assert!(is_valid(with(recurring(), pointer, json!(0))));
        assert!(!is_valid(with(recurring(), pointer, json!(-1))));
    }

    #[test]
    fn recurrence_items_are_required() {
        assert!(!is_valid(with(
            recurring(),
            "/recurring/recurrence_items",
            json!([])
        )));
        assert!(!is_valid(with(
            recurring(),
            "/recurring/recurrence_items/0/recurrence_period_count",
            json!(0)
        )));
    }

    #[test]
    fn price_must_match_its_status() {
        let price = "/recurring/recurrence_items/0/price";
        let status = "/recurring/recurrence_items/0/price_status";
        let unknown = with(recurring(), status, json!("not_currently_known"));

        assert!(!is_valid(with(recurring(), price, json!(0))));
        assert!(!is_valid(with(recurring(), price, Value::Null)));
        assert!(!is_valid(unknown.clone()));
        assert!(is_valid(with(unknown, price, Value::Null)));
    }

    #[test]
    fn last_charge_must_not_be_before_the_first() {
        let pointer = "/recurring/recurrence_items/0/billing_final_date_time";
        let first = json!("2999-01-10T00:00:00.000Z");
        let earlier = json!("2999-01-09T00:00:00.000Z");

        assert!(is_valid(with(recurring(), pointer, first)));
        assert!(!is_valid(with(recurring(), pointer, earlier)));
    }

    #[test]
    fn first_charge_must_be_in_the_future_or_left_out() {
        let pointer = "/recurring/recurrence_items/0/billing_initial_date_time";
        let past = json!("2020-01-10T00:00:00.000Z");

        assert!(!is_valid(with(recurring(), pointer, past)));
        assert!(is_valid(with(recurring(), pointer, Value::Null)));
    }

    #[test]
    fn several_items_must_be_consecutive_phases() {
        let phases = |phases: &[(Option<&str>, Option<&str>)]| {
            let items: Vec<Value> = phases
                .iter()
                .map(|(initial, last)| {
                    json!({
                        "label": "Subscription",
                        "price": 2500,
                        "price_status": "final",
                        "recurrence_period": "month",
                        "recurrence_period_count": 1,
                        "billing_initial_date_time": initial,
                        "billing_final_date_time": last
                    })
                })
                .collect();
            is_valid(with(
                recurring(),
                "/recurring/recurrence_items",
                json!(items),
            ))
        };
        let first_year_end = Some("2999-12-10T00:00:00.000Z");
        let second_year_start = Some("3000-01-10T00:00:00.000Z");
        let second_year_end = Some("3000-12-10T00:00:00.000Z");

        assert!(phases(&[(None, first_year_end), (second_year_start, None)]));
        assert!(phases(&[(second_year_start, None), (None, first_year_end)]));
        assert!(!phases(&[(None, None), (None, None)]));
        assert!(!phases(&[(None, None), (second_year_start, None)]));
        assert!(!phases(&[(None, first_year_end), (None, second_year_end)]));
        assert!(!phases(&[
            (second_year_start, second_year_end),
            (None, None)
        ]));
    }

    #[test]
    fn deferred_charge_must_be_in_the_future() {
        assert!(!is_valid(with(
            deferred(),
            "/deferred/billing_date_time",
            json!("2020-01-10T00:00:00.000Z")
        )));
    }

    #[test]
    fn text_lengths_are_limited() {
        let label = "/deferred/label";
        let agreement = "/deferred/billing_agreement";

        assert!(is_valid(with(deferred(), label, json!("é".repeat(100)))));
        assert!(!is_valid(with(deferred(), label, json!("é".repeat(101)))));
        assert!(!is_valid(with(deferred(), label, json!(" "))));
        assert!(is_valid(with(
            deferred(),
            agreement,
            json!("a".repeat(300))
        )));
        assert!(!is_valid(with(
            deferred(),
            agreement,
            json!("a".repeat(301))
        )));
    }

    #[test]
    fn management_url_follows_the_google_pay_format() {
        let pointer = "/recurring/management_url";
        for url in [
            "http://example.com/billing",
            "https://example.com",
            "https://example.com/billing/",
            "https://example.com/billing?id=1",
            "https://example.com/billing#cancel",
        ] {
            assert!(!is_valid(with(recurring(), pointer, json!(url))), "{url}");
        }
        assert!(is_valid(with(recurring(), pointer, Value::Null)));
    }
}
