import * as fixtures from "../../../../fixtures/imports";
import State from "../../../../utils/State";

// Confirms the canary organization still has its flags on (see
// FlaggedCanaryBootstrap), then creates the customer the flows pay with
// through the payment method service, the only route such merchants have.

let globalState;

describe("Flagged canary organization", () => {
  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);
    });
  });

  after("flush global state", () => {
    cy.task("setGlobalState", globalState.data);
  });

  it("legacy customer route answers Deprecated route", () => {
    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/customers`,
      headers: {
        "Content-Type": "application/json",
        "api-key": globalState.get("apiKey"),
      },
      body: { name: "Sandbox certification" },
      failOnStatusCode: false,
    }).then((response) => {
      expect(response.status, "legacy customer create status").to.equal(403);
      expect(response.body.error.code, "error code").to.equal("IR_22");
    });
  });

  it("payment for an unknown customer is rejected", () => {
    cy.request({
      method: "POST",
      url: `${globalState.get("baseUrl")}/payments`,
      headers: {
        "Content-Type": "application/json",
        "api-key": globalState.get("apiKey"),
      },
      body: {
        amount: 100,
        currency: "USD",
        customer_id: `cert_unknown_${Date.now()}`,
        profile_id: globalState.get("profileId"),
      },
      failOnStatusCode: false,
    }).then((response) => {
      expect(response.status, "payment create status").to.equal(404);
      expect(response.body.error.code, "error code").to.equal("HE_02");
    });
  });

  it("create customer through the payment method service", () => {
    globalState.set("customerId", undefined);
    cy.customerCreateCall(globalState, fixtures.customerCreate).then(() => {
      expect(globalState.get("customerId"), "customer id").to.be.a("string").and
        .not.be.empty;
    });
  });
});
