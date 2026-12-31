// Collects the x-request-id of every API response seen during the current
// test attempt, so failed tests can carry them into the report (and from
// there onto the dashboard) for log lookup.
//
// Reset in `test:before:run` and read in `test:after:run` (cypress/support/e2e.js).
//
// The list lives on the shared `Cypress` object rather than in module scope:
// the support file and each spec are bundled separately, so a module-level
// variable would be a different copy depending on who imported it.

const STORE_KEY = "__hsRequestIds";

function store() {
  if (!Array.isArray(Cypress[STORE_KEY])) {
    Cypress[STORE_KEY] = [];
  }
  return Cypress[STORE_KEY];
}

export function recordRequestId(xRequestId) {
  const requestIds = store();
  if (xRequestId && !requestIds.includes(xRequestId)) {
    requestIds.push(xRequestId);
  }
}

export function resetRequestIds() {
  Cypress[STORE_KEY] = [];
}

export function getRequestIds() {
  return [...store()];
}
