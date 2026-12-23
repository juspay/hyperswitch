use api_models::observability::alert_rules as api;
use common_enums::observability::alert_rules::AlertRuleStatus;
use common_types::observability::alert_rules::{AlertConfiguration, AlertRuleConfig};
use diesel_models::observability::alert_rules as storage;
use error_stack::{report, ResultExt};
use time::{Duration, PrimitiveDateTime};

use super::behaviour::Conversion;
use crate::{
    domain::metrics::{
        implementations::rule_config::AlertRuleConfigExt, EvaluationWindow, MetricPoint,
        MetricSeries,
    },
    errors::alert_rules::{AlertRulesError, AlertRulesResult},
    settings::metrics::MetricsSettings,
};

pub const MAX_ID_LENGTH: usize = 64;
pub const MAX_NAME_LENGTH: usize = 255;
// Loki refuses more than 11,000 points per series, and CloudWatch keeps one-minute data for 15 days.
pub const MAX_DATAPOINTS_PER_SERIES: u32 = 10_000;

#[derive(Clone, Debug, PartialEq)]
pub struct StoredAlertRule {
    pub id: String,
    pub name: String,
    pub status: AlertRuleStatus,
    pub config: AlertRuleConfig,
    pub next_run_at: PrimitiveDateTime,
    pub created_at: PrimitiveDateTime,
    pub last_modified_at: PrimitiveDateTime,
}

impl Conversion for StoredAlertRule {
    type DstType = storage::AlertRule;
    type NewDstType = storage::AlertRuleNew;

    fn convert(self) -> Self::DstType {
        storage::AlertRule {
            id: self.id,
            name: self.name,
            status: self.status,
            alerts_configuration: AlertConfiguration::V1(self.config),
            next_run_at: self.next_run_at,
            created_at: self.created_at,
            last_modified_at: self.last_modified_at,
        }
    }

    fn construct_new(self) -> Self::NewDstType {
        storage::AlertRuleNew {
            id: self.id,
            name: self.name,
            status: self.status,
            alerts_configuration: AlertConfiguration::V1(self.config),
            next_run_at: self.next_run_at,
            created_at: self.created_at,
            last_modified_at: self.last_modified_at,
        }
    }

    fn convert_back(item: Self::DstType) -> Self {
        let AlertConfiguration::V1(config) = item.alerts_configuration;
        Self {
            id: item.id,
            name: item.name,
            status: item.status,
            config,
            next_run_at: item.next_run_at,
            created_at: item.created_at,
            last_modified_at: item.last_modified_at,
        }
    }
}

impl StoredAlertRule {
    pub fn try_from_create_request(
        request: api::AlertRuleCreateRequest,
        settings: &MetricsSettings,
        now: PrimitiveDateTime,
    ) -> AlertRulesResult<Self> {
        let is_id_character =
            |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_';
        let has_valid_id = (1..=MAX_ID_LENGTH).contains(&request.id.len())
            && request.id.chars().all(is_id_character)
            && !request.id.starts_with(['-', '_']);
        if !has_valid_id {
            return Err(report!(AlertRulesError::InvalidId));
        }
        let name = request.name.trim().to_owned();
        if !(1..=MAX_NAME_LENGTH).contains(&name.chars().count()) {
            return Err(report!(AlertRulesError::InvalidName));
        }
        request.alerts_configuration.validate(settings)?;
        Ok(Self {
            id: request.id,
            name,
            status: request.status,
            config: request.alerts_configuration,
            next_run_at: now,
            created_at: now,
            last_modified_at: now,
        })
    }

    // Runs land on multiples of the interval, so the schedule does not drift with the caller's
    // timing, and the next one is always after `now`.
    pub fn next_run_after(&self, now: PrimitiveDateTime) -> PrimitiveDateTime {
        let interval = i64::from(self.config.interval_seconds);
        let seconds_now = now.assume_utc().unix_timestamp();
        let seconds_into_interval = seconds_now.checked_rem_euclid(interval).unwrap_or(0);
        let seconds_until_next_interval = interval.saturating_sub(seconds_into_interval);
        let start_of_this_second = now.replace_nanosecond(0).unwrap_or(now);
        start_of_this_second.saturating_add(Duration::seconds(seconds_until_next_interval))
    }

    pub fn datapoints_window(
        &self,
        request: api::AlertRuleDatapointsConstraints,
        now: PrimitiveDateTime,
    ) -> AlertRulesResult<EvaluationWindow> {
        let period_seconds = self.config.query.period();
        let range_seconds = u32::try_from((request.end_time - request.start_time).whole_seconds())
            .ok()
            .filter(|seconds| *seconds > 0)
            .ok_or_else(|| report!(AlertRulesError::InvalidTimeRange))?;
        if request.end_time > now {
            return Err(report!(AlertRulesError::EndTimeInFuture));
        }
        if range_seconds
            .checked_div(period_seconds)
            .unwrap_or(u32::MAX)
            > MAX_DATAPOINTS_PER_SERIES
        {
            return Err(report!(AlertRulesError::TimeRangeTooLong));
        }
        EvaluationWindow::new(request.end_time, period_seconds, 0, range_seconds)
            .change_context(AlertRulesError::InvalidTimeRange)
    }

    pub fn try_update_from_request(
        request: api::AlertRuleUpdateRequest,
        settings: &MetricsSettings,
    ) -> AlertRulesResult<storage::AlertRuleUpdate> {
        let name = request.name.trim().to_owned();
        if !(1..=MAX_NAME_LENGTH).contains(&name.chars().count()) {
            return Err(report!(AlertRulesError::InvalidName));
        }
        request.alerts_configuration.validate(settings)?;
        Ok(storage::AlertRuleUpdate::DefinitionUpdate {
            name,
            status: request.status,
            alerts_configuration: AlertConfiguration::V1(request.alerts_configuration),
        })
    }
}

impl From<StoredAlertRule> for api::AlertRuleResponse {
    fn from(rule: StoredAlertRule) -> Self {
        Self {
            id: rule.id,
            name: rule.name,
            status: rule.status,
            alerts_configuration: rule.config,
            next_run_at: rule.next_run_at,
            created_at: rule.created_at,
            last_modified_at: rule.last_modified_at,
        }
    }
}

impl From<MetricSeries> for api::AlertRuleSeries {
    fn from(series: MetricSeries) -> Self {
        Self {
            labels: series.labels,
            points: series.points.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<MetricPoint> for api::AlertRulePoint {
    fn from(point: MetricPoint) -> Self {
        Self {
            timestamp: point.timestamp,
            value: point.value,
        }
    }
}
