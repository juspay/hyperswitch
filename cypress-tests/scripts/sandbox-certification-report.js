#!/usr/bin/env node
/* eslint-disable no-console */

/**
 * Turns the Mochawesome JSON of sandbox certification runs into a
 * certification: one status per flow and merchant, as JSON, an HTML page and a
 * Slack summary.
 *
 * A flow is certified only on positive evidence: at least one test passed and
 * none failed or was skipped. Exits 1 when any flow is not certified.
 *
 * Usage:
 *   node scripts/sandbox-certification-report.js "<merchant label>=<reports dir>" [...]
 *
 * Environment (all optional): CERT_OUTPUT_DIR (default `certification`),
 * CERT_ENVIRONMENT, CERT_CONNECTOR, CERT_HYPERSWITCH_VERSION, CERT_RUN_URL.
 */

import fs from "fs";
import path from "path";
import { fileURLToPath } from "url";

export const CERTIFIED = "certified";
export const FAILED = "failed";
export const NOT_RUN = "not_run";

// Shown for a merchant whose run left no results, e.g. it never started.
const NO_RESULTS = {
  flow: "No results",
  status: NOT_RUN,
  passed: 0,
  total: 0,
  failures: [],
};

const collectTests = (suite) => [
  ...(suite.tests || []),
  ...(suite.suites || []).flatMap(collectTests),
];

export function flowStatus(tests) {
  const count = (state) => tests.filter((t) => t.state === state).length;
  if (count("failed") > 0 || count("skipped") > 0) return FAILED;
  return count("passed") > 0 ? CERTIFIED : NOT_RUN;
}

// Each certification spec is one flow, named by its file:
// `1-Flows/08-SaveCard.cy.js` -> "Save card".
export function flowName(file) {
  const words = path
    .basename(file || "unknown")
    .replace(/\.cy\.[jt]sx?$/, "")
    .replace(/^\d+-/, "")
    .replace(/([a-z0-9])([A-Z])/g, "$1 $2")
    .toLowerCase();
  return words.charAt(0).toUpperCase() + words.slice(1);
}

export function flowsFromReport(report) {
  return (report.results || []).map((result) => {
    const tests = (result.suites || []).flatMap(collectTests);
    return {
      flow: flowName(result.file),
      status: flowStatus(tests),
      passed: tests.filter((t) => t.state === "passed").length,
      total: tests.length,
      failures: tests
        .filter((t) => t.state === "failed")
        .map((t) => ({
          test: t.fullTitle || t.title,
          error: t.err?.message?.split("\n")[0] || "",
        })),
    };
  });
}

function readReports(dir) {
  return fs
    .readdirSync(dir)
    .filter((f) => f.endsWith(".json"))
    .map((f) => JSON.parse(fs.readFileSync(path.join(dir, f), "utf8")));
}

