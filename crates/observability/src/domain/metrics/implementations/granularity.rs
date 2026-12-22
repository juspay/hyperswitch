use common_enums::observability::alert_rules::MetricGranularity;

pub trait MetricGranularityExt {
    fn seconds(&self) -> u32;
}

impl MetricGranularityExt for MetricGranularity {
    fn seconds(&self) -> u32 {
        match self {
            Self::OneMinute => 60,
            Self::FiveMinutes => 300,
            Self::FifteenMinutes => 900,
            Self::OneHour => 3600,
        }
    }
}
