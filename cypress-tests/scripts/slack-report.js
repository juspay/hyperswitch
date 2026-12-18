#!/usr/bin/env node
/* eslint-disable no-console */

/**
 * Cypress test report for Slack.
 *
 * Reads the mochawesome JSON reports Cypress writes under
 * `cypress/reports/<connector>/` and posts two views to Slack, either through
 * an incoming webhook or through the Slack API with a bot token (for example
 * into an existing Jenkins thread). No AI involved - everything is built from fixed rules:
 *
 *   1. Business view: per connector, which capabilities were tested and are
 *      working (card payments with/without 3DS, refunds, manual capture,
 *      void, bank redirect methods, mandates, payouts, ...), which are partly
 *      working or failing, and how many were not tested. Spec files are
 *      translated to business names by scripts/capability-map.json.
 *   2. Engineering view: for every failing connector, the failing spec file,
 *      test names and first error line.
 *
 * Only the LATEST run per connector is reported. The report folders can hold
 * many runs (mochawesome appends instead of overwriting), so files that ended
 * more than --window-hours before the newest file of the same connector are
 * ignored. Within the window, if several files cover the same spec, the newest
 * one wins.
 *
 * Usage:
 *   node scripts/slack-report.js --dry-run                    # print only
 *   SLACK_WEBHOOK_URL=... node scripts/slack-report.js        # post via webhook
 *   SLACK_BOT_TOKEN=... SLACK_CHANNEL=C0123 node scripts/slack-report.js
 *
 * Options:
 *   --reports-dir <dir>      default: cypress/reports
 *   --connectors a,b,c       only these connectors
 *   --view <v>               business | engineering | both (default: both)
 *   --map <file>             capability map, default: scripts/capability-map.json
 *   --show-not-tested        also list the capabilities that were not tested
 *   --window-hours <n>       default: 6 (use 24 for a long Jenkins run)
 *   --max-failures <n>       failed tests listed per connector, default: 15
 *   --out <file>             also write the complete report as plain text
 *   --title <text>           first line of the report, default: Daily Cypress report
 *   --dry-run                print the message, do not post
 *
 * Environment (all optional):
 *   SLACK_BOT_TOKEN          bot token; with SLACK_CHANNEL posts through the
 *                            Slack API (never printed). Takes precedence over
 *                            the webhook.
 *   SLACK_CHANNEL            channel ID for SLACK_BOT_TOKEN
 *   SLACK_THREAD_TS          reply inside this thread (optional)
 *   SLACK_WEBHOOK_URL        incoming webhook (never printed)
 *   BUILD_NUMBER, BUILD_URL, JOB_NAME   set automatically by Jenkins
 */

import fs from "fs";
import path from "path";
import { fileURLToPath } from "url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));

const SLACK_SECTION_LIMIT = 2800; // Slack caps a section block at 3000 chars
const SLACK_BLOCKS_PER_MESSAGE = 45; // Slack caps a message at 50 blocks

// ---------------------------------------------------------------- arguments

function parseArgs(argv) {
  const args = {
    reportsDir: path.join(__dirname, "../cypress/reports"),
    connectors: null,
    view: "both",
    mapFile: path.join(__dirname, "capability-map.json"),
    showNotTested: false,
    windowHours: 6,
    maxFailures: 15,
    out: null,
    title: "Daily Cypress report",
    dryRun: false,
  };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    const next = () => {
      if (i + 1 >= argv.length) {
        throw new Error(`Missing value for ${a}`);
      }
      return argv[++i];
    };
    if (a === "--reports-dir") args.reportsDir = path.resolve(next());
    else if (a === "--connectors")
      args.connectors = next()
        .split(",")
        .map((s) => s.trim())
        .filter(Boolean);
    else if (a === "--view") args.view = next();
    else if (a === "--map") args.mapFile = path.resolve(next());
    else if (a === "--show-not-tested") args.showNotTested = true;
    else if (a === "--window-hours") args.windowHours = Number(next());
    else if (a === "--max-failures") args.maxFailures = Number(next());
    else if (a === "--out") args.out = path.resolve(next());
    else if (a === "--title") args.title = next();
    else if (a === "--dry-run") args.dryRun = true;
    else throw new Error(`Unknown option: ${a}`);
  }
  if (!["business", "engineering", "both"].includes(args.view)) {
    throw new Error("--view must be business, engineering or both");
  }
  if (!Number.isFinite(args.windowHours) || args.windowHours < 0) {
    throw new Error("--window-hours must be a non-negative number");
  }
  if (!Number.isFinite(args.maxFailures) || args.maxFailures < 1) {
    throw new Error("--max-failures must be a positive number");
  }
  return args;
}

