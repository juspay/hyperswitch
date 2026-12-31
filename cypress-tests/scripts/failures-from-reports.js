#!/usr/bin/env node
/* eslint-disable no-console */

/**
 * Builds the failure report from the per spec result files that Cypress saved
 * (cypress/reports/<connector>/.jsons), for a run that was stopped before
 * `run-with-failure-log.js` could write its own report.
 *
 * Usage:
 *   node scripts/failures-from-reports.js [connector]
 *
 * The connector defaults to CYPRESS_CONNECTOR. Only the specs that finished
 * before the run stopped have a result file; the report says how many that is.
 */

import fs from "fs";
import path from "path";
import { fileURLToPath } from "url";

import { collectFailures, formatReport } from "./failure-log.js";

const PACKAGE_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  ".."
);

const connector = process.argv[2] || process.env.CYPRESS_CONNECTOR;
if (!connector) {
  console.error(
    "Usage: node scripts/failures-from-reports.js <connector> (or set CYPRESS_CONNECTOR)"
  );
  process.exit(1);
}

const jsonsDir = path.join(
  PACKAGE_ROOT,
  "cypress",
  "reports",
  connector,
  ".jsons"
);
if (!fs.existsSync(jsonsDir)) {
  console.error(`No saved results at ${path.relative(PACKAGE_ROOT, jsonsDir)}`);
  process.exit(1);
}

// Tests and hooks of a suite, and of the suites inside it
const walk = (suite, tests, hookErrors) => {
  (suite.tests ?? []).forEach((test) => tests.push(test));
  [...(suite.beforeHooks ?? []), ...(suite.afterHooks ?? [])].forEach(
    (hook) => {
      if (hook.err && Object.keys(hook.err).length > 0) {
        hookErrors.push(hook);
      }
    }
  );
  (suite.suites ?? []).forEach((child) => walk(child, tests, hookErrors));
};

const files = fs
  .readdirSync(jsonsDir)
  .filter((name) => name.endsWith(".json"))
  .sort();

const runs = [];
files.forEach((name) => {
  const report = JSON.parse(fs.readFileSync(path.join(jsonsDir, name), "utf8"));
  (report.results ?? []).forEach((result) => {
    const tests = [];
    const hookErrors = [];
    walk(result, tests, hookErrors);

    const failed = tests
      .filter((test) => test.fail || test.state === "failed")
      .map((test) => ({
        title: [test.fullTitle || test.title],
        state: "failed",
        displayError: test.err?.message,
      }));
    // A failing before/after hook fails the spec, even with no failed test
    hookErrors.forEach((hook) =>
      failed.push({
        title: [`${hook.fullTitle || hook.title} (hook)`],
        state: "failed",
        displayError: hook.err?.message,
      })
    );

    runs.push({
      spec: { relative: result.file || name },
      stats: {
        passes: tests.filter((test) => test.state === "passed").length,
        failures: failed.length,
        pending: tests.filter((test) => test.pending).length,
      },
      tests: failed,
    });
  });
});

const failures = collectFailures({
  runs,
  totalTests: runs.reduce(
    (sum, run) =>
      sum + run.stats.passes + run.stats.failures + run.stats.pending,
    0
  ),
  totalPassed: runs.reduce((sum, run) => sum + run.stats.passes, 0),
  totalFailed: runs.reduce((sum, run) => sum + run.stats.failures, 0),
  totalPending: runs.reduce((sum, run) => sum + run.stats.pending, 0),
});

const stamp = new Date().toISOString().replace(/[:.]/g, "-");
const reportsDir = path.join(PACKAGE_ROOT, "reports");
const baseName = path.join(reportsDir, `failures-${connector}-saved-${stamp}`);
fs.mkdirSync(reportsDir, { recursive: true });

const meta = {
  connector,
  source: `saved per spec results (${runs.length} spec(s) finished)`,
  note: "Built from the files Cypress saved; specs that had not finished are not in it",
  created: new Date().toISOString(),
};
fs.writeFileSync(`${baseName}.log`, formatReport(failures, meta));
fs.writeFileSync(
  `${baseName}.json`,
  JSON.stringify({ meta, ...failures }, null, 2)
);

console.log(
  `Failure report: ${path.relative(PACKAGE_ROOT, baseName)}.log (${failures.totals.specsWithFailures} of ${runs.length} spec(s) with failures)`
);
