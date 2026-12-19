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

use crate::{
    consts::MAX_TIME_RANGE_DAYS,
    errors::{AnalyticsError, AnalyticsResult},
};

pub fn validate_time_range(time_range: &TimeRange) -> AnalyticsResult<()> {
    let end_time = time_range.end_time.unwrap_or_else(date_time::now);
    if end_time - time_range.start_time > Duration::days(MAX_TIME_RANGE_DAYS) {
        return Err(AnalyticsError::InvalidDateRange(MAX_TIME_RANGE_DAYS).into());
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
