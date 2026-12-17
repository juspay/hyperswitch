import State from "../../../../utils/State";

// Writes the merchant created by the account and connector specs to
// CANARY_OUTPUT_FILE, in the format the canary setup reads. The API key from
// the account spec expires the next day, so a non-expiring one is created here.

let globalState;

describe("Write canary merchant", () => {
  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);
    });
  });

  it("create a non-expiring API key and write the canary file", () => {
    const outputFile = Cypress.env("CANARY_OUTPUT_FILE");
    expect(outputFile, "CANARY_OUTPUT_FILE").to.be.a("string").and.not.be.empty;

    // Same auth as apiKeyCreateTest (getManagementAuthHeaders in support/commands.js).
    const managementApiKey = globalState.get("managementApiKey");
    const authHeaders = managementApiKey
      ? { "api-key": managementApiKey }
      : { Authorization: `admin-api-key=${globalState.get("adminApiKey")}` };

    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/api_keys/${globalState.get(
        "merchantId"
      )}`,
      headers: {
        "Content-Type": "application/json",
        ...authHeaders,
      },
      body: { name: "Sandbox certification canary", expiration: "never" },
      failOnStatusCode: false,
    }).then((response) => {
      expect(response.status, "API key create status").to.equal(200);

      cy.writeFile(outputFile, {
        merchant_id: globalState.get("merchantId"),
        api_key: response.body.api_key,
        publishable_key: globalState.get("publishableKey"),
        profile_id: globalState.get("profileId"),
        merchant_connector_id: globalState.get("merchantConnectorId"),
      });
    });
  });
});
