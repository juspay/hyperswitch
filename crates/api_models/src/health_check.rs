use std::collections::{hash_map::HashMap, BTreeMap};
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct RouterHealthCheckResponse {
    pub database: bool,
    pub redis: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vault: Option<bool>,
    #[cfg(feature = "olap")]
    pub analytics: bool,
    #[cfg(feature = "olap")]
    pub opensearch: bool,
    pub outgoing_request: bool,
    #[cfg(feature = "dynamic_routing")]
    pub grpc_health_check: HealthCheckMap,
    #[cfg(feature = "dynamic_routing")]
    pub decision_engine: bool,
    pub unified_connector_service: Option<bool>,
}

impl common_utils::events::ApiEventMetric for RouterHealthCheckResponse {}

/// gRPC based services eligible for Health check
#[derive(Debug, Clone, Eq, PartialEq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthCheckServices {
    /// Dynamic routing service
    DynamicRoutingService,
}

pub type HealthCheckMap = HashMap<HealthCheckServices, bool>;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SchedulerHealthCheckResponse {
    pub database: bool,
    pub redis: bool,
    pub outgoing_request: bool,
}

pub enum HealthState {
    Running,
    Error,
    NotApplicable,
}

impl From<HealthState> for bool {
    fn from(value: HealthState) -> Self {
        match value {
            HealthState::Running => true,
            HealthState::Error | HealthState::NotApplicable => false,
        }
    }
}
impl From<HealthState> for Option<bool> {
    fn from(value: HealthState) -> Self {
        match value {
            HealthState::Running => Some(true),
            HealthState::Error => Some(false),
            HealthState::NotApplicable => None,
        }
    }
}

impl common_utils::events::ApiEventMetric for SchedulerHealthCheckResponse {}

/// Result of `GET /health/olap`: every OLAP stack component, checked independently
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct OlapHealthCheckResponse {
    /// `unhealthy` when any component is down
    pub status: OverallHealthStatus,
    /// Every component's result, in the declaration order of [`OlapComponent`]
    pub components: BTreeMap<OlapComponent, ComponentHealth>,
}

impl OlapHealthCheckResponse {
    /// Builds the report, deriving the overall status from the components
    pub fn new(components: BTreeMap<OlapComponent, ComponentHealth>) -> Self {
        let status = if components
            .values()
            .any(|component| component.status == ComponentStatus::Down)
        {
            OverallHealthStatus::Unhealthy
        } else {
            OverallHealthStatus::Healthy
        };
        Self { status, components }
    }

    /// Whether no component is down
    pub fn is_healthy(&self) -> bool {
        self.status == OverallHealthStatus::Healthy
    }
}

impl common_utils::events::ApiEventMetric for OlapHealthCheckResponse {}

/// Overall result of the OLAP health check
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverallHealthStatus {
    /// No component is down
    Healthy,
    /// At least one component is down
    Unhealthy,
}

/// Components checked by the OLAP health check, in the order they appear in the response
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum OlapComponent {
    /// Primary database
    Database,
    /// Redis
    Redis,
    /// Analytics store (ClickHouse, SQLx, or both, as configured)
    Clickhouse,
    /// OpenSearch
    Opensearch,
    /// Kafka event stream
    Kafka,
    /// Superposition config service
    Superposition,
    /// Encryption service (keymanager)
    EncryptionService,
    /// File storage (S3 or an S3-compatible store)
    FileStorage,
    /// Email provider (SES)
    Email,
    /// Process tracker (scheduler producer and consumer)
    ProcessTracker,
    /// Identity provider, reached through the egress proxy
    IdentityProvider,
}

/// Result of checking one component
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComponentStatus {
    /// The check passed
    Up,
    /// The check failed or timed out
    Down,
    /// The component isn't configured
    NotApplicable,
}

/// One component's entry in the OLAP health check response
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ComponentHealth {
    /// Result of the check
    pub status: ComponentStatus,
    /// How long the check took; absent when the component isn't configured
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<u64>,
    /// One-line summary of the failure; the full error is only logged
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl ComponentHealth {
    /// A passing check
    pub fn up(latency_ms: u64) -> Self {
        Self {
            status: ComponentStatus::Up,
            latency_ms: Some(latency_ms),
            error: None,
        }
    }

    /// A failing check, with a one-line summary of the failure
    pub fn down(latency_ms: u64, error: String) -> Self {
        Self {
            status: ComponentStatus::Down,
            latency_ms: Some(latency_ms),
            error: Some(error),
        }
    }

    /// A component that isn't configured
    pub fn not_applicable() -> Self {
        Self {
            status: ComponentStatus::NotApplicable,
            latency_ms: None,
            error: None,
        }
    }
}
