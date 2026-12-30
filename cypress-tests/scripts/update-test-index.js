#!/usr/bin/env node
/* eslint-disable no-console */

// Folds one run's dashboard-data.json into a rolling per-test index
// (test-index.json) that the dashboard's Test Explorer reads.
//
// The full report is ~20 MB per run, so the dashboard can't load many of
// them. This index keeps one small row per test with when it last ran, last
// passed and last failed, plus its recent results, across runs.
//
// CI flow (per environment folder, e.g. reports/ or reports-sandbox/):
//   1. download the previous test-index.json (if any)
//   2. node scripts/update-test-index.js \
//        --report cypress/reports/dashboard-data.json \
//        --index  cypress/reports/test-index.json
//   3. upload test-index.json next to report_latest.json
//
// Re-running with the same report is a no-op (runs are keyed by timestamp
// and config), and so is a report older than every run the index still keeps.
//
// File format (compact, so it stays well under CloudFront's 10 MB
// compression limit): repeated strings live once in `strings`, each test is
// a row of `fields`, string-valued fields hold an index into `strings`, and
// times are epoch seconds (0 = never). dashboard/dashboard.js decodes it.

import fs from "fs";
import path from "path";
import { fileURLToPath } from "url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPORTS_DIR = path.join(__dirname, "../cypress/reports");

const INDEX_VERSION = 1;
export const HISTORY_LENGTH = 10; // recent results kept per test
export const MAX_RUNS = 50; // run metadata entries kept
export const PRUNE_DAYS = 60; // drop tests not seen in a report for this long
const ERROR_MAX_CHARS = 300;

export const FIELDS = [
  "connector", // string index
  "file", // string index, "<Suite>/<NN-Flow>.cy.js"
  "title", // string index, full test title
  "nth", // occurrence of a repeated title within the file
  "config", // string index, PM flow
  "state", // last result: P / F / S
  "lastSeen", // last report that contained the test
  "lastRun", // last time it executed (passed or failed)
  "lastPassed",
  "lastFailed",
  "duration", // ms, last report
  "history", // recent results, oldest first, e.g. "PPFPS"
  "error", // string index or -1, last failure message
  "requestIds", // x-request-ids of the last failure, or 0
  "tag", // string index or -1, deployed router tag of lastRun
];
const STRING_FIELDS = new Set([
  "connector",
  "file",
  "title",
  "config",
  "error",
  "tag",
]);
const TIME_FIELDS = new Set([
  "lastSeen",
  "lastRun",
  "lastPassed",
  "lastFailed",
]);

function parseArgs(argv) {
  const args = {
    report: path.join(REPORTS_DIR, "dashboard-data.json"),
    index: path.join(REPORTS_DIR, "test-index.json"),
    out: null,
  };
  for (let i = 0; i < argv.length; i++) {
    const flag = argv[i];
    const value = argv[i + 1];
    if (flag === "--report") args.report = value;
    else if (flag === "--index") args.index = value;
    else if (flag === "--out") args.out = value;
    else continue;
    i++;
  }
  args.out = args.out || args.index;
  return args;
}

function readJson(filePath) {
  return JSON.parse(fs.readFileSync(filePath, "utf8"));
}

// "cypress/e2e/spec/Payment/05-ThreeDSAutoCapture.cy.js"
//   -> "Payment/05-ThreeDSAutoCapture.cy.js"
export function shortSpecFile(file) {
  return (file || "").split("/").slice(-2).join("/");
}

// P = passed, F = failed, S = skipped (Cypress reports skips as "pending")
export function stateCode(state) {
  if (state === "passed") return "P";
  if (state === "failed") return "F";
  return "S";
}

export function runConfigOf(report) {
  return (report.config && report.config.pmFlow) || "legacy";
}

// Suites that always exercise the modular payment method service, including
// their setup tests that run before the flag is set
const MODULAR_SUITES = new Set(["ModularPmService"]);

