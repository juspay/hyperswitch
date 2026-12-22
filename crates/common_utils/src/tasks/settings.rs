//! Configuration for background-task supervision defaults.

use std::time::Duration;

/// Process-wide defaults for supervised background tasks, deserialized from the
/// `[background_tasks]` section of each binary's configuration.
///
/// Individual tasks may override these at registration time via [`RestartConfig`].
#[derive(Clone, Debug, serde::Deserialize)]
#[serde(default)]
pub struct SupervisorSettings {
    /// Delay before the first restart of a failed task; doubles on each
    /// consecutive failure.
    pub backoff_base_ms: u64,
    /// Upper bound on the restart backoff delay.
    pub backoff_max_ms: u64,
    /// Consecutive failures tolerated before a task is declared unhealthy and
    /// its escalation action runs.
    pub max_consecutive_failures: u32,
    /// Continuous uptime after which a task's consecutive-failure counter
    /// resets, so a slow failure leak never accumulates into an escalation.
    pub stable_run_threshold_secs: u64,
}

impl Default for SupervisorSettings {
    fn default() -> Self {
        Self {
            backoff_base_ms: 500,
            backoff_max_ms: 60_000,
            max_consecutive_failures: 5,
            stable_run_threshold_secs: 60,
        }
    }
}

impl SupervisorSettings {
    /// Validates the settings, stating the failure mode each rule prevents.
    ///
    /// # Errors
    ///
    /// Returns a message describing the invalid field and why the value is
    /// rejected.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.backoff_base_ms == 0 {
            return Err(
                "background_tasks.backoff_base_ms must be non-zero: a zero base would \
                        restart a failing task in a tight loop",
            );
        }
        if self.backoff_max_ms < self.backoff_base_ms {
            return Err("background_tasks.backoff_max_ms must not be smaller than \
                        backoff_base_ms: the cap would silently lower every delay");
        }
        if self.max_consecutive_failures == 0 {
            return Err(
                "background_tasks.max_consecutive_failures must be non-zero: a zero \
                        budget would declare every task unhealthy on its first failure",
            );
        }
        if self.stable_run_threshold_secs == 0 {
            return Err(
                "background_tasks.stable_run_threshold_secs must be non-zero: a zero \
                        threshold would reset the failure counter immediately and defeat \
                        escalation",
            );
        }
        Ok(())
    }

    pub(crate) fn backoff_base(&self) -> Duration {
        Duration::from_millis(self.backoff_base_ms)
    }

    pub(crate) fn backoff_max(&self) -> Duration {
        Duration::from_millis(self.backoff_max_ms)
    }

    pub(crate) fn stable_run_threshold(&self) -> Duration {
        Duration::from_secs(self.stable_run_threshold_secs)
    }
}

/// What the supervisor does once a task's restart budget is exhausted (or, for
/// one-shot tasks, as soon as the task exits).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EscalationAction {
    /// The task is load-bearing for the whole process: initiate a graceful
    /// process shutdown so the orchestrator replaces the instance.
    ShutdownProcess,
    /// Mark the task unhealthy and emit metrics; the process keeps running.
    ReportOnly,
}

/// Restart budget for a task registered with
/// [`TaskRegistry::spawn_restarting`](super::TaskRegistry::spawn_restarting).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestartLimit {
    /// Up to this many consecutive failures before the escalation action runs.
    Limited(u32),
    /// Never stop restarting; backoff still applies between attempts.
    Unlimited,
}

/// Per-task override of the [`SupervisorSettings`] defaults, declared at
/// registration time. `None` fields inherit the defaults.
#[derive(Clone, Copy, Debug)]
pub struct RestartConfig {
    /// Overrides [`SupervisorSettings::backoff_base_ms`].
    pub backoff_base: Option<Duration>,
    /// Overrides [`SupervisorSettings::backoff_max_ms`].
    pub backoff_max: Option<Duration>,
    /// Overrides [`SupervisorSettings::max_consecutive_failures`], or lifts the
    /// limit entirely.
    pub restart_limit: Option<RestartLimit>,
    /// What happens once the restart budget is exhausted.
    pub escalation: EscalationAction,
}

impl Default for RestartConfig {
    fn default() -> Self {
        Self {
            backoff_base: None,
            backoff_max: None,
            restart_limit: None,
            escalation: EscalationAction::ReportOnly,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_settings_are_valid() {
        assert!(SupervisorSettings::default().validate().is_ok());
    }

    #[test]
    fn zero_backoff_base_is_rejected() {
        let settings = SupervisorSettings {
            backoff_base_ms: 0,
            ..Default::default()
        };
        assert!(settings.validate().is_err());
    }

    #[test]
    fn max_below_base_is_rejected() {
        let settings = SupervisorSettings {
            backoff_base_ms: 1_000,
            backoff_max_ms: 500,
            ..Default::default()
        };
        assert!(settings.validate().is_err());
    }
}
