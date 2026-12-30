//! Metrics recorded by the supervisor's event listener — the fleet-wide signal
//! for background-task health. OpenTelemetry resource attributes carry the pod
//! identity, so per-task state is queryable per pod without a health endpoint.

use router_env::{counter_metric, gauge_metric, global_meter};

global_meter!(GLOBAL_METER, "ROUTER_API");

// Per scheduled restart; attrs `task` and `reason` (`returned` / `errored` /
// `panicked` / `stop_timed_out`).
counter_metric!(BACKGROUND_TASK_RESTARTS, GLOBAL_METER);

// Per task death; attrs `task` and `action` (`shutdown_process` /
// `report_only`).
counter_metric!(BACKGROUND_TASK_ESCALATIONS, GLOBAL_METER);

// 1 while a run is up, 0 from its exit until the next starts; attr `task`.
gauge_metric!(BACKGROUND_TASK_UP, GLOBAL_METER);
