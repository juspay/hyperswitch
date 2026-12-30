// Tracks which payment method flow the router uses for the org / merchant a
// test runs against, so every test is labelled with the flow it actually ran
// under ("modular" or "legacy") rather than a run-wide guess. The
// dashboard's "Config" filter reads that label.
//
// The switch is the superposition flag below, set per org (or merchant) by
// specs through cy.setSuperpositionConfigs. Its context outlives the spec,
// but most specs create a fresh merchant, and with it a fresh org, where the
// flag is back at its default. So the label is looked up per test, against
// the org and merchant ids the run is using at that moment:
// - flows by scope are kept node-side (tasks in cypress.config.js) for the
//   whole run and loaded into the browser at the start of each spec
// - State.set reports organizationId / merchantId changes here
// - a test with no flow recorded for its org / merchant gets null, and the
//   report falls back to the run's PM_FLOW
//
// Like RequestIdTracker.js, the browser copy lives on the shared `Cypress`
// object because the support file and each spec are bundled separately.

export const PM_MODULAR_FLAG = "system.should_call_pm_modular_service";

const STORE_KEY = "__hsPmFlow";

// The flag is a boolean config; a string "true" is accepted in case a spec
// passes it that way. Anything else turns the modular service off.
export function flowOf(flagValue) {
  return flagValue === true || flagValue === "true" ? "modular" : "legacy";
}

// Key a superposition context the flag was set in. Shared with
// cypress.config.js.
export function pmFlowScope(context) {
  if (context && context.organization_id) {
    return `org:${context.organization_id}`;
  }
  if (context && context.provider_merchant_id) {
    return `merchant:${context.provider_merchant_id}`;
  }
  return "workspace";
}

// Flow for the given ids, or null when none was recorded for them
export function resolvePmFlow(flows, { organizationId, merchantId } = {}) {
  return (
    (organizationId && flows[`org:${organizationId}`]) ||
    (merchantId && flows[`merchant:${merchantId}`]) ||
    flows.workspace ||
    null
  );
}

function store() {
  if (!Cypress[STORE_KEY]) {
    Cypress[STORE_KEY] = { flows: {}, organizationId: null, merchantId: null };
  }
  return Cypress[STORE_KEY];
}

// Start of a spec: flows recorded by earlier specs of this run
export function loadPmFlows(flows) {
  store().flows = { ...(flows || {}) };
}

export function recordPmFlowLocally(context, flow) {
  store().flows[pmFlowScope(context)] = flow;
}

export function clearPmFlowLocally(context) {
  delete store().flows[pmFlowScope(context)];
}

// Called from State whenever the run's org or merchant changes
export function notePmFlowIds(key, value) {
  if (key === "organizationId" || key === "merchantId") {
    store()[key] = value || null;
  }
}

export function getPmFlow() {
  const { flows, organizationId, merchantId } = store();
  return resolvePmFlow(flows, { organizationId, merchantId });
}
