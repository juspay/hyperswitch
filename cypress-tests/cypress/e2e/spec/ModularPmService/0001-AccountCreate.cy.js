import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";

let globalState;

// Creates the merchant and its API key, and turns the modular payment method service on for its organization.
// Like v1's 01 to 03 setup specs, 0001 to 0003 run once and the specs after
// them use the merchant, connector and customer they leave in the global state.
describe("Modular Payment Method Service - account create", () => {
  let specShouldSkip = false;

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);
      globalState.set("referenceId", `ref_${Date.now()}`);

      if (!globalState.get("pmServiceUrl")) {
        cy.task("cli_log", "PM_SERVICE_URL not set — skipping the spec");
        specShouldSkip = true;
        return;
      }
      if (!globalState.get("superpositionBaseUrl")) {
        cy.task("cli_log", "Superposition not configured — skipping the spec");
        specShouldSkip = true;
      }
    });
  });

  beforeEach(function () {
    if (specShouldSkip) {
      this.skip();
    }
  });

  afterEach("flush global state", () => {
    cy.task("setGlobalState", globalState.data);
  });

  it("merchant create call", () => {
    cy.merchantCreateCallTest(fixtures.merchantCreateBody, globalState);
  });

  it("API key create call", () => {
    cy.apiKeyCreateTest(fixtures.apiKeyCreateBody, globalState);
  });

  it("org - enable the modular payment method service", () => {
    cy.setSuperpositionConfigs(
      globalState,
      { "system.should_call_pm_modular_service": true },
      { organization_id: globalState.get("organizationId") }
    );
  });
});
