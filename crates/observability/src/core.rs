//! Per-request logic: what happens between deserializing a request and serializing a response.
//!
//! Split from [`crate::routes`] on the router's own lines — `core` decides, `routes` exposes. A
//! handler's job is to deserialize, call in here, and serialize the result.
//!
//! Distinct from [`crate::domain`], which holds the traits and the types they exchange: `domain`
//! says what delivering an alert *is*, `core` says what one HTTP request does about it.

pub mod alert_evaluation;
pub mod alert_occurrence;
pub mod alert_rules;
pub mod alerts_info;
pub mod blacklist;
pub mod dictionary;
pub mod lifecycle_events;
pub mod metadata;
pub mod monitoring;
pub mod notifier;
pub mod response;
pub mod router_client;
pub mod rule_toggles;
pub mod thresholds;
