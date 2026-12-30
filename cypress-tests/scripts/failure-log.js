/**
 * Builds a plain text and a JSON failure report from the result object that
 * `cypress.run()` resolves with. Used by `run-with-failure-log.js`.
 *
 * Error text is shortened and scrubbed: assertion messages can carry whole
 * response bodies, which hold client secrets, SDK authorization strings and API
 * keys.
 */

const MAX_REASON_CHARS = 700;

const SECRET_PATTERNS = [
  [/("sdk_authorization"\s*:\s*")[^"]*(")/gi, "$1[redacted]$2"],
  [/("client_secret"\s*:\s*")[^"]*(")/gi, "$1[redacted]$2"],
  [
    /("(?:api[-_]key|publishable_key|secret)"\s*:\s*")[^"]*(")/gi,
    "$1[redacted]$2",
  ],
  [/(pay_[A-Za-z0-9]+_secret_)[A-Za-z0-9]+/g, "$1[redacted]"],
  [/(api-key\s*[:=]\s*)\S+/gi, "$1[redacted]"],
];

export const scrub = (text) =>
  SECRET_PATTERNS.reduce(
    (acc, [pattern, replacement]) => acc.replace(pattern, replacement),
    String(text ?? "")
  );

// The first lines of a Cypress error, before the stack trace, shortened.
export const reasonOf = (error) => {
  const raw = typeof error === "string" ? error : (error?.message ?? "");
  const withoutStack = raw.split(/\n\s+at /)[0];
  const text = scrub(withoutStack).replace(/\s+/g, " ").trim();
  return text.length > MAX_REASON_CHARS
    ? `${text.slice(0, MAX_REASON_CHARS)}... [shortened]`
    : text || "no error message";
};

// Where in the spec the failing line is, when Cypress gives one.
const locationOf = (test) => {
  const attempts = test.attempts ?? [];
  const last = attempts[attempts.length - 1];
  const stack = last?.error?.stack ?? "";
  const match = stack.match(/(cypress\/[^\s)]+:\d+:\d+)/);
  return match ? match[1] : null;
};

export const collectFailures = (results) => {
  const specs = [];
  const rows = [];
  const runs = results?.runs ?? [];

  runs.forEach((run) => {
    const specName = run.spec?.relative ?? run.spec?.name ?? "unknown spec";
    const failedTests = (run.tests ?? [])
      .filter((test) => test.state === "failed")
      .map((test) => {
        const attempts = test.attempts ?? [];
        const last = attempts[attempts.length - 1];
        return {
          test: (test.title ?? []).join(" > "),
          reason: reasonOf(test.displayError ?? last?.error),
          location: locationOf(test),
          attempts: attempts.length || 1,
        };
      });

    // A spec that could not run at all (a syntax error, an import that throws)
    // has no failed tests, only a run-level error.
    const runError = run.error ? reasonOf(run.error) : null;

    const failedCount = run.stats?.failures ?? failedTests.length;
    rows.push({
      spec: specName.replace(/^cypress\/e2e\/spec\//, ""),
      passed: run.stats?.passes ?? 0,
      failed: failedCount,
      pending: run.stats?.pending ?? 0,
      skipped: run.stats?.skipped ?? 0,
      status: runError ? "ERROR" : failedCount > 0 ? "FAIL" : "PASS",
    });

    if (failedTests.length > 0 || runError) {
      specs.push({
        spec: specName,
        passed: run.stats?.passes ?? 0,
        failed: run.stats?.failures ?? failedTests.length,
        pending: run.stats?.pending ?? 0,
        runError,
        failedTests,
      });
    }
  });

  return {
    specs,
    rows,
    totals: {
      specs: runs.length,
      specsWithFailures: specs.length,
      tests: results?.totalTests ?? 0,
      passed: results?.totalPassed ?? 0,
      failed: results?.totalFailed ?? 0,
      pending: results?.totalPending ?? 0,
    },
  };
};

// A fixed width table of every spec that ran, with a total row.
export const formatTable = ({ rows, totals }) => {
  const header = ["Spec", "Passed", "Failed", "Pending", "Skipped", "Status"];
  const body = rows.map((r) => [
    r.spec,
    r.passed,
    r.failed,
    r.pending,
    r.skipped,
    r.status,
  ]);
  const total = [
    `TOTAL (${totals.specs} specs)`,
    totals.passed,
    totals.failed,
    totals.pending,
    rows.reduce((sum, r) => sum + r.skipped, 0),
    totals.failed > 0 ? "FAIL" : "PASS",
  ];
  const all = [header, ...body, total].map((r) => r.map(String));
  const widths = header.map((_, i) => Math.max(...all.map((r) => r[i].length)));
  const line = (r) =>
    r
      .map((cell, i) =>
        i === 0 ? cell.padEnd(widths[i]) : cell.padStart(widths[i])
      )
      .join(" | ");
  const rule = widths.map((w) => "-".repeat(w)).join("-+-");
  return [
    line(all[0]),
    rule,
    ...all.slice(1, -1).map(line),
    rule,
    line(all[all.length - 1]),
  ].join("\n");
};

export const formatReport = ({ specs, rows = [], totals }, meta = {}) => {
  const lines = [];
  lines.push("Cypress failure report");
  Object.entries(meta).forEach(([key, value]) => {
    lines.push(`${key}: ${value}`);
  });
  lines.push("");
  lines.push(
    `${totals.specs} spec(s) run, ${totals.specsWithFailures} with failures. ` +
      `Tests: ${totals.tests}, passed ${totals.passed}, failed ${totals.failed}, pending ${totals.pending}.`
  );
  lines.push("");
  if (rows.length > 0) {
    lines.push(formatTable({ rows, totals }));
    lines.push("");
  }

  if (specs.length === 0) {
    lines.push("No failures.");
    return `${lines.join("\n")}\n`;
  }

  lines.push("Failing specs");
  specs.forEach((entry) => {
    lines.push(
      `  - ${entry.spec} (${entry.failed} failed, ${entry.passed} passed, ${entry.pending} pending)`
    );
  });
  lines.push("");

  specs.forEach((entry) => {
    lines.push("=".repeat(80));
    lines.push(entry.spec);
    lines.push(
      `${entry.failed} failed, ${entry.passed} passed, ${entry.pending} pending`
    );
    if (entry.runError) {
      lines.push(`The spec did not run to the end: ${entry.runError}`);
    }
    entry.failedTests.forEach((failure, index) => {
      lines.push("");
      lines.push(`  ${index + 1}. ${failure.test}`);
      lines.push(`     reason: ${failure.reason}`);
      if (failure.location) {
        lines.push(`     at: ${failure.location}`);
      }
      if (failure.attempts > 1) {
        lines.push(`     attempts: ${failure.attempts}`);
      }
    });
    lines.push("");
  });

  return `${lines.join("\n")}\n`;
};
