// Tracks which payment method flow the router uses for the run's org, so
// every test is labelled with the flow it actually ran under ("modular" or
// "legacy") rather than a run-wide guess. The dashboard's "Config" filter
// reads that label.
//
// The switch is the superposition flag below. It is set per org by specs
// (cy.setSuperpositionConfigs) and outlives the spec that set it, so the
// value is kept node-side (tasks in cypress.config.js) and loaded at the
// start of each spec, then updated in the browser whenever a spec changes it.
//
// Like RequestIdTracker.js, the browser copy lives on the shared `Cypress`
// object because the support file and each spec are bundled separately.

export const PM_MODULAR_FLAG = "system.should_call_pm_modular_service";

const STORE_KEY = "__hsPmFlow";

export function flowOf(flagValue) {
  return flagValue === true || flagValue === "true" ? "modular" : "legacy";
}

// null = no spec has set the flag for this org; the report falls back to the
// run's PM_FLOW then
export function setPmFlow(flow) {
  Cypress[STORE_KEY] = flow || null;
}

export function getPmFlow() {
  return Cypress[STORE_KEY] || null;
}
