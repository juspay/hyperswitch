//! Tests for SPEC.md §5 (E1–E14, H1, F1). Dates: 2026-12-12 is a Saturday,
//! 2026-03-08 is the US spring-forward Sunday.
#![allow(clippy::expect_used)]

use std::collections::HashMap;

use api_models::routing::{RoutableChoiceKind, RoutableConnectorChoice};
use chrono::{DateTime, NaiveTime, TimeZone, Utc, Weekday};
use chrono_tz::Tz;
use euclid::enums::RoutableConnectors;
use serde_json::json;

use super::super::maintenance_window::{apply_at, window_status, WindowStatus};
use crate::configs::settings::{MaintenanceWindow, MaintenanceWindowsConfig};

fn utc(day: u32, hour: u32, minute: u32, second: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, day, hour, minute, second)
        .single()
        .expect("valid test instant")
}

fn time(hh_mm: &str) -> NaiveTime {
    NaiveTime::parse_from_str(hh_mm, "%H:%M").expect("valid test time")
}

fn window(days: &[Weekday], start: &str, end: &str, timezone: Tz) -> MaintenanceWindow {
    MaintenanceWindow {
        days: days.to_vec(),
        start: time(start),
        end: time(end),
        timezone,
        preempt_minutes: None,
    }
}

fn config(windows: Vec<(RoutableConnectors, Vec<MaintenanceWindow>)>) -> MaintenanceWindowsConfig {
    MaintenanceWindowsConfig {
        enabled: true,
        connectors: windows.into_iter().collect::<HashMap<_, _>>(),
        ..Default::default()
    }
}

fn choice(connector: RoutableConnectors) -> RoutableConnectorChoice {
    RoutableConnectorChoice {
        choice_kind: RoutableChoiceKind::FullStruct,
        connector,
        merchant_connector_id: None,
    }
}

fn connectors_of(list: &[RoutableConnectorChoice]) -> Vec<RoutableConnectors> {
    list.iter().map(|choice| choice.connector).collect()
}

/// Saturday 10:00–12:00 UTC.
fn sat_morning() -> MaintenanceWindow {
    window(&[Weekday::Sat], "10:00", "12:00", Tz::UTC)
}

/// Saturday 23:30 → Sunday 01:30 UTC.
fn sat_night() -> MaintenanceWindow {
    window(&[Weekday::Sat], "23:30", "01:30", Tz::UTC)
}

// ---- window_status: decision boundary ----

#[test]
fn e1_now_exactly_start_is_in_window() {
    assert_eq!(
        window_status(&sat_morning(), 5, utc(12, 10, 0, 0)),
        WindowStatus::InWindow
    );
}

#[test]
fn e2_now_exactly_end_is_available() {
    assert_eq!(
        window_status(&sat_morning(), 5, utc(12, 12, 0, 0)),
        WindowStatus::Available
    );
    assert_eq!(
        window_status(&sat_morning(), 5, utc(12, 11, 59, 59)),
        WindowStatus::InWindow
    );
}

#[test]
fn e3_preempt_buffer_starts_exactly_at_start_minus_buffer() {
    assert_eq!(
        window_status(&sat_morning(), 5, utc(12, 9, 55, 0)),
        WindowStatus::Preempt
    );
    assert_eq!(
        window_status(&sat_morning(), 5, utc(12, 9, 54, 59)),
        WindowStatus::Available
    );
}

#[test]
fn per_window_preempt_overrides_default() {
    let mut window = sat_morning();
    window.preempt_minutes = Some(15);
    assert_eq!(
        window_status(&window, 5, utc(12, 9, 45, 0)),
        WindowStatus::Preempt
    );
    assert_eq!(
        window_status(&window, 5, utc(12, 9, 44, 59)),
        WindowStatus::Available
    );
}

#[test]
fn e4_midnight_crossing_window_covers_next_day() {
    assert_eq!(
        window_status(&sat_night(), 5, utc(13, 0, 30, 0)),
        WindowStatus::InWindow
    );
    assert_eq!(
        window_status(&sat_night(), 5, utc(13, 1, 30, 0)),
        WindowStatus::Available
    );
}