// ------------------------------------------------------- capability mapping

function loadCapabilityMap(mapFile) {
  const raw = JSON.parse(fs.readFileSync(mapFile, "utf8"));
  const rules = (raw.rules ?? []).map((rule, i) => {
    try {
      return { ...rule, regex: new RegExp(rule.match) };
    } catch (err) {
      throw new Error(`Bad regex in capability map rule ${i}: ${err.message}`);
    }
  });
  return {
    rules,
    categoryOrder: raw.categoryOrder ?? [],
    compactCategories: new Set(raw.compactCategories ?? []),
  };
}

function classify(capabilityMap, specPath, fallbackLabel) {
  const rule = capabilityMap.rules.find((r) => r.regex.test(specPath));
  if (!rule) {
    return { category: "Other tests", label: fallbackLabel, expand: false };
  }
  return {
    hide: Boolean(rule.hide),
    category: rule.category ?? "Other tests",
    label: rule.label ?? fallbackLabel,
    expand: Boolean(rule.expand),
    strip: (rule.strip ?? []).map((pattern) => new RegExp(pattern, "gi")),
  };
}

/** Turn a test-group title into a short business name. */
function cleanGroupTitle(title, strip = []) {
  const stripped = strip.reduce((t, re) => t.replace(re, " "), title);
  const cleaned = stripped
    .replace(/^\[[^\]]*\]\s*/, "") // leading "[Payment] "
    .replace(/\s*Create\s*(and|&|\+)\s*Confirm\b/i, "")
    .replace(/\s*flow\s*test\b/i, "")
    .replace(/\s*\bflow\b$/i, "")
    .replace(/\s*-\s*$/, "")
    .replace(/\s+/g, " ")
    .trim();
  return cleaned || title;
}

function statusOf({ passed, failed }) {
  if (failed > 0) return passed > 0 ? "partial" : "fail";
  return passed > 0 ? "pass" : "untested";
}

// ------------------------------------------------------------------ parsing

function loadReportFile(filePath) {
  try {
    const data = JSON.parse(fs.readFileSync(filePath, "utf8"));
    if (!data || !Array.isArray(data.results)) return null;
    const endMs = Date.parse(data.stats?.end ?? "");
    return {
      filePath,
      data,
      endMs: Number.isNaN(endMs) ? fs.statSync(filePath).mtimeMs : endMs,
    };
  } catch (err) {
    console.error(`Skipping unreadable report ${filePath}: ${err.message}`);
    return null;
  }
}

/** Newest report files of one connector, one entry per spec file. */
function loadConnectorSpecs(connectorDir, windowHours) {
  const reports = fs
    .readdirSync(connectorDir)
    .filter((f) => f.endsWith(".json") && f !== "mochawesome.json")
    .map((f) => loadReportFile(path.join(connectorDir, f)))
    .filter(Boolean)
    .sort((a, b) => b.endMs - a.endMs);

  if (reports.length === 0) return null;

  const cutoff = reports[0].endMs - windowHours * 3600 * 1000;
  const specs = new Map(); // spec file -> result (newest wins)
  const categories = new Set();
  const releaseTags = new Set();
  for (const report of reports) {
    if (report.endMs < cutoff) continue;
    // File names look like "[payments]adyen_report_2026.12.15.0.json"
    const fileName = path.basename(report.filePath);
    const category = fileName.match(/^(?:\[|%5B)([^\]%]+)(?:\]|%5D)/i);
    if (category) categories.add(category[1]);
    const tag = fileName.match(/_report_(\d{4}\.\d{2}\.\d{2}\.\d+)\.json$/);
    if (tag) releaseTags.add(tag[1]);
    for (const result of report.data.results) {
      if (result.file && !specs.has(result.file)) {
        specs.set(result.file, { result, endMs: report.endMs });
      }
    }
  }
  return { specs, endMs: reports[0].endMs, categories, releaseTags };
}

