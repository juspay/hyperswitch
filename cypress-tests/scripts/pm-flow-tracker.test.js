// Tests for cypress/utils/PmFlowTracker.js, the per-test PM flow label.
// Run with `npm run test:scripts`.

import assert from "node:assert/strict";
import { beforeEach, describe, it } from "node:test";
import {
  clearPmFlowLocally,
  flowOf,
  getPmFlow,
  loadPmFlows,
  notePmFlowIds,
  pmFlowScope,
  recordPmFlowLocally,
  resolvePmFlow,
} from "../cypress/utils/PmFlowTracker.js";

// The tracker keeps its browser copy on the Cypress object; a fresh one per
// test stands in for a new spec's page
beforeEach(() => {
  globalThis.Cypress = {};
});

// What State does when a spec starts from the node's global state and when
// it creates a merchant
function useIds(organizationId, merchantId) {
  notePmFlowIds("organizationId", organizationId);
  notePmFlowIds("merchantId", merchantId);
}

describe("PmFlowTracker", () => {
  it("reads the flag value", () => {
    assert.equal(flowOf(true), "modular");
    assert.equal(flowOf("true"), "modular");
    assert.equal(flowOf(false), "legacy");
    assert.equal(flowOf(undefined), "legacy");
  });

  it("keys contexts by org, then merchant", () => {
    assert.equal(pmFlowScope({ organization_id: "org_1" }), "org:org_1");
    assert.equal(
      pmFlowScope({ provider_merchant_id: "mer_1" }),
      "merchant:mer_1"
    );
    assert.equal(pmFlowScope({}), "workspace");
  });

  it("has no label before the flag is set", () => {
    useIds("org_1", "mer_1");
    assert.equal(getPmFlow(), null);
  });

  it("labels tests on the org the flag was set for", () => {
    useIds("org_1", "mer_1");
    recordPmFlowLocally({ organization_id: "org_1" }, "modular");
    assert.equal(getPmFlow(), "modular");
  });

  it("does not carry a flow to a spec that creates a new org", () => {
    // Spec A set the flag for its org; the node side keeps it for the run
    const flows = { "org:org_1": "modular" };

    // Spec B starts from the node's state, still on spec A's org...
    loadPmFlows(flows);
    useIds("org_1", "mer_1");
    assert.equal(getPmFlow(), "modular");

    // ...then creates a merchant, which brings a new org with the flag at
    // its default
    useIds("org_2", "mer_2");
    assert.equal(getPmFlow(), null);
  });

  it("carries a flow to a later spec on the same org", () => {
    loadPmFlows({ "org:org_1": "modular" });
    useIds("org_1", "mer_1");
    assert.equal(getPmFlow(), "modular");
  });

  it("falls back to the merchant, then the workspace", () => {
    const flows = { "merchant:mer_1": "modular", workspace: "legacy" };
    assert.equal(
      resolvePmFlow(flows, { organizationId: "org_1", merchantId: "mer_1" }),
      "modular"
    );
    assert.equal(
      resolvePmFlow(flows, { organizationId: "org_1", merchantId: "mer_2" }),
      "legacy"
    );
  });

  it("forgets a flow when its context is deleted", () => {
    useIds("org_1", "mer_1");
    recordPmFlowLocally({ organization_id: "org_1" }, "modular");
    clearPmFlowLocally({ organization_id: "org_1" });
    assert.equal(getPmFlow(), null);
  });
});
