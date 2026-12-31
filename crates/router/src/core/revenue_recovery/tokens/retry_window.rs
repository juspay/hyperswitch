//! How a token's retries are counted over the last 720 hours, and how long its network's limits
//! make it wait.

use std::collections::HashMap;

use common_enums::enums::CardNetwork;
use common_utils::date_time;
use router_env::tracing;
use time::{Duration, OffsetDateTime, PrimitiveDateTime, Time};

use super::PaymentProcessorTokenStatus;
use crate::SessionState;

// Constants for retry window management
pub(super) const INITIAL_RETRY_COUNT: i32 = 0;
const RETRY_WINDOW_IN_HOUR: i32 = 720;

/// Token retry availability information with detailed wait times
#[derive(Debug, Clone)]
pub struct TokenRetryInfo {
    pub monthly_wait_hours: i64,   // Hours to wait for 30-day limit reset
    pub daily_wait_hours: i64,     // Hours to wait for daily limit reset
    pub total_30_day_retries: i32, // Current total retry count in 30-day window
}

/// Complete token information with retry limits and wait times
#[derive(Debug, Clone)]
pub struct PaymentProcessorTokenWithRetryInfo {
    /// The complete token status information
    pub token_status: PaymentProcessorTokenStatus,
    /// Hours to wait before next retry attempt (max of daily/monthly wait)
    pub retry_wait_time_hours: i64,
    /// Number of retries remaining in the 30-day rolling window
    pub monthly_retry_remaining: i32,
    // Current total retry count in 30-day window
    pub total_30_day_retries: i32,
}

/// Find the most recent date from retry history
pub fn find_latest_retry_hour(
    retry_history: &HashMap<PrimitiveDateTime, i32>,
) -> Option<(PrimitiveDateTime, i32)> {
    let now_utc = date_time::now().assume_utc();
    let reference_time = PrimitiveDateTime::new(
        now_utc.date(),
        Time::from_hms(now_utc.hour(), 0, 0).unwrap_or(Time::MIDNIGHT),
    );

    retry_history
        .iter()
        .filter(|(date, _)| **date <= reference_time) // Only past dates + today
        .max_by_key(|(date, _)| *date) // Get the most recent
        .map(|(date, retry_count)| (*date, *retry_count))
}

/// Normalize retry window to exactly `RETRY_WINDOW_DAYS` days (today to `RETRY_WINDOW_DAYS - 1` days ago).
pub fn normalize_retry_window(
    payment_processor_token: &mut PaymentProcessorTokenStatus,
    reference_time: PrimitiveDateTime,
) {
    payment_processor_token.daily_retry_history =
        normalize_retry_history(&payment_processor_token.daily_retry_history, reference_time);
}

/// The hours of `retry_history` that fall in the retry window ending at `reference_time`
pub(super) fn normalize_retry_history(
    retry_history: &HashMap<PrimitiveDateTime, i32>,
    reference_time: PrimitiveDateTime,
) -> HashMap<PrimitiveDateTime, i32> {
    let mut normalized_retry_history: HashMap<PrimitiveDateTime, i32> = HashMap::new();

    for hours_ago in 0..RETRY_WINDOW_IN_HOUR {
        let date = reference_time - Duration::hours(hours_ago.into());

        retry_history.get(&date).map(|&retry_count| {
            normalized_retry_history.insert(date, retry_count);
        });
    }

    normalized_retry_history
}

/// Get all payment processor tokens with retry information and wait times.
pub fn get_tokens_with_retry_metadata(
    state: &SessionState,
    payment_processor_token_info_map: &HashMap<String, PaymentProcessorTokenStatus>,
) -> HashMap<String, PaymentProcessorTokenWithRetryInfo> {
    let today = date_time::now().date();
    let card_config = &state.conf.revenue_recovery.card_config;

    let mut result: HashMap<String, PaymentProcessorTokenWithRetryInfo> =
        HashMap::with_capacity(payment_processor_token_info_map.len());

    for (payment_processor_token_id, payment_processor_token_status) in
        payment_processor_token_info_map.iter()
    {
        let card_network = payment_processor_token_status
            .payment_processor_token_details
            .card_network
            .clone();

        // Calculate retry information.
        let retry_info = payment_processor_token_retry_info(
            state,
            payment_processor_token_status,
            card_network.clone(),
        );

        // Determine the wait time (max of monthly and daily wait hours).
        let retry_wait_time_hours = retry_info
            .monthly_wait_hours
            .max(retry_info.daily_wait_hours);

        // Obtain network-specific limits and compute remaining monthly retries.
        let card_network_config = card_config.get_network_config(card_network);

        let monthly_retry_remaining = std::cmp::max(
            0,
            card_network_config.max_retry_count_for_thirty_day - retry_info.total_30_day_retries,
        );

        // Build the per-token result struct.
        let token_with_retry_info = PaymentProcessorTokenWithRetryInfo {
            token_status: payment_processor_token_status.clone(),
            retry_wait_time_hours,
            monthly_retry_remaining,
            total_30_day_retries: retry_info.total_30_day_retries,
        };

        result.insert(payment_processor_token_id.clone(), token_with_retry_info);
    }
    tracing::debug!("Fetched payment processor tokens with retry metadata",);

    result
}

