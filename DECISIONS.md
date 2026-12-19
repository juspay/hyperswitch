# DECISIONS

Full running log with every decision, its origin and its why: [docs/decision-log.md](docs/decision-log.md).

## What I built

**Maintenance-window failover** for v1 payment routing. Router config (`[maintenance_windows]`) lists
weekly windows per connector (days, start, end, IANA timezone, optional preempt buffer). After
Hyperswitch's own routing and eligibility in `decide_connector`, any connector that is in a window,
or within `preempt_minutes` (default 5) of one, is moved to the end of the list. The payment goes to
a healthy connector before the first timeout instead of after it.

- Config-driven, no connector or currency is hardcoded. Bad config fails router startup with a named error.
- Demote, never remove: if every connector is in maintenance the original order is kept and the trace says so. The rule never fails a payment.
- Handles windows across midnight, DST (chrono-tz), several windows per connector, half-open `[start, end)`.
- Decision trace: one INFO log `maintenance_routing_decision` with payment id, UTC time, original and final order, chosen connector and per-connector status. No card, IP or device data from our code (PII, CLAUDE.md §6).
- 19 unit tests (happy path, edge cases E1–E14, failure modes); `make test-routing`. `make demo` runs a real payment end to end.

## What I skipped, and why

- v2 payments and payouts: one hook in the v1 `/payments` path keeps the change small (D18a).
- Per-merchant windows in the database or API: static router config was enough to prove the rule (D5).
- Bonus items (routing-trace endpoint, metrics, load test): core first; each needs separate approval.
- Health-based detection: windows are announced in advance; detection is another routing feature.

## What is broken or hacky

- Upstream local setup was broken in five places; `docker-compose.demo.yml` and `scripts/demo.sh` work around them without touching upstream files (D36).
- Hyperswitch's request span adds `http.client_ip` to every log line, including ours. That is upstream logging, but the line does contain the IP.
- No automated test for the hook inside `decide_connector`; the demo is the end-to-end check.
- `cargo clippy --tests` on the router crashes (upstream clippy ICE, reproduced without our code, D32).
- `make test-routing` needs ~16 GB for Docker on the first build; I ran the tests with cargo in WSL.
- Native Windows cargo can't fetch a git dependency (path with a trailing space): build on Linux/WSL.

## With another 4 hours

1. Integration test that calls `decide_connector` with a fixed clock.
2. Per-merchant windows via the configs API, so ops can add a window without a redeploy.
3. Prometheus counter per connector and status, and the routing-trace endpoint.
4. Fix the upstream setup bugs at the source and send them upstream.

Time spent: _fill in_.
