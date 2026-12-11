//! Time-of-day failover: demote connectors that are inside a scheduled maintenance
//! window, or within the preempt buffer before one starts. See SPEC.md.

use api_models::routing::RoutableConnectorChoice;
use chrono::{DateTime, Utc};
use euclid::enums::RoutableConnectors;
use serde::Serialize;

use crate::configs::settings::{MaintenanceWindow, MaintenanceWindowsConfig};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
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

/// Reorders `connectors` so those in (or about to enter) maintenance go last.
pub fn apply_maintenance_windows(
    connectors: Vec<RoutableConnectorChoice>,
    config: &MaintenanceWindowsConfig,
) -> (Vec<RoutableConnectorChoice>, MaintenanceTrace) {
    apply_at(connectors, config, Utc::now())
}

pub(super) fn apply_at(
    _connectors: Vec<RoutableConnectorChoice>,
    _config: &MaintenanceWindowsConfig,
    _now: DateTime<Utc>,
) -> (Vec<RoutableConnectorChoice>, MaintenanceTrace) {
    todo!("S3")
}

pub(super) fn window_status(
    _window: &MaintenanceWindow,
    _default_preempt_minutes: u16,
    _now: DateTime<Utc>,
) -> WindowStatus {
    todo!("S3")
}