/// Sum retries over exactly the last 30 days
fn calculate_total_30_day_retries(
    token: &PaymentProcessorTokenStatus,
    reference_time: PrimitiveDateTime,
) -> i32 {
    (0..RETRY_WINDOW_IN_HOUR)
        .map(|i| {
            let target_hour = reference_time - Duration::hours(i.into());

            token
                .daily_retry_history
                .get(&target_hour)
                .copied()
                .unwrap_or(INITIAL_RETRY_COUNT)
        })
        .sum()
}

/// Calculate wait hours
fn calculate_wait_hours(target_date: PrimitiveDateTime, now: OffsetDateTime) -> i64 {
    let expiry_time = target_date.assume_utc();
    (expiry_time - now).whole_hours().max(0)
}

/// Calculate retry counts for exactly the last 30 days (hour-granular)
pub fn payment_processor_token_retry_info(
    state: &SessionState,
    token: &PaymentProcessorTokenStatus,
    network_type: Option<CardNetwork>,
) -> TokenRetryInfo {
    // The retries are still recorded in every environment, but the limits are enforced only
    // in production: test traffic in the other environments must not exhaust a token.
    if !matches!(router_env::env::which(), router_env::env::Env::Production) {
        return TokenRetryInfo {
            monthly_wait_hours: 0,
            daily_wait_hours: 0,
            total_30_day_retries: 0,
        };
    }
    let card_config = &state.conf.revenue_recovery.card_config;
    let card_network_config = card_config.get_network_config(network_type);

    let now_utc = date_time::now().assume_utc();
    let reference_time = PrimitiveDateTime::new(
        now_utc.date(),
        Time::from_hms(now_utc.hour(), 0, 0).unwrap_or(Time::MIDNIGHT),
    );

    // Total retries for last 720 hours
    let total_30_day_retries = calculate_total_30_day_retries(token, reference_time);

    // Monthly wait-hour calculation ----
    let monthly_wait_hours =
        if total_30_day_retries >= card_network_config.max_retry_count_for_thirty_day {
            let mut accumulated_retries = 0;

            (0..RETRY_WINDOW_IN_HOUR)
                .map(|i| reference_time - Duration::hours(i.into()))
                .find(|window_hour| {
                    let retries = token
                        .daily_retry_history
                        .get(window_hour)
                        .copied()
                        .unwrap_or(0);
                    accumulated_retries += retries;

                    accumulated_retries >= card_network_config.max_retry_count_for_thirty_day
                })
                .map(|breach_hour| {
                    let allowed_at = breach_hour + Duration::days(31);
                    calculate_wait_hours(allowed_at, now_utc)
                })
                .unwrap_or(0)
        } else {
            0
        };

    // Today's retries (using hourly buckets) ----
    let today_date = reference_time.date();

    let today_retries: i32 = (0..24)
        .map(|h| {
            let hour_bucket = PrimitiveDateTime::new(
                today_date,
                Time::from_hms(h, 0, 0).unwrap_or(Time::MIDNIGHT),
            );
            token
                .daily_retry_history
                .get(&hour_bucket)
                .copied()
                .unwrap_or(0)
        })
        .sum();

    let daily_wait_hours = if today_retries >= card_network_config.max_retries_per_day {
        let tomorrow_start = PrimitiveDateTime::new(today_date + Duration::days(1), Time::MIDNIGHT);
        calculate_wait_hours(tomorrow_start, now_utc)
    } else {
        0
    };

    TokenRetryInfo {
        monthly_wait_hours,
        daily_wait_hours,
        total_30_day_retries,
    }
}
