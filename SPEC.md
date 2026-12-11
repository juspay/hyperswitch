# SPEC — Time-of-day failover (maintenance windows)

Status: DRAFT, awaiting user approval. No code until approved.

## 1. Problem

PSPs publish scheduled maintenance windows. Hyperswitch only reacts after failures (elimination / retries), so payments routed to a connector right as it goes down time out first. We want routing to **proactively avoid a connector during its maintenance window, and starting a configurable buffer before it begins**.

## 2. Behaviour

After Hyperswitch computes its final ordered connector list (static routing + eligibility + fallback), apply the maintenance rule:

1. For each connector in the list, compute status at `now` (UTC, read inside the rule via `Utc::now()`, D19):
   - `in_window`: `start <= now_local < end`
   - `preempt`: `start - preempt_buffer <= now_local < start`
   - `available`: otherwise, or the connector has no configured windows
2. Output order = `available` connectors (original relative order) followed by `in_window`/`preempt` connectors (original relative order). **Demote, don't drop.**
3. If no connector is `available`, the output equals the input order and `all_in_maintenance = true` is set in the trace (D7).
4. Never returns an error on the payment path. Disabled config or empty list = no-op.

Decision boundary: `[start - buffer, end)` in the window's local timezone. Start inclusive, end exclusive.

## 3. Config (router TOML, D5/D6)

```toml
[maintenance_windows]
enabled = true
default_preempt_minutes = 5

[[maintenance_windows.connectors.stripe]]
days = ["sat"]            # day the window STARTS on
start = "23:30"
end = "01:30"             # end <= start  => crosses midnight into next day
timezone = "Asia/Kolkata" # IANA
preempt_minutes = 10      # optional, overrides default
```

Keyed by connector name (D15). Multiple windows per connector, multiple days per window (D16). `days` = the day the window starts (D12). Default buffer 5 min (D11). Invalid config fails startup (D13).

## 4. Decision trace (observability)

One structured `logger::info!` line (`maintenance_routing_decision`) when the order changed or all connectors are blocked; DEBUG otherwise (D21):
`payment_id, now_utc, original_order, final_order, chosen_connector, all_in_maintenance, per-connector {status, matched_window, window_tz}`.
No PII: the rule reads no card, IP, or device data, and the trace logs none.

## 5. Edge cases (must have tests)

| #   | Case                                                                                   | Expected                                    |
| --- | -------------------------------------------------------------------------------------- | ------------------------------------------- |
| E1  | now exactly `start`                                                                  | in_window                                   |
| E2  | now exactly `end`                                                                    | available                                   |
| E3  | now exactly `start - buffer`                                                         | preempt                                     |
| E4  | Window crosses midnight (sat 23:30 → sun 01:30), now sun 00:30                        | in_window                                   |
| E5  | Same window, now sat 00:30 (before start, same day)                                    | available                                   |
| E6  | Preempt buffer crosses midnight backwards (window mon 00:05, buffer 10, now sun 23:58) | preempt                                     |
| E7  | Timezone: window IST, now given in UTC                                                 | correct conversion                          |
| E8  | DST transition (window in a DST zone, e.g. America/New_York, on switch day)            | no panic; follows the local wall clock      |
| E9  | Connector with no windows                                                              | available, order kept                       |
| E10 | All connectors in maintenance                                                          | original order, `all_in_maintenance=true` |
| E11 | Multiple windows on one connector, one matches                                         | demoted                                     |
| E12 | `enabled=false`                                                                      | no-op                                       |
| E13 | Empty connector list                                                                   | no-op, no panic                             |
| E14 | Invalid config (bad tz, bad HH:MM, start==end, unknown day)                            | startup validation error                    |

Happy path: H1 — top connector in window → second connector chosen first, trace shows why.
Failure mode: F1 — all blocked → degrade to original order (E10); F2 — invalid config caught at startup, not on the payment path (E14).

## 6. Code shape

- Module inside router routing code, following existing patterns (D17), using `RoutableConnectorChoice` directly (D20).
- Config struct in router settings, validated at startup (D13); absent section = off (D14).
- Public fn reads `Utc::now()` itself; a private inner fn takes `now` for boundary tests (D19).
- Call site: right after `perform_eligibility_analysis_with_fallback` in `route_connector_v1`, both call sites (D18).
- Tests: unit tests in the module (all of section 5); `make test-routing` → `cargo test -p router maintenance_window` (D22). The first build is slow.

## 7. Demo

`make demo`: pulls the prebuilt fork image (D8), starts compose with a demo config that puts connector A in maintenance "now" (and connector B outside any window), creates a merchant + 2 connector accounts, sends a payment, and prints the routed connector + trace log line.

## 8. Out of scope (candidates for "another 4 hours")

Per-merchant/profile windows via API, hot reload, ad-hoc one-off windows, metrics, routing-trace endpoint, load test (bonus items, separate approval).

## 9. Open questions

All resolved: D9–D23 in `docs/decision-log.md`. `dummy_connector` is a default router feature and `config/docker_compose.toml` has a `[dummy_connector]` section; demo plumbing gets verified in the implementation plan.
