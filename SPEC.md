# Scheduled connector maintenance for v1 default payment routing

Configure optional UTC start and end timestamps per merchant connector account. Require both timestamps and `start < end` for a configured window. Read the current UTC time once per routing decision and use that same value for every candidate. A window is active when `start <= now < end`.

Before selecting the first provider attempt, remove eligible accounts with an active window and preserve the relative order of the remaining candidates. Record a structured event per skipped account with the connector name, merchant connector account ID, reason (`scheduled_maintenance`), and UTC window bounds.

## Insertion point and scope

In the v1 `decide_connector` in [payments.rs](crates/router/src/core/payments.rs), apply a stable filter to `final_connectors` after eligibility and all fallback choices are resolved, just before converting candidates to `ConnectorData`. Apply it only to fresh payment decisions whose final list comes from the profile default order. If filtering empties the list, return the existing `IncorrectPaymentMethodConfiguration` error before any provider call.

The insertion point also handles rule-based and straight-through selections, so guard it by the source of the final list and the request path. `DefaultFallback` alone is insufficient because a failed straight-through selection can also carry that approach. Predetermined and pre-routed selections return earlier. Session routing, payouts, and v2 have separate paths. The DSL-input error branch in `choose_connector` also bypasses this point and uses the saved default list directly. Apply the same filter and empty-list error there when serving a fresh default-route payment, before constructing the retryable list.

## Acceptance cases

Use `saif_practice_store`'s `default` profile with no active payment routing rule and saved order PhonyPay → FauxPay. Both accounts pass ordinary eligibility checks.

| Case | Expected result |
| --- | --- |
| Before PhonyPay's window starts | PhonyPay stays first, followed by FauxPay. |
| At the exact start of PhonyPay's window | Skip and record PhonyPay. FauxPay gets the first attempt. |
| At the exact end of PhonyPay's window | PhonyPay becomes eligible again and goes first. |
| Both eligible accounts are in active windows | Record both skips and return `IncorrectPaymentMethodConfiguration` (HTTP 400, `IR_39`). No provider is called. |