// Config of one test: "modular" for modular PM service specs, otherwise the
// flow the test ran under (`pmFlow`, set once a spec has set the
// superposition flag for the run's org), otherwise the run's PM flow.
// `file` is a spec path ending in "<Suite>/<file>.cy.js".
export function testConfigOf(file, runConfig, pmFlow) {
  const parts = (file || "").split("/");
  const suite = parts.length > 1 ? parts[parts.length - 2] : "";
  if (MODULAR_SUITES.has(suite)) return "modular";
  return pmFlow || runConfig;
}

function entryKey(entry) {
  return [
    entry.config,
    entry.connector,
    entry.file,
    entry.title,
    entry.nth,
  ].join("|");
}

const toEpoch = (iso) => (iso ? Math.round(Date.parse(iso) / 1000) : 0);
const fromEpoch = (secs) => (secs ? new Date(secs * 1000).toISOString() : null);

// Compact file -> Map(key -> entry)
export function decodeIndex(json) {
  const tests = new Map();
  if (!json || json.version !== INDEX_VERSION || !Array.isArray(json.rows)) {
    return { runs: [], tests };
  }
  const fields = json.fields || FIELDS;
  json.rows.forEach((row) => {
    const entry = {};
    fields.forEach((field, i) => {
      const value = row[i];
      if (STRING_FIELDS.has(field)) {
        entry[field] = value >= 0 ? json.strings[value] : null;
      } else if (TIME_FIELDS.has(field)) {
        entry[field] = fromEpoch(value);
      } else if (field === "requestIds") {
        entry[field] = Array.isArray(value) ? value : null;
      } else {
        entry[field] = value;
      }
    });
    // Older rows may predate per-test config; normalise so keys line up
    entry.config = testConfigOf(entry.file, entry.config);
    tests.set(entryKey(entry), entry);
  });
  return { runs: json.runs || [], tests };
}

// Map(key -> entry) -> compact file
export function encodeIndex(runs, tests) {
  const strings = [];
  const stringIds = new Map();
  const intern = (value) => {
    if (value === null || value === undefined || value === "") return -1;
    if (!stringIds.has(value)) {
      stringIds.set(value, strings.length);
      strings.push(value);
    }
    return stringIds.get(value);
  };

  const rows = [...tests.values()].map((entry) =>
    FIELDS.map((field) => {
      const value = entry[field];
      if (STRING_FIELDS.has(field)) return intern(value);
      if (TIME_FIELDS.has(field)) return toEpoch(value);
      if (field === "requestIds") return value && value.length ? value : 0;
      return value;
    })
  );

  return {
    version: INDEX_VERSION,
    generatedAt: new Date().toISOString(),
    runs,
    fields: FIELDS,
    strings,
    rows,
  };
}