function stripAnsi(text) {
  // eslint-disable-next-line no-control-regex
  return String(text).replace(/\u001b\[[0-9;]*m/g, "");
}

function firstLine(text, max = 220) {
  const line = stripAnsi(text ?? "")
    .split("\n")
    .map((l) => l.trim())
    .find(Boolean);
  if (!line) return "no error message";
  return line.length > max ? `${line.slice(0, max - 1)}…` : line;
}

const stateOf = (test) =>
  test.state || (test.pending || test.skipped ? "pending" : "unknown");

function collectTests(suites, out = []) {
  for (const suite of suites ?? []) {
    for (const test of suite.tests ?? []) {
      out.push({
        title: test.fullTitle || test.title,
        state: stateOf(test),
        error: test.err?.message ? firstLine(test.err.message) : null,
      });
    }
    collectTests(suite.suites, out);
  }
  return out;
}

function countStates(tests) {
  return {
    passed: tests.filter((t) => t.state === "passed").length,
    failed: tests.filter((t) => t.state === "failed").length,
    notRun: tests.filter((t) => t.state !== "passed" && t.state !== "failed")
      .length,
  };
}

/** Sub-groups of a spec: the child suites of each top-level suite. */
function collectGroups(result) {
  const groups = [];
  for (const top of result.suites ?? []) {
    for (const child of top.suites ?? []) {
      groups.push({
        title: child.title,
        ...countStates(collectTests([child])),
      });
    }
    // Tests sitting directly under the top-level suite
    for (const test of top.tests ?? []) {
      groups.push({
        title: test.title,
        ...countStates([{ state: stateOf(test) }]),
      });
    }
  }
  return groups;
}

/** "cypress/e2e/spec/Payment/00004-Refund.cy.js" -> { group, label, path } */
function describeSpec(file) {
  const parts = file.split("/");
  const base = path.basename(file).replace(/\.cy\.[jt]s$/, "");
  const idx = parts.indexOf("spec");
  const group = idx >= 0 && parts.length > idx + 2 ? parts[idx + 1] : "";
  const label = base
    .replace(/^\d+[-_]?/, "")
    .replace(/([a-z0-9])([A-Z])/g, "$1 $2")
    .replace(/[-_]+/g, " ")
    .trim();
  return {
    group,
    label: label || base,
    path: idx >= 0 ? parts.slice(idx + 1).join("/") : file,
  };
}

function summariseConnector(name, loaded, capabilityMap) {
  const summary = {
    name,
    endMs: loaded.endMs,
    categories: [...loaded.categories].sort(),
    releaseTags: [...loaded.releaseTags],
    passed: 0,
    failed: 0,
    notRun: 0,
    specs: [],
    items: [], // business capabilities
  };
  const itemIndex = new Map();
  const addItem = (category, label, counts, family = null) => {
    const key = `${category}|${family ?? ""}|${label}`;
    let item = itemIndex.get(key);
    if (!item) {
      item = { category, family, label, passed: 0, failed: 0, notRun: 0 };
      itemIndex.set(key, item);
      summary.items.push(item);
    }
    item.passed += counts.passed;
    item.failed += counts.failed;
    item.notRun += counts.notRun;
  };

  for (const [file, { result }] of loaded.specs) {
    const tests = collectTests(result.suites);
    if (tests.length === 0) continue; // spec produced no tests
    const counts = countStates(tests);
    const spec = {
      ...describeSpec(file),
      ...counts,
      failures: tests
        .filter((t) => t.state === "failed")
        .map((t) => ({ title: t.title, error: t.error })),
    };
    summary.passed += counts.passed;
    summary.failed += counts.failed;
    summary.notRun += counts.notRun;
    summary.specs.push(spec);

    const rule = classify(capabilityMap, spec.path, spec.label);
    if (rule.hide) continue;
    if (rule.expand) {
      for (const group of collectGroups(result)) {
        addItem(
          rule.category,
          cleanGroupTitle(group.title, rule.strip),
          group,
          rule.label
        );
      }
    } else {
      addItem(rule.category, rule.label, counts);
    }
  }
  summary.specs.sort((a, b) => a.path.localeCompare(b.path));
  for (const item of summary.items) item.status = statusOf(item);
  return summary;
}

// --------------------------------------------------------------- formatting

const percent = (part, whole) =>
  whole === 0 ? "n/a" : `${((part / whole) * 100).toFixed(1)}%`;

const connectorTitle = (c) =>
  c.categories.length ? `${c.name} [${c.categories.join(", ")}]` : c.name;

function headerSection(connectors, meta) {
  const total = connectors.reduce(
    (acc, c) => ({
      passed: acc.passed + c.passed,
      failed: acc.failed + c.failed,
      notRun: acc.notRun + c.notRun,
    }),
    { passed: 0, failed: 0, notRun: 0 }
  );
  const caps = connectors.flatMap((c) => c.items);
  const count = (s) => caps.filter((i) => i.status === s).length;
  const failing = connectors
    .filter((c) => c.failed > 0)
    .sort((a, b) => b.failed - a.failed);

  const lines = [];
  lines.push(
    `*${meta.title}* - ${meta.job}${meta.build ? ` #${meta.build}` : ""}`
  );
  if (meta.url) lines.push(`Jenkins build: ${meta.url}`);
  const releaseTags = [...new Set(connectors.flatMap((c) => c.releaseTags))];
  if (releaseTags.length > 0) {
    lines.push(`Release tested: ${releaseTags.sort().join(", ")}`);
  }
  lines.push(
    `Latest run: ${new Date(
      Math.max(...connectors.map((c) => c.endMs))
    ).toUTCString()}`
  );
  lines.push("");
  lines.push(
    `Connectors reported: ${connectors.length}. Capabilities: ` +
      `✅ ${count("pass")} working, ⚠️ ${count("partial")} partly working, ` +
      `❌ ${count("fail")} not working, ➖ ${count("untested")} not tested.`
  );
  lines.push(
    `Tests: ${total.passed} passed, ${total.failed} failed, ` +
      `${total.notRun} skipped (pass rate ${percent(
        total.passed,
        total.passed + total.failed
      )}).`
  );
  lines.push(
    failing.length === 0
      ? "Needs attention: none, every executed test passed."
      : `Needs attention: ${failing
          .map((c) => `${c.name} (${c.failed})`)
          .join(", ")}`
  );
  return lines.join("\n");
}

function businessSection(c, capabilityMap, args) {
  const count = (s) => c.items.filter((i) => i.status === s).length;
  const lines = [];
  lines.push(`*${connectorTitle(c)}*`);
  lines.push(
    `✅ ${count("pass")} working  ⚠️ ${count("partial")} partly  ` +
      `❌ ${count("fail")} not working  ➖ ${count("untested")} not tested`
  );

  const categories = [
    ...capabilityMap.categoryOrder,
    ...new Set(
      c.items
        .map((i) => i.category)
        .filter((cat) => !capabilityMap.categoryOrder.includes(cat))
    ),
  ];

  const describe = (items, compact) => {
    const by = (st) => items.filter((i) => i.status === st).map((i) => i.label);
    const pass = by("pass");
    const partial = by("partial");
    const fail = by("fail");
    const untested = by("untested");
    const parts = [];
    if (compact) {
      if (pass.length) parts.push(`✅ ${pass.length} working`);
    } else if (pass.length) {
      parts.push(`✅ ${pass.join(", ")}`);
    }
    if (partial.length) parts.push(`⚠️ partly: ${partial.join(", ")}`);
    if (fail.length) parts.push(`❌ ${fail.join(", ")}`);
    if (untested.length) {
      parts.push(
        args.showNotTested
          ? `➖ not tested: ${untested.join(", ")}`
          : `➖ ${untested.length} not tested`
      );
    }
    return parts.join("  ");
  };

  for (const category of categories) {
    const items = c.items.filter((i) => i.category === category);
    if (items.length === 0) continue;
    const compact = capabilityMap.compactCategories.has(category);

    const plain = items.filter((i) => !i.family);
    if (plain.length > 0) {
      lines.push(`• *${category}:* ${describe(plain, compact)}`);
    }
    // Families (for example "Bank redirect") get a line of their own.
    const families = [
      ...new Set(items.filter((i) => i.family).map((i) => i.family)),
    ];
    for (const family of families) {
      const members = items.filter((i) => i.family === family);
      // Skip families where nothing was tested at all (all "not tested").
      if (
        members.every((i) => i.status === "untested") &&
        !args.showNotTested
      ) {
        continue;
      }
      lines.push(`• *${family}:* ${describe(members, false)}`);
    }
  }
  return lines.join("\n");
}

function engineeringSection(c, args, { full }) {
  const failingSpecs = c.specs.filter((s) => s.failed > 0);
  const lines = [
    `${c.failed > 0 ? "❌" : "✅"} ${connectorTitle(c)}: ${c.passed} passed, ` +
      `${c.failed} failed, ${c.notRun} skipped - ` +
      `${c.specs.length - failingSpecs.length}/${c.specs.length} specs fully passing`,
  ];
  let listed = 0;
  let hidden = 0;
  for (const spec of failingSpecs) {
    lines.push(
      `   FAILED  ${spec.path}  (${spec.failed} failed, ${spec.passed} passed)`
    );
    for (const f of spec.failures) {
      if (listed >= args.maxFailures) {
        hidden++;
        continue;
      }
      listed++;
      lines.push(`      - ${f.title}`);
      lines.push(`        ${f.error}`);
    }
  }
  if (hidden > 0) lines.push(`      ... and ${hidden} more failed test(s)`);
  if (full) {
    lines.push("   Specs:");
    for (const spec of c.specs) {
      const status =
        spec.failed > 0 ? "FAILED" : spec.passed > 0 ? "passed" : "skipped";
      lines.push(
        `      ${status.padEnd(8)} ${spec.path}  ` +
          `(${spec.passed} passed, ${spec.failed} failed, ${spec.notRun} skipped)`
      );
    }
  }
  return lines.join("\n");
}

/**
 * Sections are { kind: "text" | "code", body }. "text" renders as normal Slack
 * markup (business view); "code" keeps the alignment of the engineering view.
 */
function buildSections(connectors, capabilityMap, args, meta, { complete }) {
  const sections = [{ kind: "text", body: headerSection(connectors, meta) }];
  const ordered = [...connectors].sort(
    (a, b) => b.failed - a.failed || a.name.localeCompare(b.name)
  );

  if (args.view !== "engineering") {
    sections.push({
      kind: "text",
      body: "*What was tested and is working, per connector*",
    });
    for (const c of ordered) {
      sections.push({
        kind: "text",
        body: businessSection(c, capabilityMap, args),
      });
    }
  }

  if (args.view !== "business") {
    const engArgs = complete
      ? { ...args, maxFailures: Number.MAX_SAFE_INTEGER }
      : args;
    const failing = ordered.filter((c) => c.failed > 0);
    if (args.view === "both") {
      sections.push({
        kind: "text",
        body:
          failing.length > 0
            ? "*Failures, for engineers (spec file and test name)*"
            : "*Failures, for engineers: none*",
      });
    }
    for (const c of args.view === "both" ? failing : ordered) {
      sections.push({
        kind: "code",
        body: engineeringSection(c, engArgs, {
          full: complete || args.view === "engineering",
        }),
      });
    }
  }
  return sections;
}

const plainText = (sections) => sections.map((s) => s.body).join("\n\n");

/** Escape the three characters Slack treats specially in mrkdwn. */
const slackEscape = (text) =>
  text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");

function toSlackMessages(sections, title) {
  const blocks = [];
  for (const section of sections) {
    // Keep the Jenkins link clickable: only escape outside of the URL line.
    const lines = section.body
      .split("\n")
      .map((l) => (l.startsWith("Jenkins build: ") ? l : slackEscape(l)));
    let chunk = [];
    let size = 0;
    const flush = () => {
      if (chunk.length === 0) return;
      const body = chunk.join("\n");
      blocks.push({
        type: "section",
        text: {
          type: "mrkdwn",
          text: section.kind === "code" ? `\`\`\`${body}\`\`\`` : body,
        },
      });
      chunk = [];
      size = 0;
    };
    for (const line of lines) {
      const clipped =
        line.length > SLACK_SECTION_LIMIT - 20
          ? `${line.slice(0, SLACK_SECTION_LIMIT - 21)}…`
          : line;
      if (size + clipped.length + 1 > SLACK_SECTION_LIMIT - 10) flush();
      chunk.push(clipped);
      size += clipped.length + 1;
    }
    flush();
  }

  const messages = [];
  for (let i = 0; i < blocks.length; i += SLACK_BLOCKS_PER_MESSAGE) {
    messages.push({
      text: title,
      blocks: blocks.slice(i, i + SLACK_BLOCKS_PER_MESSAGE),
    });
  }
  return messages;
}

async function postViaApi({ token, channel, threadTs }, messages) {
  for (const [i, message] of messages.entries()) {
    const payload = { channel, ...message };
    if (threadTs) payload.thread_ts = threadTs;
    const response = await fetch("https://slack.com/api/chat.postMessage", {
      method: "POST",
      headers: {
        "Content-Type": "application/json; charset=utf-8",
        Authorization: `Bearer ${token}`,
      },
      body: JSON.stringify(payload),
    });
    const body = await response.json().catch(() => ({}));
    if (!response.ok || !body.ok) {
      // Do not echo the token; report only Slack's error code.
      throw new Error(
        `Slack rejected message ${i + 1}/${messages.length}: ${
          body.error || `HTTP ${response.status}`
        }`
      );
    }
    // Keep later chunks in the same thread when no thread was given.
    if (!threadTs) threadTs = body.ts;
  }
}

async function postToSlack(webhookUrl, messages) {
  for (const [i, message] of messages.entries()) {
    const response = await fetch(webhookUrl, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(message),
    });
    if (!response.ok) {
      // Do not echo the URL; it is a secret.
      throw new Error(
        `Slack rejected message ${i + 1}/${messages.length}: HTTP ${
          response.status
        } ${(await response.text()).slice(0, 200)}`
      );
    }
  }
}

