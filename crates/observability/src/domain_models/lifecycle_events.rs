use diesel_models::observability::alert_manager::lifecycle_events as storage;
use time::PrimitiveDateTime;

use super::behaviour::Conversion;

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
