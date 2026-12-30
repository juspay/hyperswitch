import State from "../../../../utils/State";

// Runs the certification flows as an existing, pre-provisioned merchant instead
// of creating a new one, so organization-level settings that only long-lived
// merchants carry are exercised too. Every value comes from the environment:
// CYPRESS_CANARY_MERCHANT_ID, CYPRESS_CANARY_API_KEY,
// CYPRESS_CANARY_PUBLISHABLE_KEY, CYPRESS_CANARY_PROFILE_ID and
// CYPRESS_CANARY_MERCHANT_CONNECTOR_ID.
const CANARY_KEYS = {
  merchantId: "CANARY_MERCHANT_ID",
  apiKey: "CANARY_API_KEY",
  publishableKey: "CANARY_PUBLISHABLE_KEY",
  profileId: "CANARY_PROFILE_ID",
  merchantConnectorId: "CANARY_MERCHANT_CONNECTOR_ID",
};

let globalState;

describe("Canary merchant setup", () => {
  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);
    });
  });

  after("flush global state", () => {
    cy.task("setGlobalState", globalState.data);
  });

  it("load canary merchant credentials", () => {
    const missing = Object.values(CANARY_KEYS).filter(
      (envKey) => !Cypress.env(envKey)
    );
    expect(missing, "missing canary environment variables").to.be.empty;

    for (const [stateKey, envKey] of Object.entries(CANARY_KEYS)) {
      globalState.set(stateKey, Cypress.env(envKey));
    }
  });

  it("canary connector is configured and enabled", () => {
    cy.request({
      method: "GET",
      url: `${globalState.get("baseUrl")}/account/${globalState.get(
        "merchantId"
      )}/connectors/${globalState.get("merchantConnectorId")}`,
      headers: {
        "Content-Type": "application/json",
        "api-key": globalState.get("apiKey"),
      },
      failOnStatusCode: false,
    }).then((response) => {
      expect(response.status, "connector retrieve status").to.equal(200);
      expect(response.body.connector_name, "connector_name").to.equal(
        globalState.get("connectorId")
      );
      expect(response.body.profile_id, "profile_id").to.equal(
        globalState.get("profileId")
      );
      expect(response.body.disabled, "disabled").to.not.equal(true);
    });
  });
});
