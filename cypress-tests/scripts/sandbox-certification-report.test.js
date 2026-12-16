// Self-check for the certification status rules: node scripts/sandbox-certification-report.test.js
import assert from "assert/strict";

import {
  buildCertification,
  CERTIFIED,
  FAILED,
  flowName,
  flowsFromReport,
  flowStatus,
  NOT_RUN,
} from "./sandbox-certification-report.js";

assert.equal(flowStatus([{ state: "passed" }]), CERTIFIED);
assert.equal(flowStatus([{ state: "passed" }, { state: "failed" }]), FAILED);
assert.equal(flowStatus([{ state: "passed" }, { state: "skipped" }]), FAILED);
assert.equal(flowStatus([{ state: "pending" }]), NOT_RUN);
assert.equal(flowStatus([]), NOT_RUN);

const report = {
  results: [
    {
      file: "cypress/e2e/spec/SandboxCertification/1-Flows/06-Refunds.cy.js",
      suites: [
        {
          title: "Card - Refund flow - No 3DS",
          tests: [{ title: "a", state: "passed" }],
          suites: [
            {
              title: "nested",
              tests: [
                {
                  title: "b",
                  fullTitle: "Refunds nested b",
                  state: "failed",
                  err: { message: "expected 200\nstack" },
                },
              ],
            },
          ],
        },
      ],
    },
    {
      file: "cypress/e2e/spec/SandboxCertification/1-Flows/08-SaveCard.cy.js",
      suites: [{ title: "x", tests: [{ title: "c", state: "passed" }] }],
    },
  ],
};

assert.equal(
  flowName("1-Flows/10-RecurringChargeWithSavedPaymentMethod.cy.js"),
  "Recurring charge with saved payment method"
);

const flows = flowsFromReport(report);
assert.deepEqual(
  flows.map((f) => [f.flow, f.status, f.passed, f.total]),
  [
    ["Refunds", FAILED, 1, 2],
    ["Save card", CERTIFIED, 1, 1],
  ]
);
assert.deepEqual(flows[0].failures, [
  { test: "Refunds nested b", error: "expected 200" },
]);

assert.equal(
  buildCertification([{ merchant: "m", flows }], {}).certified,
  false
);
assert.equal(
  buildCertification([{ merchant: "m", flows: [flows[1]] }], {}).certified,
  true
);
// A merchant whose reports are missing is never certified.
assert.equal(
  buildCertification(
    [
      { merchant: "m", flows: [flows[1]] },
      { merchant: "empty", flows: [] },
    ],
    {}
  ).certified,
  false
);

// eslint-disable-next-line no-console
console.log("sandbox-certification-report self-check passed");
