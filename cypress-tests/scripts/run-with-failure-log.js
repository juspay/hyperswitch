#!/usr/bin/env node
/* eslint-disable no-console */

/**
 * Runs the same spec list as `run-cypress.js`, headless, and writes a report of
 * every failing spec and the reason, to `reports/`:
 *   reports/failures-<connector>-<timestamp>.log   (read this one)
 *   reports/failures-<connector>-<timestamp>.json  (the same, for tools)
 *
 * Usage:
 *   node scripts/run-with-failure-log.js <service> [--browser <name>]
 *   node scripts/run-with-failure-log.js <service> --spec "<glob,glob>"
 *
 * The exit code is 1 when any test failed, as with `cypress run`.
 */

import cypress from "cypress";
import fs from "fs";
import path from "path";
import { fileURLToPath } from "url";

import {
  resolveSpecs,
  SERVICES,
} from "../cypress/utils/specSelection/index.js";
import {
  normalizeFlowValue,
  PM_FLOWS,
} from "../cypress/utils/modularPmFlow.js";
import {
  collectFailures,
  formatReport,
  formatTable,
  reasonOf,
} from "./failure-log.js";

const PACKAGE_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  ".."
);

const [service, ...args] = process.argv.slice(2);

if (!SERVICES[service]) {
  console.error(
    `Usage: node scripts/run-with-failure-log.js <${Object.keys(SERVICES).join("|")}> [--spec "<glob,glob>"] [--browser <name>]`
  );
  process.exit(1);
}

const readOption = (name) => {
  const index = args.indexOf(name);
  return index >= 0 ? args[index + 1] : undefined;
};

const connectorId = process.env.CYPRESS_CONNECTOR || "service";
const explicitSpec = readOption("--spec");
const browser = readOption("--browser");

let specs;
if (explicitSpec) {
  specs = explicitSpec;
} else {
  const selection = resolveSpecs({
    service,
    connectorId: process.env.CYPRESS_CONNECTOR,
    modularPmFlow:
      normalizeFlowValue(process.env.CYPRESS_PM_FLOW || process.env.PM_FLOW) ===
      PM_FLOWS.MODULAR,
  });
  console.log(
    `[spec-selection] ${service}: running ${selection.specs.length} spec(s) — ${selection.reason}`
  );
  specs = selection.specs.join(",");
}

const stamp = new Date().toISOString().replace(/[:.]/g, "-");
const reportsDir = path.join(PACKAGE_ROOT, "reports");
const baseName = path.join(reportsDir, `failures-${connectorId}-${stamp}`);
fs.mkdirSync(reportsDir, { recursive: true });

const meta = {
  connector: connectorId,
  service,
  "pm flow": process.env.CYPRESS_PM_FLOW || process.env.PM_FLOW || "legacy",
  started: new Date().toISOString(),
};

const results = await cypress.run({
  project: PACKAGE_ROOT,
  headless: true,
  spec: specs,
  ...(browser ? { browser } : {}),
});

// Cypress could not start (a bad config, a missing browser): no per spec results
if (results.status === "failed") {
  const message = reasonOf(results.message);
  const text = `Cypress did not run: ${message}\n`;
  fs.writeFileSync(`${baseName}.log`, text);
  fs.writeFileSync(
    `${baseName}.json`,
    JSON.stringify({ meta, startError: message }, null, 2)
  );
  console.error(text);
  process.exit(1);
}

const failures = collectFailures(results);
meta.finished = new Date().toISOString();
fs.writeFileSync(`${baseName}.log`, formatReport(failures, meta));
fs.writeFileSync(
  `${baseName}.json`,
  JSON.stringify({ meta, ...failures }, null, 2)
);

console.log(`\n${formatTable(failures)}`);
console.log(
  `\nFailure report: ${path.relative(PACKAGE_ROOT, baseName)}.log (${failures.totals.specsWithFailures} spec(s) with failures)`
);

process.exit(results.totalFailed > 0 ? 1 : 0);