// Merge one report into the decoded index. Returns { runs, tests, changed }.
export function mergeReport({ runs, tests }, report) {
  const timestamp = report.timestamp;
  const config = runConfigOf(report);
  const deployedTag = report.deployedTag || null;
  if (!timestamp) {
    throw new Error("report has no timestamp");
  }

  if (runs.some((r) => r.timestamp === timestamp && r.config === config)) {
    console.log(`Run ${timestamp} (${config}) already in index, skipping`);
    return { runs, tests, changed: false };
  }
  // Once MAX_RUNS is reached the oldest runs are dropped, so their keys can't
  // catch a re-merge any more; refuse anything that old instead
  if (
    runs.length >= MAX_RUNS &&
    Date.parse(timestamp) <=
      Math.min(...runs.map((r) => Date.parse(r.timestamp)))
  ) {
    console.log(
      `Run ${timestamp} is older than every run kept in the index, skipping`
    );
    return { runs, tests, changed: false };
  }

  // Failed-test details (request ids) in report order, per test
  const failedDetails = new Map();
  (report.failedTests || []).forEach((t) => {
    const key = `${t.connector}|${t.file}|${t.fullTitle}`;
    if (!failedDetails.has(key)) failedDetails.set(key, []);
    failedDetails.get(key).push(t);
  });

  let seen = 0;
  Object.entries(report.connectors || {}).forEach(([connector, data]) => {
    const occurrences = new Map();
    const failedSeen = new Map();

    (data.tests || []).forEach((test) => {
      // Parameterised tests can repeat the same title in one file; the
      // occurrence number keeps them apart (stable while spec order is)
      const title = test.fullTitle || test.title;
      const reportKey = `${connector}|${test.file}|${test.fullTitle}`;
      const nth = occurrences.get(reportKey) || 0;
      occurrences.set(reportKey, nth + 1);

      const code = stateCode(test.state);
      const entry = {
        connector,
        file: shortSpecFile(test.file),
        title,
        nth,
        config: testConfigOf(test.file, config, test.pmFlow),
      };
      const key = entryKey(entry);
      const prev = tests.get(key) || {};

      Object.assign(entry, {
        state: code,
        lastSeen: timestamp,
        lastRun: code === "S" ? prev.lastRun || null : timestamp,
        // Tag belongs to lastRun, so a skip keeps the previous one
        tag: code === "S" ? prev.tag || null : deployedTag,
        lastPassed: code === "P" ? timestamp : prev.lastPassed || null,
        lastFailed: code === "F" ? timestamp : prev.lastFailed || null,
        duration: test.duration || 0,
        history: `${prev.history || ""}${code}`.slice(-HISTORY_LENGTH),
        error: null,
        requestIds: null,
      });

      if (code === "F") {
        // nth failure of a repeated title takes the nth failedTests entry
        const nthFailed = failedSeen.get(reportKey) || 0;
        failedSeen.set(reportKey, nthFailed + 1);
        const details = (failedDetails.get(reportKey) || [])[nthFailed] || {};
        entry.error =
          ((test.error && test.error.message) || "").slice(
            0,
            ERROR_MAX_CHARS
          ) || null;
        entry.requestIds =
          Array.isArray(details.requestIds) && details.requestIds.length
            ? details.requestIds
            : null;
      } else if (code === "S") {
        // A skip says nothing new about the last failure; keep its details
        entry.error = prev.error || null;
        entry.requestIds = prev.requestIds || null;
      }

      tests.set(key, entry);
      seen++;
    });
  });

  // Forget tests that haven't appeared in any report for a while
  // (renamed / deleted specs), so the index doesn't grow forever
  const cutoff = Date.parse(timestamp) - PRUNE_DAYS * 24 * 60 * 60 * 1000;
  let pruned = 0;
  [...tests.entries()].forEach(([key, entry]) => {
    if (Date.parse(entry.lastSeen) < cutoff) {
      tests.delete(key);
      pruned++;
    }
  });

  const nextRuns = [
    ...runs,
    {
      timestamp,
      config,
      totalTests: report.totalTests || 0,
      passed: report.totalPassed || 0,
      failed: report.totalFailed || 0,
      skipped: (report.totalSkipped || 0) + (report.totalPending || 0),
      deployedTag,
    },
  ]
    .sort((a, b) => Date.parse(a.timestamp) - Date.parse(b.timestamp))
    .slice(-MAX_RUNS);

  console.log(
    `Indexed run ${timestamp} (${config}): ${seen} tests, ${pruned} pruned, ${tests.size} total`
  );
  return { runs: nextRuns, tests, changed: true };
}

function main() {
  const args = parseArgs(process.argv.slice(2));

  if (!fs.existsSync(args.report)) {
    console.error(`Report not found: ${args.report}`);
    process.exit(1);
  }
  const report = readJson(args.report);

  let current = { runs: [], tests: new Map() };
  if (fs.existsSync(args.index)) {
    try {
      current = decodeIndex(readJson(args.index));
    } catch (error) {
      // A corrupt index shouldn't block CI; start over from this run
      console.warn(
        `Could not read ${args.index}, starting a new index:`,
        error.message
      );
    }
  }

  const merged = mergeReport(current, report);
  fs.writeFileSync(
    args.out,
    JSON.stringify(encodeIndex(merged.runs, merged.tests))
  );
  console.log(`📇 Test index written: ${args.out}`);
}

// Run only when executed directly, so the helpers can be imported
if (
  process.argv[1] &&
  path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)
) {
  main();
}
