//! Metrics emitted by the background-task supervision layer.
//!
//! These are recorded from the supervisor's event listener (and from
//! [`spawn_detached`](super::spawn_detached)); they are the fleet-wide signal
//! for background-task health — OpenTelemetry resource attributes carry the pod
//! identity, so per-task state is queryable per pod without a health endpoint.

use router_env::{counter_metric, gauge_metric, global_meter};

global_meter!(GLOBAL_METER, "ROUTER_API");

// One increment per scheduled restart of a supervised task, labelled with the
// task name and the failure `reason` (`returned` / `errored` / `panicked` /
// `stop_timed_out`).
counter_metric!(BACKGROUND_TASK_RESTARTS, GLOBAL_METER);

// One increment per exhausted restart budget, labelled with the task name and
// the `action` taken (`shutdown_process` / `report_only`).
counter_metric!(BACKGROUND_TASK_ESCALATIONS, GLOBAL_METER);

// 1 while a task's current run is up, 0 from the moment a run exits until the
// next run starts. Labelled with the task name.
gauge_metric!(BACKGROUND_TASK_UP, GLOBAL_METER);

// Spawns of request-scoped fire-and-forget work through `spawn_detached`,
// labelled with the task name; the panic counter is the paired failure signal.
counter_metric!(DETACHED_TASK_SPAWNS, GLOBAL_METER);
counter_metric!(DETACHED_TASK_PANICS, GLOBAL_METER);
