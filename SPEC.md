# SPEC: Cost-aware routing with a success-rate floor

Status: **approved for implementation** (review decisions in section 12). No implementation has started.
Base: Hyperswitch `v1.131.0` (`6eaaaa2f4`) + setup fix `7b6d3a078`.
Branch: `feat/cost-aware-routing`.

---

## 1. Problem and goal

Hyperswitch picks a connector (PSP) with static rules (single, priority, volume split, rule-based).
It has no notion of what a payment **costs** on each connector.

**Goal:** for each card payment, put the **cheapest eligible connector** first for the
`(card BIN, currency, amount)` of that payment. A connector whose recent success rate is known
to be below a floor must not be chosen first.

**Primary signal:** cost. **Secondary signal:** success rate, used **only when there are
enough samples** to trust it.

### Non-goals (deliberately out of scope)

- Real PSP fee schedules, FX conversion, interchange/scheme-fee modelling.
- Per-merchant fee tables through the admin API (fees come from config).
- Changing the routing algorithm API, `StaticRoutingAlgorithm`, or the dashboard.
- v2 code paths (`#[cfg(feature = "v2")]`).
- Debit/network routing (`debit_routing::perform_debit_routing` may still rewrite the list after us).

---

## 2. Where it plugs in (verified against the code)

```
POST /payments (confirm=true)
 └─ payments_operation_core                     core/payments.rs:792
     └─ choose_connector                        core/payments.rs:11860
         └─ perform_routing_for_connector_selection   :12220
             └─ decide_connector (v1)           core/payments.rs:12506
                 ├─ static / straight-through / hybrid routing   → ordered list
                 ├─ perform_eligibility_analysis_with_fallback    → final_connectors
                 ├─ ★ cost-aware re-ranking (NEW)                 ← here, before :12739
                 ├─ map to ConnectorData, set_routing_approach_in_attempt
                 └─ plan_payment_execution_after_routing
                       first() = connector charged               :12880
                       rest    = retry/fallback order (GSM retry, retry.rs)
```

**Why here:**
- The list is already filtered for eligibility (pm_filters, constraint graph, active
  connector accounts) and has the merchant's default fallback appended.
- **Re-ordering the list is the whole intervention.** `first()` becomes the charged connector
  and the rest become the retry order. Existing eligibility and retry logic are untouched.
- No change to routing algorithm types, so no serde/OpenAPI/Postgres enum migrations.

---

## 3. Architecture

```
┌──────────────────────────────── crates/cost_aware_routing (NEW, pure) ─────────┐
│  FeeTable, FeeRule, Cost       — config model + cost calculation             │
│  SuccessStats                  — counts in, rate out                          │
│  rank(candidates, txn, fees, stats, policy) -> Decision                       │
│  Decision { ordered, outcome, per_candidate: Vec<CandidateTrace> }            │
│  No I/O, no async, no Hyperswitch deps → unit tests run in seconds            │
└─────────────────────────────────────────────────────────────────────────────┘
                 ▲ called by
┌──────────────────────────────── crates/router (thin glue) ─────────────────────┐
│  core/payments/routing/cost_aware.rs                                          │
│    - builds txn input from PaymentsDslInput / BackendInput (BIN, currency,   │
│      amount, card network)                                                    │
│    - reads success stats  (SuccessStatsStore → Redis)                         │
│    - calls rank(), applies new order to final_connectors                      │
│    - writes the trace      (RoutingTraceStore → Redis)                        │
│    - logs one structured line + emits metrics                                 │
│  payment_response.rs: records success/failure per connector (SuccessStatsStore)│
│  routes: GET /payments/{payment_id}/routing-trace                             │
│  configs/settings.rs: [cost_aware_routing] settings + validation              │
└─────────────────────────────────────────────────────────────────────────────┘
```

**Storage behind traits (to keep persistent storage open):**

```rust
trait SuccessStatsStore { async fn record(..); async fn read_window(..) -> Result<Stats>; }
trait RoutingTraceStore { async fn put(..);    async fn get(..) -> Result<Option<Trace>>; }
```

For now both have a Redis implementation only. A Postgres implementation (for example a
`routing_trace` table, or a JSON column on `payment_attempt`) can be added later without touching
the algorithm or the API. The trace has a versioned schema (`"trace_version": 1`) for that reason.

---

## 4. Configuration

New section in `config/docker_compose.toml` (and `development.toml`):