#[test]
fn e5_midnight_crossing_window_not_active_early_on_start_day() {
    assert_eq!(
        window_status(&sat_night(), 5, utc(12, 0, 30, 0)),
        WindowStatus::Available
    );
}

#[test]
fn e6_preempt_buffer_crosses_midnight_backwards() {
    let mut window = window(&[Weekday::Mon], "00:05", "01:00", Tz::UTC);
    window.preempt_minutes = Some(10);
    // Sunday 23:58, window starts Monday 00:05.
    assert_eq!(
        window_status(&window, 5, utc(13, 23, 58, 0)),
        WindowStatus::Preempt
    );
}

#[test]
fn e7_window_timezone_is_applied() {
    let ist = window(&[Weekday::Sat], "10:00", "12:00", Tz::Asia__Kolkata);
    // 04:45 UTC = 10:15 IST.
    assert_eq!(
        window_status(&ist, 5, utc(12, 4, 45, 0)),
        WindowStatus::InWindow
    );
    // 10:15 UTC = 15:45 IST.
    assert_eq!(
        window_status(&ist, 5, utc(12, 10, 15, 0)),
        WindowStatus::Available
    );
}

#[test]
fn e8_dst_spring_forward_follows_local_wall_clock() {
    // Sunday 02:00–04:00 New York; 02:00 local does not exist on 2026-03-08.
    let ny = window(&[Weekday::Sun], "02:00", "04:00", Tz::America__New_York);
    let at = |hour, minute| {
        Utc.with_ymd_and_hms(2026, 3, 8, hour, minute, 0)
            .single()
            .expect("valid test instant")
    };
    // 07:30 UTC = 03:30 EDT.
    assert_eq!(window_status(&ny, 5, at(7, 30)), WindowStatus::InWindow);
    // 06:30 UTC = 01:30 EST.
    assert_eq!(window_status(&ny, 5, at(6, 30)), WindowStatus::Available);
}

// ---- apply_at: reordering ----

#[test]
fn h1_connector_in_window_is_demoted_and_traced() {
    let cfg = config(vec![(RoutableConnectors::Stripe, vec![sat_morning()])]);
    let input = vec![
        choice(RoutableConnectors::Stripe),
        choice(RoutableConnectors::Adyen),
        choice(RoutableConnectors::Checkout),
    ];
    let (output, trace) = apply_at(input, &cfg, utc(12, 10, 30, 0));
    assert_eq!(
        connectors_of(&output),
        vec![
            RoutableConnectors::Adyen,
            RoutableConnectors::Checkout,
            RoutableConnectors::Stripe
        ]
    );
    assert!(trace.reordered);
    assert!(!trace.all_in_maintenance);
    let stripe = trace
        .statuses
        .iter()
        .find(|status| status.connector == RoutableConnectors::Stripe)
        .expect("stripe traced");
    assert_eq!(stripe.status, WindowStatus::InWindow);
    assert_eq!(stripe.matched_window, Some(0));
}

#[test]
fn e9_connector_without_windows_keeps_order() {
    let cfg = config(vec![(RoutableConnectors::Stripe, vec![sat_morning()])]);
    let input = vec![
        choice(RoutableConnectors::Adyen),
        choice(RoutableConnectors::Checkout),
    ];
    let (output, trace) = apply_at(input, &cfg, utc(12, 10, 30, 0));
    assert_eq!(
        connectors_of(&output),
        vec![RoutableConnectors::Adyen, RoutableConnectors::Checkout]
    );
    assert!(!trace.reordered);
}

#[test]
fn e10_f1_all_in_maintenance_keeps_original_order() {
    let cfg = config(vec![
        (RoutableConnectors::Stripe, vec![sat_morning()]),
        (RoutableConnectors::Adyen, vec![sat_morning()]),
    ]);
    let input = vec![
        choice(RoutableConnectors::Stripe),
        choice(RoutableConnectors::Adyen),
    ];
    let (output, trace) = apply_at(input, &cfg, utc(12, 10, 30, 0));
    assert_eq!(
        connectors_of(&output),
        vec![RoutableConnectors::Stripe, RoutableConnectors::Adyen]
    );
    assert!(trace.all_in_maintenance);
    assert!(!trace.reordered);
}

