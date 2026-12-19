# CLAUDE.md — Techdome take-home: custom routing on Hyperswitch

Fork of Juspay Hyperswitch (Rust). Goal: add ONE non-trivial, measurable custom routing rule.
Source of truth for scope: `sde-takehome-assignment 1.pdf`. When in doubt, the brief wins.

## 1. Workflow gates (hard rules)

1. **Spec before code.** Write `SPEC.md` (behaviour, inputs, decision boundary, failure modes, edge cases, test list) and commit it BEFORE any implementation commit.
2. **No implementation until the user reviews and approves.** Applies to spec, plan, tests and code. Present, then wait. "Approved" must be explicit.
3. **Clarify first.** Ask every open question before implementing. Do not guess on scope, config shape, or behaviour.
4. **Tests first.** Write failing tests from the approved spec, get them approved, then implement until green.
5. **Not happy path only.** Every spec and plan lists edge cases and failure modes explicitly. Tests cover at minimum: one happy path, one edge case, one failure mode (graceful degradation).
6. **Pick one logic, go deep.** No second routing feature. Depth over surface area.

## 2. Decision log (`DECISIONS.md`)

- Record EVERY decision (scope, design, tooling, what was skipped), each with a **Why**.
- Tag each with origin: `[Claude default]` (suggested by Claude, accepted as-is) or `[Changed by user]`.
- When the user changes or overrides a decision: **ask the user for the why explicitly. Never write a why on the user's behalf.** Record their words.
- No decision is recorded without a why. If a why is missing, ask before writing.
- Final `DECISIONS.md` submitted must be ≤1 page and cover: what was built, what was skipped and why, what's broken/hacky, what I'd do with another 4 hours. Keep the full running log in `docs/decision-log.md` if it outgrows one page.

## 3. Models and parallelism

- Planning (main session, Plan agent): **Opus, low effort**.
- Implementation and all sub-agents (Explore, general-purpose, etc.): **Sonnet, medium effort**.
- Use parallel tool calls and parallel sub-agents wherever tasks are independent. Never serialize independent reads, searches, or builds.

## 4. Definition of done (from brief)

A reviewer must, within 15 minutes, be able to:
- Spin up in <10 min from README (`make demo` preferred over raw docker compose).
- Send a test payment via provided curl / script / Postman collection.
- See the custom logic fire in logs or a decision trace: inputs that triggered it + connector chosen.
- Run all tests with ONE command.
- Read `DECISIONS.md` (≤1 page).

Working > clever. If the demo does not run, nothing else counts.

## 5. Code quality rules

- Idiomatic Rust, follow existing Hyperswitch patterns, layers and error types (`error_stack`, `RouterResult`, etc.).
- The rule must be an abstraction (config-driven, extensible). A hardcoded `if currency == "INR"` is an auto-fail.
- No hallucinated APIs: verify every type/function exists in this repo before using it.
- No dead imports, no unused code, no comments that disagree with code. Run `cargo clippy` + `cargo fmt` on touched crates.
- No copy-paste duplication.
- Handle errors where they matter; the rule must degrade gracefully (fall back to existing routing, never fail the payment because of the custom rule).

## 6. Production instinct (pick one, address visibly)

At least one of: idempotency, retry storms, PII in logs. Decision trace must never log full PAN, CVV, or raw IP/device ids unmasked.

## 7. Claude Code artifacts (required for submission)

- Commit `.claude/` (settings, skills, commands). `settings.local.json` stays ignored.
- Keep the full session transcript (`/export` or JSONL).
- Write a project skill / slash command when a workflow repeats (e.g. build+test, demo run).
- Course-corrections of Claude's output: note them in the decision log so they can be shown in the Loom.

## 8. Bonus (only after core done, each needs explicit approval)

- `GET /v1/payments/{id}/routing-trace` endpoint (+5)
- Prometheus/OTel metrics per connector for routing decisions (+5)
- Load test: 100 RPS × 60s, p99 < 200ms on custom path (+5)

## 9. Time budget

1–2 hours focused (hard cap), 48h submission window. Prefer skipping polish over overrunning. Track actual time honestly.
