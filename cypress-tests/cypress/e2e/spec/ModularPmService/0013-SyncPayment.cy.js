import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import {} from "../../configs/Payment/Commons";
import getConnectorDetails, * as utils from "../../configs/Payment/Utils";

let globalState;

// A manual capture payment that is created and never confirmed stays in requires_payment_method.
// Uses the merchant, connector and customer that 0001 to 0003 create.
describe("Modular Payment Method Service - retrieve a payment that is not confirmed", () => {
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

  const connectorEntry = (name) =>
    getConnectorDetails(globalState.get("connectorId"))["card_pm"][name];

  context("Payment left unconfirmed", () => {
    it("Create a manual capture payment and retrieve it -> requires_payment_method", () => {
      const data = connectorEntry("PaymentIntent");
      cy.createPaymentIntentTest(
        fixtures.createPaymentBody,
        data,
        "no_three_ds",
        "manual",
        globalState
      );
      if (utils.should_continue_further(data)) {
        // An unconfirmed payment has no billing address yet.
        cy.retrievePaymentCallTest({
          globalState,
          data: {
            ...data,
            Configs: { ...data.Configs, skipBillingAssertion: true },
          },
        });
      }
    });
  });
});
