# Implementation plan — maintenance-window routing

Status: DRAFT, awaiting approval. Implements SPEC.md. Each step ends with a review gate.

## Spec correction found while planning

D18 named two call sites "after `perform_eligibility_analysis_with_fallback` in `route_connector_v1`". Verified in code:
- `payments.rs:~13984` is `route_connector_v2_for_payments` (v2 API, `#[cfg(feature = "v2")]`).
- `payments.rs:~14109` is payouts routing.
- The **v1 payments** path is `decide_connector` (`payments.rs:12735`): it computes `final_connectors` (~line 12921) after straight-through / static / dynamic routing + eligibility, then calls `core_routing::log_connectors("eligibility", &final_connectors)`.

Decided (D18a): **one hook in `decide_connector`, right before `log_connectors("eligibility", ...)`.** v2 and payouts out of scope. It also covers straight-through lists, demote only (D24). Timezones via `chrono` + `chrono-tz` added to router (D25).

## Steps

### S1 — Config types + startup validation
- `crates/router/src/configs/settings.rs`: add `maintenance_windows: MaintenanceWindowsConfig` to `Settings` with `#[serde(default)]` (absent = off, D14).
  ```rust
  pub struct MaintenanceWindowsConfig { enabled: bool, default_preempt_minutes: u16 /*5*/, connectors: HashMap<RoutableConnectors, Vec<MaintenanceWindow>> }
  pub struct MaintenanceWindow { days: Vec<Weekday>, start: Time, end: Time, timezone: Tz, preempt_minutes: Option<u16> }
  ```
  Day, time, timezone and connector name parse through serde, so bad values already fail at config load (D13, D15). Keying by `RoutableConnectors` rejects unknown connector names.
- `crates/router/src/configs/validations.rs`: `MaintenanceWindowsConfig::validate()` rejects `start == end` and empty `days`; called from `Settings::validate()` (existing pattern, settings.rs:1636).
- Add the section (commented example, `enabled = false`) to `config/config.example.toml`.

### S2 — Tests first (failing)
- `crates/router/src/core/payments/routing/tests/maintenance_window.rs`, registered in `routing/tests.rs` (existing pattern, same as `preferred_connectors.rs`).
- Tests for every row of SPEC §5: E1–E13 against `apply_at(...)`, E14 against `validate()`/deserialize. Plus H1 (happy path) and F1 (all blocked).
- Module stub with `todo!()` bodies so the tests compile and fail. **Commit: "test: failing tests for maintenance-window routing".** Review gate.

### S3 — Decision logic
- `crates/router/src/core/payments/routing/maintenance_window.rs`:
  - `fn status_at(window, now_utc, default_buffer) -> WindowStatus { Available | Preempt | InWindow }`: convert `now` to the window tz; check the candidate start (today and yesterday, for midnight-crossing windows), `[start - buffer, start)` → Preempt, `[start, end)` → InWindow.
  - `pub fn apply_maintenance_windows(connectors, cfg) -> (Vec<RoutableConnectorChoice>, MaintenanceTrace)` → calls `apply_at` with the clock from `now_unix_timestamp()` (D19, D19a).
  - `fn apply_at(...)`: stable partition, available first then demoted (D9); all blocked → input order + `all_in_maintenance` (D7); disabled/empty → no-op.
- Tests go green. Review gate.

### S4 — Hook + decision trace
- `decide_connector`: if `state.conf.maintenance_windows.enabled`, reorder `final_connectors` and log `maintenance_routing_decision` with `logger::info!` when the order changed or all connectors are blocked, `debug!` otherwise (D21). Fields: payment_id, now_utc, original_order, final_order, chosen_connector, all_in_maintenance, per-connector status + matched window. No card/IP/device data.
- `cargo clippy -p router` + `cargo fmt`. Review gate.

### S5 — Demo (runs in parallel with S6 once S4 compiles)
- `config/docker_compose.toml`: enable the feature with a window that covers "now" for `stripe_test` (all days 00:00–23:59; the 5-min preempt of the next day's window covers 23:59–00:00), and no windows for `paypal_test`.
- `docker-compose.demo.yml` override: `hyperswitch-server.image` → fork image (D8).
- `scripts/demo.sh` + `make demo`: compose up → wait for /health → create merchant, API key, two dummy connector accounts (`stripe_test` first so it heads the default fallback order) → create + confirm a payment with a test card → print `connector` from the response (expected `paypal_test`) and grep the router logs for `maintenance_routing_decision`.
- `make test-routing` → `cargo test -p router --lib --features email maintenance_window` (D22a).
- curl collection in README (same requests as the script).

### S6 — Prebuilt image (D8)
- The user builds locally and pushes (D26): Claude provides the exact commands (`docker build -t ghcr.io/<user>/hyperswitch-router:maintenance-window .`, `docker login ghcr.io`, `docker push`), and `docker-compose.demo.yml` references that tag. The user enters the GHCR token; Claude never handles it. Make the package public in GitHub settings.

### S7 — Docs
- README "Quick start" section (clone → `make demo` → expected output), `DECISIONS.md` (≤1 page, condensed from the decision log), time spent.

### Later, each needs approval
Bonus: `GET /v1/payments/{id}/routing-trace`, per-connector metrics, load test.

## Parallelism
- S1+S2 by one agent (same files). S5 script + S6 image pipeline by two parallel agents after S4 compiles. S7 at the end.
- Models: planning on Opus, implementation agents on Sonnet (CLAUDE.md §3).

## Risks
- `cargo test -p router` first build is slow (D17). Mitigation: README states the expected time; build once early in S2.
- Dummy connectors behind `dummy_connector`: default feature + `[dummy_connector] enabled = true` in docker_compose.toml. The exact MCA create payload gets verified in S5.
- Windows dev machine: shell scripts run via Git Bash / WSL; the README states this.