```toml
[cost_aware_routing]
enabled = true
min_success_rate = 0.80      # floor, 0.0–1.0
min_samples = 20             # attempts needed before the floor applies
window_secs = 900            # success-rate window (15 min)
bucket_secs = 60             # window is made of 1-minute buckets
trace_ttl_secs = 86400       # how long a routing trace is kept in Redis

# Fee rules: cost = fixed_minor + ceil(amount_minor * bps / 10_000)
# Most specific matching rule wins: bin_prefix > card_network > currency > default.
[[cost_aware_routing.fees]]
connector = "stripe_test"
fixed_minor = 30
bps = 290                    # 2.90 %

[[cost_aware_routing.fees]]
connector = "adyen_test"
fixed_minor = 10
bps = 250

[[cost_aware_routing.fees]]
connector = "adyen_test"
currency = "INR"
card_network = "RuPay"
fixed_minor = 0
bps = 100                    # domestic RuPay is cheap on this acquirer

[[cost_aware_routing.fees]]
connector = "checkout_test"
bin_prefix = "411111"
fixed_minor = 0
bps = 150
```

The numbers are illustrative demo values, not real PSP pricing.

**Validated at startup** (fail fast with a clear message, like `payment_callback`):
`0 ≤ min_success_rate ≤ 1`, `min_samples ≥ 1`, `bucket_secs` divides `window_secs`,
`bps ≤ 10_000`, `bin_prefix` is 1–8 digits, connector names parse as `RoutableConnectors`,
no two rules with exactly the same match fields for one connector.

---

## 5. Algorithm

### Inputs
- `candidates`: ordered `final_connectors` (connector + merchant_connector_id), original index kept.
- `txn`: `amount_minor` (u64), `currency`, `card_bin` (6–8 digits, optional), `card_network` (optional).
- `fees`: fee table.
- `stats`: per connector `{ success, total }` over the window, or **Unavailable** (store error).
- `policy`: `min_success_rate`, `min_samples`.

### Steps
1. **Cost per candidate.** Pick the most specific matching rule. Compute
   `fixed + ceil(amount × bps / 10_000)` with checked integer math (u128 intermediate, no floats).
   No matching rule → **Unpriced**.
2. **Success-rate status per candidate.**
   - `total ≥ min_samples` → **Known(rate)**
   - `total < min_samples` → **Insufficient** (too little data; the floor does not apply)
   - store failed → **Unavailable** for everyone (cost-only ranking)
3. **Floor.** Known(rate) < `min_success_rate` → **BelowFloor**. Everything else → **Eligible**.
4. **Order.**
   - If **at least one** candidate is priced: Eligible sorted by priced before unpriced → cost
     ascending → Known rate descending → original index (stable, deterministic tie-break).
   - If **no** candidate is priced: Eligible candidates **keep their original order**. Cost is the
     primary signal, so success rate alone never re-sorts them.
   - In both cases, BelowFloor candidates come last, in original order, as last-resort retries.
     **The floor applies whether or not any fee rule matched.**
5. **Never drop a connector.** The output is always a permutation of the input.
   This is a tested invariant.

### Decision boundary (one sentence)
> The first connector is the cheapest one whose success rate is either unknown (fewer than
> `min_samples` attempts) or at least `min_success_rate`. Connectors below the floor are tried
> only after all others, including when no fee rule matched any connector.

### Outcomes (recorded in the trace and in metrics)

| Outcome | When | Effect on order |
|---|---|---|
| `reranked` | At least one priced eligible candidate; order changed | new order |
| `unchanged` | Ranking produced the same order | same order |
| `skipped_disabled` | `enabled = false` | same order |
| `skipped_explicit_connector` | Straight-through / pre-determined connector requested by the merchant | same order (respect explicit choice) |
| `skipped_single_candidate` | Fewer than 2 candidates | same order |
| `floor_only` | No candidate has a fee rule, and the floor moved at least one BelowFloor candidate | BelowFloor moved to the end; **all others keep original order** |
| `skipped_no_pricing` | No candidate has a fee rule, and the floor changed nothing | same order |
| `all_below_floor` | Every candidate is BelowFloor (with or without pricing) | **same order** (do not block the payment) |
| `stats_unavailable` | Stats store failed | **cost-only** ranking |
| `skipped_missing_input` | No currency / not a card payment | same order |

---

## 6. Data flow

### A. Routing (on confirm)
1. `decide_connector` produces `final_connectors` (existing code).
2. Glue builds `txn` from data already in scope (`PaymentsDslInput`, `BackendInput`:
   `card_bin`, `currency`, `amount`, `card_network`).
3. Glue reads stats for the candidates: one Redis read per candidate covering the window buckets
   (pipelined). **Time-boxed** (for example 50 ms). A timeout is treated as Unavailable.
4. `rank(...)` → `Decision`.
5. `final_connectors` is replaced with `Decision.ordered`.
6. Trace written to Redis (fire-and-forget: a failure is logged and never fails the payment).
7. One structured log line `cost_aware_routing.decision` + metrics.

### B. Success-rate feedback (on attempt completion)
In `payment_response.rs`, where the attempt status is final (next to the existing Decision Engine
score update, `:3465`):
- `Charged` / `Authorized` → success; `Failure` / `AuthorizationFailed` → failure.
  Other statuses are ignored.
