// Tests for scripts/update-test-index.js. Run with `npm run test:scripts`.

import assert from "node:assert/strict";
import { beforeEach, describe, it, mock } from "node:test";
import {
  decodeIndex,
  encodeIndex,
  HISTORY_LENGTH,
  MAX_RUNS,
  mergeReport,
  PRUNE_DAYS,
} from "./update-test-index.js";

const DAY_MS = 24 * 60 * 60 * 1000;
const T0 = Date.parse("2026-12-01T00:00:00.000Z");
// Whole seconds: the index stores times as epoch seconds
const at = (days) => new Date(T0 + days * DAY_MS).toISOString();

const PAYMENT = "cypress/e2e/spec/Payment/00001-NoThreeDSAutoCapture.cy.js";
const MANDATES = "cypress/e2e/spec/Payment/54-ConnectorAgnosticMandates.cy.js";
const MODULAR = "cypress/e2e/spec/ModularPmService/0000-CoreFlows.cy.js";

function test(file, fullTitle, state, extra = {}) {
  return {
    title: fullTitle,
    fullTitle,
    file,
    state,
    duration: 100,
    error: state === "failed" ? { message: `${fullTitle} failed` } : null,
    ...extra,
  };
}

function report(timestamp, tests, extra = {}) {
  const failedTests = tests
    .filter((t) => t.state === "failed")
    .map((t) => ({ connector: "stripe", ...t, requestIds: ["req-1"] }));
  return {
    timestamp,
    config: { pmFlow: "legacy" },
    deployedTag: "2026.12.21.0",
    totalTests: tests.length,
    connectors: { stripe: { tests } },
    failedTests,
    ...extra,
  };
}

const empty = () => ({ runs: [], tests: new Map() });

// What a written-then-read index holds, for comparisons
const roundTrip = ({ runs, tests }) => decodeIndex(encodeIndex(runs, tests));

const entries = (index) => [...index.tests.values()];
const find = (index, title) => entries(index).find((e) => e.title === title);

describe("update-test-index", () => {
  beforeEach(() => {
    // mergeReport reports progress on the console
    mock.method(console, "log", () => {});
  });

  it("encodes and decodes an index without loss", () => {
    const merged = mergeReport(
      empty(),
      report(at(0), [
        test(PAYMENT, "pays", "passed"),
        test(PAYMENT, "refunds", "failed"),
        test(PAYMENT, "voids", "pending"),
      ])
    );

    const decoded = roundTrip(merged);
    assert.deepEqual(decoded.runs, merged.runs);
    assert.deepEqual(decoded.tests, merged.tests);

    // Encoding the decoded index again gives the same file
    const first = encodeIndex(merged.runs, merged.tests);
    const second = encodeIndex(decoded.runs, decoded.tests);
    assert.deepEqual(
      { ...second, generatedAt: null },
      {
        ...first,
        generatedAt: null,
      }
    );
  });

  it("changes nothing when the same report is merged again", () => {
    const run = report(at(0), [
      test(PAYMENT, "pays", "passed"),
      test(PAYMENT, "refunds", "failed"),
    ]);
    const once = roundTrip(mergeReport(empty(), run));
    const before = encodeIndex(once.runs, once.tests);

    const again = mergeReport(roundTrip(once), run);
    assert.equal(again.changed, false);
    const after = encodeIndex(again.runs, again.tests);
    assert.deepEqual(after.rows, before.rows);
    assert.deepEqual(after.strings, before.strings);
    assert.deepEqual(after.runs, before.runs);
  });

  it("skips a report older than every run it still keeps", () => {
    let index = empty();
    for (let day = 1; day <= MAX_RUNS; day++) {
      index = mergeReport(
        index,
        report(at(day), [test(PAYMENT, "pays", "passed")])
      );
    }
    assert.equal(index.runs.length, MAX_RUNS);

    const stale = mergeReport(
      index,
      report(at(0), [test(PAYMENT, "pays", "failed")])
    );
    assert.equal(stale.changed, false);
    assert.equal(find(stale, "pays").history, "P".repeat(HISTORY_LENGTH));

    // A newer one is still merged, and the oldest run drops out
    const fresh = mergeReport(
      index,
      report(at(MAX_RUNS + 1), [test(PAYMENT, "pays", "failed")])
    );
    assert.equal(fresh.changed, true);
    assert.equal(fresh.runs.length, MAX_RUNS);
    assert.equal(fresh.runs[0].timestamp, at(2));
  });

  it("labels tests with the flow they ran under", () => {
    const merged = mergeReport(
      empty(),
      report(at(0), [
        test(PAYMENT, "default flow", "passed"),
        test(MANDATES, "mandate", "passed", { pmFlow: "modular" }),
        test(MODULAR, "modular setup", "passed"),
      ])
    );
    assert.equal(find(merged, "default flow").config, "legacy");
    assert.equal(find(merged, "mandate").config, "modular");
    // ModularPmService is modular even before its spec sets the flag
    assert.equal(find(merged, "modular setup").config, "modular");
  });

  it("keeps the last run's details when a test is skipped", () => {
    const failed = mergeReport(
      empty(),
      report(at(0), [test(PAYMENT, "refunds", "failed")])
    );
    const skipped = mergeReport(
      failed,
      report(at(1), [test(PAYMENT, "refunds", "pending")], {
        deployedTag: "2026.12.22.0",
      })
    );

    const entry = find(skipped, "refunds");
    assert.equal(entry.state, "S");
    assert.equal(entry.history, "FS");
    assert.equal(entry.lastSeen, at(1));
    assert.equal(entry.lastRun, at(0));
    assert.equal(entry.lastFailed, at(0));
    assert.equal(entry.tag, "2026.12.21.0");
    assert.equal(entry.error, "refunds failed");
    assert.deepEqual(entry.requestIds, ["req-1"]);
  });

  it("keeps the last HISTORY_LENGTH results", () => {
    let index = empty();
    for (let day = 0; day < HISTORY_LENGTH + 2; day++) {
      const state = day === 0 ? "failed" : "passed";
      index = mergeReport(
        index,
        report(at(day), [test(PAYMENT, "pays", state)])
      );
    }
    assert.equal(find(index, "pays").history, "P".repeat(HISTORY_LENGTH));
  });

  it("prunes tests not seen for PRUNE_DAYS", () => {
    const first = mergeReport(
      empty(),
      report(at(0), [
        test(PAYMENT, "removed later", "passed"),
        test(PAYMENT, "still here", "passed"),
      ])
    );
    const later = mergeReport(
      first,
      report(at(PRUNE_DAYS + 1), [test(PAYMENT, "still here", "passed")])
    );
    assert.equal(find(later, "removed later"), undefined);
    assert.ok(find(later, "still here"));
  });
});
