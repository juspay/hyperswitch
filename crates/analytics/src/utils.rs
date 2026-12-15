use api_models::analytics::{
    api_event::{ApiEventDimensions, ApiEventMetrics},
    auth_events::{AuthEventDimensions, AuthEventMetrics},
    disputes::{DisputeDimensions, DisputeMetrics},
    frm::{FrmDimensions, FrmMetrics},
    payment_intents::{PaymentIntentDimensions, PaymentIntentMetrics},
    payments::{PaymentDimensions, PaymentMetrics},
    refunds::{RefundDimensions, RefundMetrics},
    sdk_events::{SdkEventDimensions, SdkEventMetrics},
    NameDescription,
};
use common_utils::{date_time, types::TimeRange};
use strum::IntoEnumIterator;
use time::Duration;

use crate::errors::{AnalyticsError, AnalyticsResult};

const MAX_TIME_RANGE_DAYS: i64 = 180;
// The dashboard widens filter requests by a day on each side of the selected range.
const TIME_RANGE_PADDING_DAYS: i64 = 2;

pub fn validate_time_range(time_range: &TimeRange) -> AnalyticsResult<()> {
    let end_time = time_range.end_time.unwrap_or_else(date_time::now);
    if end_time - time_range.start_time
        > Duration::days(MAX_TIME_RANGE_DAYS + TIME_RANGE_PADDING_DAYS)
    {
        return Err(AnalyticsError::DateRangeTooLarge(MAX_TIME_RANGE_DAYS).into());
    }
    Ok(())
}

pub fn get_payment_dimensions() -> Vec<NameDescription> {
    vec![
        PaymentDimensions::Connector,
        PaymentDimensions::PaymentMethod,
        PaymentDimensions::PaymentMethodType,
        PaymentDimensions::Currency,
        PaymentDimensions::AuthType,
        PaymentDimensions::PaymentStatus,
        PaymentDimensions::ClientSource,
        PaymentDimensions::ClientVersion,
        PaymentDimensions::ProfileId,
        PaymentDimensions::CardNetwork,
        PaymentDimensions::MerchantId,
        PaymentDimensions::RoutingApproach,
        PaymentDimensions::ErrorReason,
    ]
    .into_iter()
    .map(Into::into)
    .collect()
}

pub fn get_payment_intent_dimensions() -> Vec<NameDescription> {
    vec![
        PaymentIntentDimensions::PaymentIntentStatus,
        PaymentIntentDimensions::Currency,
        PaymentIntentDimensions::ProfileId,
        PaymentIntentDimensions::Connector,
        PaymentIntentDimensions::AuthType,
        PaymentIntentDimensions::PaymentMethod,
        PaymentIntentDimensions::PaymentMethodType,
        PaymentIntentDimensions::CardNetwork,
        PaymentIntentDimensions::MerchantId,
        PaymentIntentDimensions::OffSession,
        PaymentIntentDimensions::SetupFutureUsage,
    ]
    .into_iter()
    .map(Into::into)
    .collect()
}

pub fn get_auth_event_dimensions() -> Vec<NameDescription> {
    vec![
        AuthEventDimensions::AuthenticationConnector,
        AuthEventDimensions::MessageVersion,
        AuthEventDimensions::AcsReferenceNumber,
        AuthEventDimensions::Platform,
        AuthEventDimensions::Mcc,
        AuthEventDimensions::Currency,
        AuthEventDimensions::MerchantCountry,
        AuthEventDimensions::BillingCountry,
        AuthEventDimensions::ShippingCountry,
        AuthEventDimensions::IssuerCountry,
        AuthEventDimensions::IssuerId,
        AuthEventDimensions::EarliestSupportedVersion,
        AuthEventDimensions::LatestSupportedVersion,
        AuthEventDimensions::DeviceType,
        AuthEventDimensions::DeviceOs,
        AuthEventDimensions::DeviceDisplay,
        AuthEventDimensions::SchemeName,
        AuthEventDimensions::ExemptionRequested,
        AuthEventDimensions::ExemptionAccepted,
    ]
    .into_iter()
    .map(Into::into)
    .collect()
}

pub fn get_refund_dimensions() -> Vec<NameDescription> {
    RefundDimensions::iter().map(Into::into).collect()
}

pub fn get_frm_dimensions() -> Vec<NameDescription> {
    FrmDimensions::iter().map(Into::into).collect()
}

pub fn get_sdk_event_dimensions() -> Vec<NameDescription> {
    SdkEventDimensions::iter().map(Into::into).collect()
}

pub fn get_api_event_dimensions() -> Vec<NameDescription> {
    ApiEventDimensions::iter().map(Into::into).collect()
}

pub fn get_payment_metrics_info() -> Vec<NameDescription> {
    PaymentMetrics::iter().map(Into::into).collect()
}

pub fn get_payment_intent_metrics_info() -> Vec<NameDescription> {
    PaymentIntentMetrics::iter().map(Into::into).collect()
}

pub fn get_refund_metrics_info() -> Vec<NameDescription> {
    RefundMetrics::iter().map(Into::into).collect()
}

pub fn get_frm_metrics_info() -> Vec<NameDescription> {
    FrmMetrics::iter().map(Into::into).collect()
}

pub fn get_sdk_event_metrics_info() -> Vec<NameDescription> {
    SdkEventMetrics::iter().map(Into::into).collect()
}

pub fn get_auth_event_metrics_info() -> Vec<NameDescription> {
    AuthEventMetrics::iter().map(Into::into).collect()
}

pub fn get_api_event_metrics_info() -> Vec<NameDescription> {
    ApiEventMetrics::iter().map(Into::into).collect()
}

pub fn get_dispute_metrics_info() -> Vec<NameDescription> {
    DisputeMetrics::iter().map(Into::into).collect()
}

pub fn get_dispute_dimensions() -> Vec<NameDescription> {
    DisputeDimensions::iter().map(Into::into).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn time_range(start_days_ago: i64, end_days_ago: Option<i64>) -> TimeRange {
        let now = date_time::now();
        TimeRange {
            start_time: now - Duration::days(start_days_ago),
            end_time: end_days_ago.map(|days| now - Duration::days(days)),
        }
    }

    #[test]
    fn accepts_the_maximum_range_with_filter_padding() {
        assert!(validate_time_range(&time_range(180, Some(0))).is_ok());
        assert!(validate_time_range(&time_range(181, Some(-1))).is_ok());
        assert!(validate_time_range(&time_range(400, Some(300))).is_ok());
    }

    #[test]
    fn rejects_ranges_over_the_maximum() {
        for range in [time_range(349, Some(0)), time_range(349, None)] {
            let error = validate_time_range(&range).unwrap_err();
            assert!(matches!(
                error.current_context(),
                AnalyticsError::DateRangeTooLarge(180)
            ));
        }
    }
}
