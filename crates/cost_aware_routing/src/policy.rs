//! When the success-rate floor applies.

use crate::error::ValidationError;

/// Validated floor settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Policy {
    /// Floor in basis points (8_000 = 80%). Integer, so comparisons are exact.
    min_success_rate_bps: u16,
    min_samples: u64,
}

impl Policy {
    /// `min_success_rate` is a fraction in `0.0..=1.0`; `min_samples` must be at least 1.
    pub fn new(min_success_rate: f64, min_samples: u64) -> Result<Self, ValidationError> {
        if !min_success_rate.is_finite() || !(0.0..=1.0).contains(&min_success_rate) {
            return Err(ValidationError::InvalidMinSuccessRate(min_success_rate));
        }
        if min_samples == 0 {
            return Err(ValidationError::InvalidMinSamples);
        }
        Ok(Self {
            min_success_rate_bps: fraction_to_bps(min_success_rate),
            min_samples,
        })
    }

    pub fn min_success_rate_bps(&self) -> u16 {
        self.min_success_rate_bps
    }

    pub fn min_success_rate(&self) -> f64 {
        f64::from(self.min_success_rate_bps) / 10_000.0
    }

    pub fn min_samples(&self) -> u64 {
        self.min_samples
    }
}

/// Converts a fraction already checked to be within `0.0..=1.0` to basis points.
#[allow(clippy::as_conversions)] // Bounded above: the rounded value is in 0..=10_000, so it fits in u16.
fn fraction_to_bps(fraction: f64) -> u16 {
    (fraction * 10_000.0).round() as u16
}