// --------------------------------------------------------------------- main

async function main() {
  const args = parseArgs(process.argv.slice(2));

  if (!fs.existsSync(args.reportsDir)) {
    throw new Error(`Reports directory not found: ${args.reportsDir}`);
  }
  const capabilityMap = loadCapabilityMap(args.mapFile);

  const connectorNames = fs
    .readdirSync(args.reportsDir)
    .filter((d) => fs.statSync(path.join(args.reportsDir, d)).isDirectory())
    .filter((d) => !args.connectors || args.connectors.includes(d))
    .sort();

  const connectors = [];
  for (const name of connectorNames) {
    const loaded = loadConnectorSpecs(
      path.join(args.reportsDir, name),
      args.windowHours
    );
    if (loaded) {
      connectors.push(summariseConnector(name, loaded, capabilityMap));
    }
  }

  if (connectors.length === 0) {
    throw new Error(`No Cypress reports found under ${args.reportsDir}`);
  }

  const meta = {
    title: args.title,
    job: process.env.JOB_NAME || "Cypress tests",
    build: process.env.BUILD_NUMBER || "",
    url: process.env.BUILD_URL || "",
  };

  if (args.out) {
    // The file always carries both views, every failure and every spec.
    const completeSections = buildSections(
      connectors,
      capabilityMap,
      { ...args, view: "both", showNotTested: true },
      meta,
      { complete: true }
    );
    fs.writeFileSync(args.out, `${plainText(completeSections)}\n`);
    console.log(`Full report written to ${args.out}`);
  }

  const sections = buildSections(connectors, capabilityMap, args, meta, {
    complete: false,
  });
  const messages = toSlackMessages(sections, args.title);

  if (args.dryRun) {
    console.log(plainText(sections));
    console.log(
      `\n[dry-run] would post ${messages.length} Slack message(s), ` +
        `${messages.reduce((n, m) => n + m.blocks.length, 0)} block(s).`
    );
    return;
  }

  const botToken = process.env.SLACK_BOT_TOKEN;
  if (botToken) {
    const channel = process.env.SLACK_CHANNEL;
    if (!channel) {
      throw new Error("SLACK_CHANNEL is required with SLACK_BOT_TOKEN");
    }
    await postViaApi(
      {
        token: botToken,
        channel,
        threadTs: process.env.SLACK_THREAD_TS || "",
      },
      messages
    );
    console.log(`Posted ${messages.length} Slack message(s).`);
    return;
  }

  const webhookUrl = process.env.SLACK_WEBHOOK_URL;
  if (!webhookUrl) {
    throw new Error(
      "Neither SLACK_BOT_TOKEN nor SLACK_WEBHOOK_URL is set (use --dry-run to preview)"
    );
  }
  await postToSlack(webhookUrl, messages);
  console.log(`Posted ${messages.length} Slack message(s).`);
}

main().catch((err) => {
  console.error(`slack-report: ${err.message}`);
  process.exit(1);
});
