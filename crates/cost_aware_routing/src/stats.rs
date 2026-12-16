//! Success-rate counts per connector, as read from the stats store for the current window.

use std::{cmp::Ordering, collections::HashMap};

use serde::{Deserialize, Serialize};

use crate::{error::ValidationError, types::ConnectorName};

/// Attempts that succeeded, out of all completed attempts, in the window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SuccessStats {
    success: u64,
    total: u64,
}

impl SuccessStats {
    pub fn new(success: u64, total: u64) -> Result<Self, ValidationError> {
        if success > total {
            return Err(ValidationError::InvalidStats { success, total });
        }
        Ok(Self { success, total })
    }

    pub fn success(&self) -> u64 {
        self.success
    }

    pub fn total(&self) -> u64 {
        self.total
    }

    /// `true` if the rate is strictly below `floor_bps` (basis points, 10_000 = 100%).
    /// Exact integer comparison: `success / total < floor / 10_000`.
    pub(crate) fn is_below(&self, floor_bps: u16) -> bool {
        u128::from(self.success) * 10_000 < u128::from(floor_bps) * u128::from(self.total)
    }

    /// Exact comparison of two rates by cross-multiplication. `Greater` means `self` is higher.
    pub(crate) fn cmp_rate(&self, other: &Self) -> Ordering {
        (u128::from(self.success) * u128::from(other.total))
            .cmp(&(u128::from(other.success) * u128::from(self.total)))
    }

    /// Rate rounded down to 0.01%, for display only. `None` when there are no attempts.
    pub fn rate(&self) -> Option<f64> {
        if self.total == 0 {
            return None;
        }
        let bps = u128::from(self.success) * 10_000 / u128::from(self.total);
        u16::try_from(bps).ok().map(|bps| f64::from(bps) / 10_000.0)
    }
}

/// Stats for the candidates, or a marker that the store could not be read.
#[derive(Debug, Clone)]
pub enum StatsSnapshot {
    /// Counts per connector. A connector with no entry has had no attempts in the window.
    Available(HashMap<ConnectorName, SuccessStats>),
    /// The store failed or timed out. Ranking falls back to cost only.
    Unavailable,
}
