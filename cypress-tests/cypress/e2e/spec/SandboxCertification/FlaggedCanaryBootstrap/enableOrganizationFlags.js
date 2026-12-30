import State from "../../../../utils/State";

// Turns on, for the new merchant's organization only, settings some merchants
// run with and a merchant created with defaults never exercises:
// - customers and saved payment methods go through the payment method
//   service, and the legacy routes answer "Deprecated route";
// - a payment naming a customer that does not exist is rejected instead of
//   creating that customer.
const ORGANIZATION_FLAGS = {
  "system.should_call_pm_modular_service": true,
  "payments.block_implicit_customer_creation": true,
};

let globalState;

describe("Enable organization flags", () => {
  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);
    });
  });

  after("flush global state", () => {
    cy.task("setGlobalState", globalState.data);
  });

  it("enable the flags for the canary organization", () => {
    // setSuperpositionConfigs skips silently without these; a canary without
    // its flags would certify nothing new.
    for (const key of [
      "superpositionBaseUrl",
      "superpositionSecret",
      "superpositionAuthToken",
      "organizationId",
    ]) {
      expect(globalState.get(key), key).to.be.a("string").and.not.be.empty;
    }

    cy.setSuperpositionConfigs(globalState, ORGANIZATION_FLAGS, {
      organization_id: globalState.get("organizationId"),
    });
    cy.waitForConfigPropagation(
      globalState,
      404,
      "block_implicit_customer_creation"
    );
  });
});
