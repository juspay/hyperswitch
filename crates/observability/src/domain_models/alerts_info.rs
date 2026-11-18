use diesel_models::observability::alert_manager::alerts_info as storage;
use time::PrimitiveDateTime;

use super::behaviour::Conversion;

#[derive(Clone, Debug)]
pub struct AlertsInfo {
    pub id: String,
    pub name: String,
    pub product: String,
    pub dimensions: Option<String>,
    pub period: Option<i32>,
    pub default_channel: Option<String>,
    pub default_critical: Option<bool>,
    pub blacklist: Option<serde_json::Value>,
    pub snooze: Option<serde_json::Value>,
    pub history_window: Option<i32>,
    pub thresholds: Option<serde_json::Value>,
    pub metadata: Option<serde_json::Value>,
    pub is_enabled: Option<bool>,
    pub comments: Option<serde_json::Value>,
    pub call_period: Option<i32>,
    pub author: Option<String>,
    pub approver: Option<String>,
    pub last_updated_at: Option<PrimitiveDateTime>,
}

impl Conversion for AlertsInfo {
    type DstType = storage::AlertsInfo;
    type NewDstType = storage::AlertsInfoNew;

    fn convert(self) -> Self::DstType {
        storage::AlertsInfo {
            id: self.id,
            name: self.name,
            product: self.product,
            dimensions: self.dimensions,
            period: self.period,
            default_channel: self.default_channel,
            default_critical: self.default_critical,
            blacklist: self.blacklist,
            snooze: self.snooze,
            history_window: self.history_window,
            thresholds: self.thresholds,
            metadata: self.metadata,
            is_enabled: self.is_enabled,
            comments: self.comments,
            call_period: self.call_period,
            author: self.author,
            approver: self.approver,
            last_updated_at: self.last_updated_at,
        }
    }

    fn construct_new(self) -> Self::NewDstType {
        storage::AlertsInfoNew {
            id: self.id,
            name: self.name,
            product: self.product,
            dimensions: self.dimensions,
            period: self.period,
            default_channel: self.default_channel,
            default_critical: self.default_critical,
            blacklist: self.blacklist,
            snooze: self.snooze,
            history_window: self.history_window,
            thresholds: self.thresholds,
            metadata: self.metadata,
            is_enabled: self.is_enabled,
            comments: self.comments,
            call_period: self.call_period,
            author: self.author,
            approver: self.approver,
        }
    }

    fn convert_back(item: Self::DstType) -> Self {
        Self {
            id: item.id,
            name: item.name,
            product: item.product,
            dimensions: item.dimensions,
            period: item.period,
            default_channel: item.default_channel,
            default_critical: item.default_critical,
            blacklist: item.blacklist,
            snooze: item.snooze,
            history_window: item.history_window,
            thresholds: item.thresholds,
            metadata: item.metadata,
            is_enabled: item.is_enabled,
            comments: item.comments,
            call_period: item.call_period,
            author: item.author,
            approver: item.approver,
            last_updated_at: item.last_updated_at,
        }
    }
}