- `HINCRBY` on key `cost_routing:sr:{profile_id}:{connector}:{bucket_start}`, fields `success` and
  `total`, with expiry `window_secs + bucket_secs`. Uses the existing
  `increment_fields_in_hash` + `set_expiry` in `redis_interface`.
- Fire-and-forget: a Redis error never changes the payment result.

Each **attempt** counts (a GSM retry on another connector is a separate attempt), so the rate is
per connector, not per payment.

### C. Trace read
`GET /payments/{payment_id}/routing-trace` → `RoutingTraceStore::get(merchant_id, payment_id)`.

---

## 7. Failure handling

| Failure | Behaviour | Payment affected? |
|---|---|---|
| Redis down / slow when reading stats | `stats_unavailable` → cost-only ranking | No |
| Redis down when writing stats or trace | Log a warning, count a metric | No |
| No fee rule for a connector | Unpriced → placed after priced connectors | No |
| No fee rule for **any** connector | Floor still applies: BelowFloor candidates moved to the end (`floor_only`); everything else keeps its original order. If nothing is below the floor: `skipped_no_pricing` | No |
| All connectors below floor | Keep original order (`all_below_floor`) | No; still routed |
| Missing BIN / card network | Fall back to currency or default rules | No |
| Amount × bps overflow | Checked math; on overflow treat as Unpriced and log | No |
| Invalid config | **Router refuses to start** with a clear error | Deliberate fail-fast |
| Ranker panics | Not possible by design: no `unwrap`/indexing; clippy `unwrap_used` deny in the crate | — |

**Production concern addressed visibly: PII in logs and traces.**
Only the BIN (first 6–8 digits) and the card network are used and stored, never the full PAN or
the last 4. The trace and log line are built from a dedicated struct that has no card-number field,
so a PAN cannot be logged by accident. A unit test asserts that the serialized trace contains no
PAN from the test input.

**Retry storms:** below-floor connectors are moved to the end of the list, not retried first.
The number of retries stays bounded by Hyperswitch's existing GSM retry limits.

---

## 8. API changes

**Existing APIs: no request/response schema changes.**

**New endpoint:** `GET /payments/{payment_id}/routing-trace`
- Auth: the same API-key auth as `GET /payments/{payment_id}`.
- Scoped by merchant: the key includes `merchant_id`, so one merchant cannot read another
  merchant's trace.
- `404` if no trace exists (expired, cost-aware disabled, or routed before this feature).

Example response:

```json
{
  "trace_version": 1,
  "payment_id": "pay_123",
  "decided_at": "2026-12-16T10:00:00Z",
  "outcome": "reranked",
  "input": { "amount_minor": 10000, "currency": "INR", "card_bin": "608001", "card_network": "RuPay" },
  "policy": { "min_success_rate": 0.8, "min_samples": 20, "window_secs": 900 },
  "candidates": [
    { "connector": "adyen_test",  "original_rank": 2, "final_rank": 1, "cost_minor": 100,
      "fee_rule": "connector+currency+card_network", "success_rate": null, "samples": 4,
      "sr_status": "insufficient", "status": "eligible" },
    { "connector": "stripe_test", "original_rank": 1, "final_rank": 2, "cost_minor": 320,
      "fee_rule": "default", "success_rate": 0.95, "samples": 40,
      "sr_status": "known", "status": "eligible" },
    { "connector": "checkout_test", "original_rank": 3, "final_rank": 3, "cost_minor": 150,
      "fee_rule": "bin_prefix", "success_rate": 0.40, "samples": 30,
      "sr_status": "known", "status": "below_floor" }
  ],
  "chosen_connector": "adyen_test"
}
```

**Path note:** the brief names `GET /v1/payments/{id}/routing-trace`. Hyperswitch's v1 API has no
`/v1` prefix (`/payments/{payment_id}`), so the endpoint follows the codebase convention, with no
alias (decision 1, section 12).

**Config:** new `[cost_aware_routing]` section (section 4).

**Metrics** (through the existing `router_env` metrics in `core/metrics.rs`):
- `COST_AWARE_ROUTING_DECISIONS` counter, attributes `outcome`, `chosen_connector`
- `COST_AWARE_ROUTING_LATENCY` histogram (ms)
- `COST_AWARE_ROUTING_STORE_ERRORS` counter, attribute `operation`

---

## 9. Testing strategy

| Layer | What | Command | Needs |
|---|---|---|---|
| Unit (pure crate) | Algorithm, fee matching, config validation | `cargo test -p cost_aware_routing` | Nothing; seconds |
| Glue (router) | Input mapping, trace serialization | `cargo test -p router --lib cost_aware` | Router compile |
| End-to-end demo | Real payments through dummy connectors | `make demo` | Docker |

