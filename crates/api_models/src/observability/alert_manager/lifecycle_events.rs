use common_utils::types::list::{PageOffset, PageSize};
use serde::{Deserialize, Serialize};
use time::PrimitiveDateTime;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LifecycleEventsQuery {
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    pub from: Option<PrimitiveDateTime>,
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    pub to: Option<PrimitiveDateTime>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LifecycleEventListConstraints {
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    pub from: Option<PrimitiveDateTime>,
    #[serde(default, with = "common_utils::custom_serde::iso8601::option")]
    pub to: Option<PrimitiveDateTime>,
    pub alert_key: Option<Vec<String>>,
    pub detector: Option<Vec<String>>,
    pub state: Option<Vec<String>>,
    pub merchant_id: Option<Vec<String>>,
    pub profile_id: Option<Vec<String>>,
    pub connector: Option<Vec<String>>,
    pub severity: Option<Vec<String>>,
    pub exclude_alert_key: Option<Vec<String>>,
    pub limit: Option<PageSize>,
    #[serde(default)]
    pub offset: PageOffset,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LifecycleEventRequest {
    pub alert_key: String,
    pub detector: String,
    pub merchant_id: String,
    pub profile_id: String,
    pub state: String,
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub first_seen: PrimitiveDateTime,
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub last_seen: PrimitiveDateTime,
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub recovered_at: PrimitiveDateTime,
    pub runs: i64,
    pub severity: String,
    pub sr: f64,
    pub failed: i64,
    pub total: i64,
    pub connector: String,
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub notified_at: PrimitiveDateTime,
    pub ts_slack: String,
    pub sent: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LifecycleEventsBatchRequest {
    pub events: Vec<LifecycleEventRequest>,
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub snapshot_at: PrimitiveDateTime,
    pub version_bump_seconds: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct LifecycleEventResponse {
    pub alert_key: String,
    pub detector: String,
    pub merchant_id: String,
    pub profile_id: String,
    pub state: String,
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub first_seen: PrimitiveDateTime,
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub last_seen: PrimitiveDateTime,
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub recovered_at: PrimitiveDateTime,
    pub runs: i64,
    pub severity: String,
    pub sr: f64,
    pub failed: i64,
    pub total: i64,
    pub connector: String,
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub notified_at: PrimitiveDateTime,
    pub ts_slack: String,
    pub sent: bool,
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub last_updated_at: PrimitiveDateTime,
}

#[derive(Clone, Debug, Serialize)]
pub struct LifecycleEventsListResponse {
    pub events: Vec<LifecycleEventResponse>,
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub server_time: PrimitiveDateTime,
}

#[derive(Clone, Debug, Serialize)]
pub struct LifecycleEventsPageResponse {
    pub total_count: i64,
    pub events: Vec<LifecycleEventResponse>,
    #[serde(with = "common_utils::custom_serde::iso8601")]
    pub server_time: PrimitiveDateTime,
}

#[derive(Clone, Debug, Serialize)]
pub struct LifecycleEventsBatchResponse {
    pub ok: bool,
    pub persisted: usize,
}
