#![allow(
    clippy::panic,
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::indexing_slicing
)]

//! Tests for the public API, grouped by concern. Run: `cargo test -p cost_aware_routing`.

mod config;
mod fees;
mod pii;
mod ranking;
mod support;
