use api_models::observability::alert_manager::alerts_info as api;
use diesel_models::observability::alert_manager::alerts_info as storage;
use error_stack::{report, ResultExt};
use time::PrimitiveDateTime;

use super::behaviour::Conversion;
use crate::errors::alert_manager::{AlertManagerError, AlertManagerResult};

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

const SHORT_TEXT_MAX_CHARS: usize = 64;
const LONG_TEXT_MAX_CHARS: usize = 255;

impl AlertsInfo {
    fn validate(&self) -> AlertManagerResult<()> {
        required_text("name", &self.name)?;
        required_text("product", &self.product)?;
        optional_text(
            "dimensions",
            self.dimensions.as_deref(),
            LONG_TEXT_MAX_CHARS,
        )?;
        optional_text(
            "default_channel",
            self.default_channel.as_deref(),
            SHORT_TEXT_MAX_CHARS,
        )?;
        optional_text("author", self.author.as_deref(), SHORT_TEXT_MAX_CHARS)?;
        optional_text("approver", self.approver.as_deref(), SHORT_TEXT_MAX_CHARS)?;
        non_negative("period", self.period)?;
        non_negative("history_window", self.history_window)?;
        non_negative("call_period", self.call_period)
    }
}

fn required_text(field: &str, value: &str) -> AlertManagerResult<()> {
    if value.trim().is_empty() {
        return Err(report!(AlertManagerError::InvalidRequest))
            .attach_printable(format!("{field} must not be empty"));
    }
    optional_text(field, Some(value), SHORT_TEXT_MAX_CHARS)
}

fn optional_text(field: &str, value: Option<&str>, max_chars: usize) -> AlertManagerResult<()> {
    if value.is_some_and(|value| value.chars().count() > max_chars) {
        return Err(report!(AlertManagerError::InvalidRequest))
            .attach_printable(format!("{field} must be at most {max_chars} characters"));
    }
    Ok(())
}

fn non_negative(field: &str, value: Option<i32>) -> AlertManagerResult<()> {
    if value.is_some_and(|value| value < 0) {
        return Err(report!(AlertManagerError::InvalidRequest))
            .attach_printable(format!("{field} must not be negative"));
    }
    Ok(())
}

impl TryFrom<api::AlertsInfoCreateRequest> for AlertsInfo {
    type Error = error_stack::Report<AlertManagerError>;

    fn try_from(request: api::AlertsInfoCreateRequest) -> Result<Self, Self::Error> {
        let alert = Self {
            id: common_utils::generate_time_ordered_id("alert"),
            name: request.name,
            product: request.product,
            dimensions: request.dimensions,
            period: request.period,
            default_channel: request.default_channel,
            default_critical: request.default_critical,
            blacklist: request.blacklist,
            snooze: request.snooze,
            history_window: request.history_window,
            thresholds: request.thresholds,
            metadata: request.metadata,
            is_enabled: request.is_enabled,
            comments: request.comments,
            call_period: request.call_period,
            author: request.author,
            approver: request.approver,
            last_updated_at: None,
        };
        alert.validate()?;
        Ok(alert)
    }
}

impl From<AlertsInfo> for api::AlertsInfoResponse {
    fn from(alert: AlertsInfo) -> Self {
        Self {
            id: alert.id,
            name: alert.name,
            product: alert.product,
            dimensions: alert.dimensions,
            period: alert.period,
            default_channel: alert.default_channel,
            default_critical: alert.default_critical,
            blacklist: alert.blacklist,
            snooze: alert.snooze,
            history_window: alert.history_window,
            thresholds: alert.thresholds,
            metadata: alert.metadata,
            is_enabled: alert.is_enabled,
            comments: alert.comments,
            call_period: alert.call_period,
            author: alert.author,
            approver: alert.approver,
            last_updated_at: alert.last_updated_at,
        }
    }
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
