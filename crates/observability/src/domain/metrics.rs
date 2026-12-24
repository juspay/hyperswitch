pub mod implementations;

use std::collections::BTreeMap;

use common_enums::observability::alert_rules::{OccurrenceReason, Severity};
use common_utils::date_time::convert_to_pdt;
use error_stack::report;
use time::{Duration, OffsetDateTime, PrimitiveDateTime};

use crate::errors::metrics::{MetricsError, MetricsResult};

pub const MAX_END_OFFSET_SECONDS: u32 = 3600;

const NO_DATA_DESCRIPTION: &str = "The metric returned no data for the judged period.";

pub type Readings = MetricsResult<Vec<MetricsResult<Reading>>>;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MetricRange {
    pub from: PrimitiveDateTime,
    pub to: PrimitiveDateTime,
}

impl MetricRange {
    pub fn between(start: PrimitiveDateTime, end: PrimitiveDateTime) -> MetricsResult<Self> {
        if end <= start {
            return Err(report!(MetricsError::InvalidTimeRange)
                .attach_printable("range end is not after its start"));
        }
        Ok(Self {
            from: start,
            to: end,
        })
    }

    fn whole_periods(&self, period_seconds: u32) -> Option<u32> {
        u32::try_from((self.to - self.from).whole_seconds())
            .ok()?
            .checked_div(period_seconds)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MetricPoint {
    pub timestamp: PrimitiveDateTime,
    pub value: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MetricSeries {
    pub points: Vec<MetricPoint>,
    pub labels: BTreeMap<String, String>,
}

impl MetricSeries {
    pub fn shifted_back_by(self, duration: Duration) -> MetricsResult<Self> {
        let points = self
            .points
            .into_iter()
            .map(|point| {
                point
                    .timestamp
                    .checked_sub(duration)
                    .map(|timestamp| MetricPoint { timestamp, ..point })
                    .ok_or_else(|| {
                        report!(MetricsError::UnexpectedResponse)
                            .attach_printable("shifted timestamp is out of range")
                    })
            })
            .collect::<MetricsResult<_>>()?;
        Ok(Self {
            points,
            labels: self.labels,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EvaluationWindow {
    pub range: MetricRange,
    pub latest_period_start: PrimitiveDateTime,
}

impl EvaluationWindow {
    pub fn new(
        now: PrimitiveDateTime,
        period_seconds: u32,
        end_offset_seconds: u32,
        lookback_seconds: u32,
    ) -> MetricsResult<Self> {
        if period_seconds == 0 || end_offset_seconds > MAX_END_OFFSET_SECONDS {
            return Err(report!(MetricsError::InvalidTimeRange)
                .attach_printable("query period or end offset is outside supported bounds"));
        }
        let period = i64::from(period_seconds);
        // The window ends on a period boundary, so it never reads a period still being filled.
        let to = now
            .assume_utc()
            .unix_timestamp()
            .checked_sub(i64::from(end_offset_seconds))
            .and_then(|settled_seconds| settled_seconds.checked_div_euclid(period))
            .and_then(|whole_periods| whole_periods.checked_mul(period))
            .and_then(|seconds| OffsetDateTime::from_unix_timestamp(seconds).ok())
            .map(convert_to_pdt);
        let from = to.and_then(|to| to.checked_sub(Duration::seconds(i64::from(lookback_seconds))));
        let latest_period_start = to.and_then(|to| to.checked_sub(Duration::seconds(period)));
        match (from, to, latest_period_start) {
            (Some(from), Some(to), Some(latest_period_start)) => Ok(Self {
                range: MetricRange { from, to },
                latest_period_start,
            }),
            _ => Err(report!(MetricsError::InvalidTimeRange)
                .attach_printable("query evaluation time range is outside supported bounds")),
        }
    }

    pub fn of_whole_periods(
        range: MetricRange,
        period_seconds: u32,
        max_periods: u32,
    ) -> MetricsResult<Self> {
        let whole_periods_seconds = range
            .whole_periods(period_seconds)
            .filter(|periods| (1..=max_periods).contains(periods))
            .and_then(|periods| periods.checked_mul(period_seconds))
            .ok_or_else(|| {
                report!(MetricsError::InvalidTimeRange)
                    .attach_printable("range covers no whole period, or more than allowed")
            })?;
        Self::new(range.to, period_seconds, 0, whole_periods_seconds)
    }

    pub fn read(&self, instance: &MetricSeries) -> MetricsResult<Reading> {
        let newest_point_from = |earliest: PrimitiveDateTime| {
            instance
                .points
                .iter()
                .filter(|point| (earliest..=self.latest_period_start).contains(&point.timestamp))
                .max_by_key(|point| point.timestamp)
        };
        let latest = newest_point_from(self.latest_period_start);
        let last_known = newest_point_from(self.range.from);
        let has_conflicting_value = last_known.is_some_and(|last_known| {
            instance.points.iter().any(|point| {
                point.timestamp == last_known.timestamp && point.value != last_known.value
            })
        });
        if has_conflicting_value {
            return Err(report!(MetricsError::UnexpectedResponse)
                .attach_printable("query returned conflicting values for one timestamp"));
        }
        Ok(Reading {
            labels: instance.labels.clone(),
            latest: latest.cloned(),
            last_known: last_known.cloned(),
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub labels: BTreeMap<String, String>,
    pub latest: Option<MetricPoint>,
    pub last_known: Option<MetricPoint>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    Breach(Breach),
    NoData { labels: BTreeMap<String, String> },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Breach {
    pub severity: Severity,
    pub reason: OccurrenceReason,
    pub current: Option<f64>,
    pub threshold: Option<f64>,
    pub description: String,
    pub labels: BTreeMap<String, String>,
}

impl Breach {
    pub fn of_missing_data(severity: Severity, labels: BTreeMap<String, String>) -> Self {
        Self {
            severity,
            reason: OccurrenceReason::NoData,
            current: None,
            threshold: None,
            description: NO_DATA_DESCRIPTION.to_owned(),
            labels,
        }
    }
}
