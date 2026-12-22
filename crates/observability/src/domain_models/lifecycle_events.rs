use api_models::observability::alert_manager::lifecycle_events as api;
use diesel_models::observability::alert_manager::lifecycle_events as storage;
use error_stack::{report, ResultExt};
use time::{Duration, PrimitiveDateTime};

use super::behaviour::Conversion;
use crate::{
    errors::alert_manager::{AlertManagerError, AlertManagerResult},
    utils::ForeignFrom,
};

#[derive(Clone, Debug)]
pub struct LifecycleEvent {
    pub alert_key: String,
    pub detector: String,
    pub merchant_id: String,
    pub profile_id: String,
    pub state: String,
    pub first_seen: PrimitiveDateTime,
    pub last_seen: PrimitiveDateTime,
    pub recovered_at: PrimitiveDateTime,
    pub runs: i64,
    pub severity: String,
    pub sr: f64,
    pub failed: i64,
    pub total: i64,
    pub connector: String,
    pub notified_at: PrimitiveDateTime,
    pub ts_slack: String,
    pub sent: bool,
    pub last_updated_at: PrimitiveDateTime,
}

impl ForeignFrom<api::LifecycleEventListConstraints> for storage::LifecycleEventListParams {
    fn foreign_from(constraints: api::LifecycleEventListConstraints) -> Self {
        Self {
            from: constraints.from,
            to: constraints.to,
            alert_key: constraints.alert_key,
            detector: constraints.detector,
            state: constraints.state,
            merchant_id: constraints.merchant_id,
            profile_id: constraints.profile_id,
            connector: constraints.connector,
            severity: constraints.severity,
            exclude_alert_key: constraints.exclude_alert_key,
            limit: constraints.limit,
            offset: constraints.offset,
        }
    }
}

impl Conversion for LifecycleEvent {
    type DstType = storage::LifecycleEvent;
    type NewDstType = storage::LifecycleEventNew;

    fn convert(self) -> Self::DstType {
        storage::LifecycleEvent {
            alert_key: self.alert_key,
            detector: self.detector,
            merchant_id: self.merchant_id,
            profile_id: self.profile_id,
            state: self.state,
            first_seen: self.first_seen,
            last_seen: self.last_seen,
            recovered_at: self.recovered_at,
            runs: self.runs,
            severity: self.severity,
            sr: self.sr,
            failed: self.failed,
            total: self.total,
            connector: self.connector,
            notified_at: self.notified_at,
            ts_slack: self.ts_slack,
            sent: self.sent,
            last_updated_at: self.last_updated_at,
        }
    }

    fn construct_new(self) -> Self::NewDstType {
        storage::LifecycleEventNew {
            alert_key: self.alert_key,
            detector: self.detector,
            merchant_id: self.merchant_id,
            profile_id: self.profile_id,
            state: self.state,
            first_seen: self.first_seen,
            last_seen: self.last_seen,
            recovered_at: self.recovered_at,
            runs: self.runs,
            severity: self.severity,
            sr: self.sr,
            failed: self.failed,
            total: self.total,
            connector: self.connector,
            notified_at: self.notified_at,
            ts_slack: self.ts_slack,
            sent: self.sent,
            last_updated_at: self.last_updated_at,
        }
    }

    fn convert_back(item: Self::DstType) -> Self {
        Self {
            alert_key: item.alert_key,
            detector: item.detector,
            merchant_id: item.merchant_id,
            profile_id: item.profile_id,
            state: item.state,
            first_seen: item.first_seen,
            last_seen: item.last_seen,
            recovered_at: item.recovered_at,
            runs: item.runs,
            severity: item.severity,
            sr: item.sr,
            failed: item.failed,
            total: item.total,
            connector: item.connector,
            notified_at: item.notified_at,
            ts_slack: item.ts_slack,
            sent: item.sent,
            last_updated_at: item.last_updated_at,
        }
    }
}

const RETENTION_DAYS: i64 = 90;

pub struct LifecycleEventsBatch {
    pub events: Vec<LifecycleEvent>,
    pub retention_cutoff: PrimitiveDateTime,
}

impl LifecycleEventsBatch {
    pub fn try_from_request(
        request: api::LifecycleEventsBatchRequest,
        now: PrimitiveDateTime,
    ) -> AlertManagerResult<Self> {
        if !matches!(request.version_bump_seconds, 0 | 1) {
            return Err(report!(AlertManagerError::InvalidRequest))
                .attach_printable("version_bump_seconds must be 0 or 1");
        }
        let last_updated_at = request
            .snapshot_at
            .checked_add(Duration::seconds(request.version_bump_seconds))
            .ok_or_else(|| report!(AlertManagerError::InvalidRequest))
            .attach_printable("snapshot_at is out of range")?;
        let events = request
            .events
            .into_iter()
            .map(|event| LifecycleEvent::try_from_request(event, last_updated_at))
            .collect::<AlertManagerResult<Vec<_>>>()?;
        Ok(Self {
            events,
            retention_cutoff: now - Duration::days(RETENTION_DAYS),
        })
    }
}

impl LifecycleEvent {
    fn try_from_request(
        event: api::LifecycleEventRequest,
        last_updated_at: PrimitiveDateTime,
    ) -> AlertManagerResult<Self> {
        if event.alert_key.chars().count() != 32 {
            return Err(report!(AlertManagerError::InvalidRequest))
                .attach_printable("alert_key must contain exactly 32 characters");
        }
        if !matches!(event.state.as_str(), "firing" | "recovered") {
            return Err(report!(AlertManagerError::InvalidRequest))
                .attach_printable("state must be firing or recovered");
        }
        if event.runs < 0 || event.failed < 0 || event.total < 0 {
            return Err(report!(AlertManagerError::InvalidRequest))
                .attach_printable("lifecycle counters must not be negative");
        }
        if !event.sr.is_finite() {
            return Err(report!(AlertManagerError::InvalidRequest))
                .attach_printable("sr must be finite");
        }
        Ok(Self {
            alert_key: event.alert_key,
            detector: event.detector,
            merchant_id: event.merchant_id,
            profile_id: event.profile_id,
            state: event.state,
            first_seen: event.first_seen,
            last_seen: event.last_seen,
            recovered_at: event.recovered_at,
            runs: event.runs,
            severity: event.severity,
            sr: event.sr,
            failed: event.failed,
            total: event.total,
            connector: event.connector,
            notified_at: event.notified_at,
            ts_slack: event.ts_slack,
            sent: event.sent,
            last_updated_at,
        })
    }
}

impl From<LifecycleEvent> for api::LifecycleEventResponse {
    fn from(event: LifecycleEvent) -> Self {
        Self {
            alert_key: event.alert_key,
            detector: event.detector,
            merchant_id: event.merchant_id,
            profile_id: event.profile_id,
            state: event.state,
            first_seen: event.first_seen,
            last_seen: event.last_seen,
            recovered_at: event.recovered_at,
            runs: event.runs,
            severity: event.severity,
            sr: event.sr,
            failed: event.failed,
            total: event.total,
            connector: event.connector,
            notified_at: event.notified_at,
            ts_slack: event.ts_slack,
            sent: event.sent,
            last_updated_at: event.last_updated_at,
        }
    }
}
