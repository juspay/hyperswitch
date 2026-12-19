//! Time-of-day failover: demote connectors that are inside a scheduled maintenance
//! window, or within the preempt buffer before one starts. See SPEC.md.

use api_models::routing::RoutableConnectorChoice;
use chrono::{DateTime, Datelike, Duration, Utc};
use common_utils::id_type;
use euclid::enums::RoutableConnectors;
use serde::Serialize;

use crate::{
    configs::settings::{MaintenanceWindow, MaintenanceWindowsConfig},
    core::routing::format_connectors_for_logging,
    logger,
};

/// Ordered by severity: `Available < Preempt < InWindow`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowStatus {
    Available,
    Preempt,
    InWindow,
}

#[derive(Debug, Clone, Serialize)]
pub struct ConnectorMaintenanceStatus {
    pub connector: RoutableConnectors,
    pub status: WindowStatus,
    /// Index of the matched window in this connector's configured list.
    pub matched_window: Option<usize>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MaintenanceTrace {
    pub now_utc: DateTime<Utc>,
    pub statuses: Vec<ConnectorMaintenanceStatus>,
    pub all_in_maintenance: bool,
    pub reordered: bool,
}

/// Applies the rule to the routed list and logs the decision trace. No-op when disabled.
/// The trace holds connector names, statuses and the payment id only: no card, IP or
/// device data.
pub fn apply_and_log(
    connectors: Vec<RoutableConnectorChoice>,
    config: &MaintenanceWindowsConfig,
    payment_id: &id_type::PaymentId,
) -> Vec<RoutableConnectorChoice> {
    if !config.enabled {
        return connectors;
    }
    let original_order = format_connectors_for_logging(&connectors);
    let (connectors, trace) = apply_maintenance_windows(connectors, config);

    if trace.reordered || trace.all_in_maintenance {
        let final_order = format_connectors_for_logging(&connectors);
        logger::info!(
            payment_id = %payment_id.get_string_repr(),
            now_utc = %trace.now_utc,
            original_order = ?original_order,
            final_order = ?final_order,
            chosen_connector = ?final_order.first(),
            all_in_maintenance = trace.all_in_maintenance,
            // JSON gives serde connector names (`stripe_test`), Debug gives variant names.
            statuses = %serde_json::to_string(&trace.statuses).unwrap_or_default(),
            "maintenance_routing_decision"
        );
    } else {
        logger::debug!(
            payment_id = %payment_id.get_string_repr(),
            "maintenance_routing_decision: no connector in or near a maintenance window"
        );
    }
    connectors
}

/// Reorders `connectors` so those in (or about to enter) maintenance go last.
pub fn apply_maintenance_windows(
    connectors: Vec<RoutableConnectorChoice>,
    config: &MaintenanceWindowsConfig,
) -> (Vec<RoutableConnectorChoice>, MaintenanceTrace) {
    // Clock read via the repo's replayable seam (clippy disallows Utc::now). Second
    // precision is enough for minute-granularity windows; an out-of-range timestamp
    // cannot come from the real clock, so the epoch default is unreachable.
    let now = DateTime::from_timestamp(common_utils::date_time::now_unix_timestamp(), 0)
        .unwrap_or_default();
    apply_at(connectors, config, now)
}

pub(super) fn apply_at(
    connectors: Vec<RoutableConnectorChoice>,
    config: &MaintenanceWindowsConfig,
    now: DateTime<Utc>,
) -> (Vec<RoutableConnectorChoice>, MaintenanceTrace) {
    if !config.enabled || connectors.is_empty() {
        let trace = MaintenanceTrace {
            now_utc: now,
            statuses: Vec::new(),
            all_in_maintenance: false,
            reordered: false,
        };
        return (connectors, trace);
    }

    let statuses: Vec<_> = connectors
        .iter()
        .map(|choice| connector_status(choice.connector, config, now))
        .collect();

    let (available, demoted): (Vec<_>, Vec<_>) = connectors
        .into_iter()
        .zip(statuses.iter())
        .enumerate()
        .partition(|(_, (_, status))| status.status == WindowStatus::Available);

    // Every connector blocked: keep the original order rather than fail the payment (D7).
    let all_in_maintenance = available.is_empty();
    // The order changes only if some demoted connector sat before an available one.
    let reordered = matches!(
        (demoted.first(), available.last()),
        (Some((first_demoted, _)), Some((last_available, _))) if first_demoted < last_available
    );

    let ordered = if all_in_maintenance {
        demoted
    } else {
        available.into_iter().chain(demoted).collect()
    };
    let connectors = ordered.into_iter().map(|(_, (choice, _))| choice).collect();

    let trace = MaintenanceTrace {
        now_utc: now,
        statuses,
        all_in_maintenance,
        reordered,
    };
    (connectors, trace)
}

fn connector_status(
    connector: RoutableConnectors,
    config: &MaintenanceWindowsConfig,
    now: DateTime<Utc>,
) -> ConnectorMaintenanceStatus {
    // The most severe status wins when several windows match.
    let matched = config.connectors.get(&connector).and_then(|windows| {
        windows
            .iter()
            .enumerate()
            .map(|(index, window)| {
                (
                    index,
                    window_status(window, config.default_preempt_minutes, now),
                )
            })
            .filter(|(_, status)| *status != WindowStatus::Available)
            .max_by_key(|(_, status)| *status)
    });
    ConnectorMaintenanceStatus {
        connector,
        status: matched.map_or(WindowStatus::Available, |(_, status)| status),
        matched_window: matched.map(|(index, _)| index),
    }
}

/// Compares in the window's local wall-clock time, so DST shifts never panic and a
/// window follows the clock on the wall (a skipped hour simply shortens it).
pub(super) fn window_status(
    window: &MaintenanceWindow,
    default_preempt_minutes: u16,
    now: DateTime<Utc>,
) -> WindowStatus {
    let local_now = now.with_timezone(&window.timezone).naive_local();
    let buffer = Duration::minutes(i64::from(
        window.preempt_minutes.unwrap_or(default_preempt_minutes),
    ));
    let crosses_midnight = window.end <= window.start;

    // A window that started yesterday may still be running; one starting tomorrow may be
    // inside its preempt buffer.
    [-1, 0, 1]
        .into_iter()
        .filter_map(|offset| local_now.date().checked_add_signed(Duration::days(offset)))
        .filter(|start_date| window.days.contains(&start_date.weekday()))
        .filter_map(|start_date| {
            let end_date = if crosses_midnight {
                start_date.succ_opt()?
            } else {
                start_date
            };
            let start = start_date.and_time(window.start);
            let end = end_date.and_time(window.end);
            if start <= local_now && local_now < end {
                Some(WindowStatus::InWindow)
            } else if start - buffer <= local_now && local_now < start {
                Some(WindowStatus::Preempt)
            } else {
                None
            }
        })
        .max()
        .unwrap_or(WindowStatus::Available)
}