#[test]
fn e11_any_matching_window_demotes() {
    let cfg = config(vec![(
        RoutableConnectors::Stripe,
        vec![sat_night(), sat_morning()],
    )]);
    let input = vec![
        choice(RoutableConnectors::Stripe),
        choice(RoutableConnectors::Adyen),
    ];
    let (output, trace) = apply_at(input, &cfg, utc(12, 10, 30, 0));
    assert_eq!(
        connectors_of(&output),
        vec![RoutableConnectors::Adyen, RoutableConnectors::Stripe]
    );
    assert_eq!(
        trace
            .statuses
            .first()
            .and_then(|status| status.matched_window),
        Some(1)
    );
}

#[test]
fn e12_disabled_config_is_noop() {
    let mut cfg = config(vec![(RoutableConnectors::Stripe, vec![sat_morning()])]);
    cfg.enabled = false;
    let input = vec![
        choice(RoutableConnectors::Stripe),
        choice(RoutableConnectors::Adyen),
    ];
    let (output, trace) = apply_at(input, &cfg, utc(12, 10, 30, 0));
    assert_eq!(
        connectors_of(&output),
        vec![RoutableConnectors::Stripe, RoutableConnectors::Adyen]
    );
    assert!(!trace.reordered);
}

#[test]
fn e13_empty_connector_list_is_noop() {
    let cfg = config(vec![(RoutableConnectors::Stripe, vec![sat_morning()])]);
    let (output, trace) = apply_at(Vec::new(), &cfg, utc(12, 10, 30, 0));
    assert!(output.is_empty());
    assert!(!trace.all_in_maintenance);
    assert!(!trace.reordered);
}

// ---- config parsing + validation (E14) ----

fn parse(value: serde_json::Value) -> Result<MaintenanceWindowsConfig, serde_json::Error> {
    serde_json::from_value(value)
}

fn stripe_window(window: serde_json::Value) -> serde_json::Value {
    json!({ "enabled": true, "connectors": { "stripe": [window] } })
}

#[test]
fn absent_section_defaults_to_disabled_with_5_minute_buffer() {
    let cfg = parse(json!({})).expect("empty section parses");
    assert!(!cfg.enabled);
    assert_eq!(cfg.default_preempt_minutes, 5);
}

#[test]
fn valid_window_parses_from_config_format() {
    let cfg = parse(stripe_window(json!({
        "days": ["sat", "sun"], "start": "23:30", "end": "01:30", "timezone": "Asia/Kolkata"
    })))
    .expect("valid window parses");
    assert!(cfg.validate().is_ok());
    let window = cfg
        .connectors
        .get(&RoutableConnectors::Stripe)
        .and_then(|windows| windows.first())
        .expect("stripe window");
    assert_eq!(window.days, vec![Weekday::Sat, Weekday::Sun]);
    assert_eq!(window.start, time("23:30"));
    assert_eq!(window.timezone, Tz::Asia__Kolkata);
}

#[test]
fn e14_invalid_values_are_rejected_at_load() {
    let base = json!({ "days": ["sat"], "start": "10:00", "end": "12:00", "timezone": "UTC" });
    let with = |key: &str, value: serde_json::Value| {
        let mut window = base.clone();
        window[key] = value;
        stripe_window(window)
    };
    assert!(parse(with("timezone", json!("Mars/Phobos"))).is_err());
    assert!(parse(with("start", json!("25:00"))).is_err());
    assert!(parse(with("days", json!(["funday"]))).is_err());
    assert!(parse(json!({ "connectors": { "not_a_connector": [base] } })).is_err());
}

#[test]
fn e14_f2_start_equal_end_or_no_days_fails_validation() {
    let same = parse(stripe_window(json!({
        "days": ["sat"], "start": "10:00", "end": "10:00", "timezone": "UTC"
    })))
    .expect("parses");
    assert!(same.validate().is_err());

    let no_days = parse(stripe_window(json!({
        "days": [], "start": "10:00", "end": "12:00", "timezone": "UTC"
    })))
    .expect("parses");
    assert!(no_days.validate().is_err());
}