const escapeHtml = (s) =>
  String(s).replace(
    /[&<>"']/g,
    (c) =>
      ({
        "&": "&amp;",
        "<": "&lt;",
        ">": "&gt;",
        '"': "&quot;",
        "'": "&#39;",
      })[c]
  );

const STATUS_LABEL = {
  [CERTIFIED]: "Certified",
  [FAILED]: "Failing",
  [NOT_RUN]: "Not run",
};

function renderHtml(certification) {
  const rows = certification.merchants
    .flatMap(({ merchant, flows }) =>
      (flows.length > 0 ? flows : [NO_RESULTS]).map(
        (f) => `<tr class="${f.status}">
  <td>${escapeHtml(merchant)}</td>
  <td>${escapeHtml(f.flow)}</td>
  <td>${STATUS_LABEL[f.status]}</td>
  <td>${f.passed}/${f.total}</td>
  <td>${f.failures.map((x) => escapeHtml(`${x.test}: ${x.error}`)).join("<br>")}</td>
</tr>`
      )
    )
    .join("\n");

  const meta = [
    ["Environment", certification.environment],
    ["Connector", certification.connector],
    ["Hyperswitch version", certification.hyperswitchVersion],
    ["Run at", certification.generatedAt],
    ["Overall", certification.certified ? "Certified" : "Not certified"],
  ]
    .map(([k, v]) => `<dt>${k}</dt><dd>${escapeHtml(v || "-")}</dd>`)
    .join("");

  const runLink = certification.runUrl
    ? `<p><a href="${escapeHtml(certification.runUrl)}">Run details</a></p>`
    : "";

  return `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>Sandbox certification</title>
<style>
  body { font-family: system-ui, sans-serif; margin: 2rem; color: #1a1a1a; }
  dl { display: grid; grid-template-columns: max-content auto; gap: .25rem 1rem; }
  dt { font-weight: 600; }
  table { border-collapse: collapse; width: 100%; margin-top: 1rem; }
  th, td { border: 1px solid #d0d0d0; padding: .4rem .6rem; text-align: left; vertical-align: top; }
  tr.certified td:nth-child(3) { color: #116329; font-weight: 600; }
  tr.failed td:nth-child(3) { color: #a40e26; font-weight: 600; }
  tr.not_run td:nth-child(3) { color: #6e6e6e; font-weight: 600; }
</style>
</head>
<body>
<h1>Sandbox certification</h1>
<dl>${meta}</dl>
${runLink}
<table>
<thead><tr><th>Merchant</th><th>Flow</th><th>Status</th><th>Tests passed</th><th>Failures</th></tr></thead>
<tbody>
${rows}
</tbody>
</table>
</body>
</html>
`;
}

function renderSlack(certification) {
  const header = `${certification.certified ? ":white_check_mark:" : ":x:"} Sandbox certification ${
    certification.certified ? "passed" : "FAILED"
  } (${certification.connector || "connector n/a"}, version ${
    certification.hyperswitchVersion || "n/a"
  }, ${certification.generatedAt})`;

  const lines = certification.merchants.flatMap(({ merchant, flows }) =>
    (flows.length > 0 ? flows : [NO_RESULTS])
      .filter((f) => f.status !== CERTIFIED)
      .map(
        (f) =>
          `• ${merchant} / ${f.flow}: ${STATUS_LABEL[f.status]}${
            f.failures[0] ? ` - ${f.failures[0].error}` : ""
          }`
      )
  );

  const link = certification.runUrl ? `\n${certification.runUrl}` : "";
  return [header, ...lines].join("\n") + link + "\n";
}

export function buildCertification(merchants, env = process.env) {
  return {
    environment: env.CERT_ENVIRONMENT || "sandbox",
    connector: env.CERT_CONNECTOR || "",
    hyperswitchVersion: env.CERT_HYPERSWITCH_VERSION || "",
    runUrl: env.CERT_RUN_URL || "",
    generatedAt: new Date().toISOString(),
    certified:
      merchants.length > 0 &&
      merchants.every(
        ({ flows }) =>
          flows.length > 0 && flows.every((f) => f.status === CERTIFIED)
      ),
    merchants,
  };
}

function main(args) {
  if (args.length === 0) {
    console.error(
      'Usage: sandbox-certification-report.js "<merchant label>=<reports dir>" [...]'
    );
    process.exit(2);
  }

  const merchants = args.map((arg) => {
    const separator = arg.indexOf("=");
    if (separator <= 0) {
      console.error(`Expected "<merchant label>=<reports dir>", got "${arg}"`);
      process.exit(2);
    }
    const dir = arg.slice(separator + 1);
    const flows = fs.existsSync(dir)
      ? readReports(dir).flatMap(flowsFromReport)
      : [];
    return { merchant: arg.slice(0, separator), flows };
  });

  const certification = buildCertification(merchants);
  const outDir = process.env.CERT_OUTPUT_DIR || "certification";
  fs.mkdirSync(outDir, { recursive: true });
  fs.writeFileSync(
    path.join(outDir, "certification.json"),
    JSON.stringify(certification, null, 2)
  );
  fs.writeFileSync(path.join(outDir, "index.html"), renderHtml(certification));
  fs.writeFileSync(path.join(outDir, "slack.txt"), renderSlack(certification));

  console.log(renderSlack(certification));
  process.exit(certification.certified ? 0 : 1);
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  main(process.argv.slice(2));
}