**`make test`** runs the pure-crate tests (fast, one command).

Required cases (the scorecard asks for happy path + edge case + failure mode):

- **Happy path:** three priced connectors, no stats → cheapest first, the rest by cost.
- **Edge cases:**
  - Equal cost → higher known success rate wins, then original order.
  - Specificity: a `bin_prefix` rule beats `card_network`, which beats `currency`, which beats default.
  - Insufficient samples (`total < min_samples`) → the floor is ignored for that connector.
  - Unpriced connectors go after priced ones and keep their relative order.
  - Single candidate, zero amount, very large amount (overflow guard).
- **Failure modes:**
  - All candidates below the floor → original order, outcome `all_below_floor`.
  - Stats unavailable → cost-only order, outcome `stats_unavailable`.
  - Invalid config (bps > 10 000, floor > 1) → validation error.
- **Invariants:**
  - The output is a permutation of the input (never drops or duplicates a connector).
  - The same input gives the same output (deterministic).
  - The serialized trace never contains the PAN.

### Demo scenario (`make demo`)
Uses the built-in **dummy connectors** (no PSP credentials):
1. Create a merchant, API key and profile; attach `stripe_test`, `adyen_test` and `checkout_test`.
2. Pay with `4111111111111111` (succeeds everywhere) → routed to the **cheapest**; show the trace.
3. Warm up failures with test card `4000000000009995`, which **succeeds only on `stripe_test`**
   and fails on every other dummy connector. This pushes the cheaper connectors below the floor.
4. Pay again → routed to the cheapest connector **still above the floor**; the trace shows
   `below_floor` with the success rates.
5. Stop Redis → pay → still routed (cost-only, outcome `stats_unavailable`).

---

## 10. Build and run (findings from the risk check)

**Dummy connectors**
- Available as `phonypay`, `fauxpay`, `pretendpay`, `stripe_test`, `adyen_test`, `checkout_test`,
  `paypal_test`. Their outcome is driven by the card number (`routes/dummy_connector/utils.rs:294`).
- Compiled in only with the `dummy_connector` feature. It is in `common_default` (the default
  build) but **not** in the `release` feature set.
- The prebuilt image does have it: `POST /dummy-connector/payment` returns 400 (route exists),
  while an unknown path returns 404. `config/docker_compose.toml` has `[dummy_connector] enabled = true`.
- **Risk:** the repo `Dockerfile` builds with `--no-default-features --features release`, so an image
  built with default arguments would **lose the dummy connectors and the `retry` feature**.
  We must pass `EXTRA_FEATURES="--features dummy_connector --features retry"`.

**Build time**
- 41 workspace crates and about 1 060 dependency crates.
- The `release` profile uses `lto = true, codegen-units = 1`: slowest possible, with heavy RAM use
  at link time (Docker has 11.5 GB).
- The repo's `release-fast` profile (`lto = false, codegen-units = 16`) is meant for development;
  use it for our image.
- The `Dockerfile` does `COPY . .` then `cargo build` with no dependency caching, so **every image
  build is a full rebuild**.
- **Disk:** about 17 GB free on the Mac (down from 30 GB after the image pulls). A full Rust target
  directory can use 10–20 GB inside Docker's disk.
- **Plan:**
  - Iterate with `docker-compose-development.yml` (`cargo run`, debug build, cached target in a
    named volume, so rebuilds are incremental).
  - The pure crate is tested natively on the Mac in seconds (no `libpq`/`protoc` needed).
  - Build the reviewer image **once** at the end with `release-fast` and the extra features, push it
    to GHCR, and have `make demo` pull it, so reviewers never compile Rust.
- The first compile time is not measured yet; it will be measured and reported honestly.

---

## 11. Scope tiers (time budget: 1–2 h of focused work)

| Tier | Item |
|---|---|
| **Must** | Pure crate + tests; glue in `decide_connector`; stats recording; config + validation; structured log; `make test`; `make demo`; README; DECISIONS.md |
| **Should** | Trace endpoint `GET /payments/{id}/routing-trace` (+5 bonus) |
| **Could** | Metrics viewable in Prometheus (+5); k6 load test, 100 RPS for 60 s (+5) |
| **Won't** | Per-merchant fee API, Postgres trace store, dashboard, v2 paths |

---

## 12. Review decisions (resolved)

1. **Trace path:** `GET /payments/{payment_id}/routing-trace` only, following the Hyperswitch v1
   URL convention. No `/v1` alias.
2. **Below-floor connectors:** kept at the end of the list as last-resort retries, never dropped.
3. **Enable switch:** one global config flag, `[cost_aware_routing] enabled`. No per-profile switch.
4. **Stats scope:** success-rate counters are grouped by `profile_id + connector`.
