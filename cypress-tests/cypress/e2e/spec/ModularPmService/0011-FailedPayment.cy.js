import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import {} from "../../configs/Payment/Commons";
import getConnectorDetails, * as utils from "../../configs/Payment/Utils";

let globalState;

// A payment confirmed with a card the connector declines: it ends failed.
// Uses the merchant, connector and customer that 0001 to 0003 create.
describe("Modular Payment Method Service - payment with a declined card", () => {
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

  context("Card declined", () => {
    let shouldContinue = true;

    it("Create the payment", () => {
      const data = connectorEntry("PaymentIntent");
      cy.createPaymentIntentTest(
        fixtures.createPaymentBody,
        data,
        "no_three_ds",
        "automatic",
        globalState
      );
      shouldContinue = utils.should_continue_further(data);
    });

    it("Confirm with a card that is declined -> failed", () => {
      if (!shouldContinue) return;
      const data = connectorEntry("No3DSFailPayment");
      cy.confirmCallTest(fixtures.confirmBody, data, true, globalState);
      shouldContinue = utils.should_continue_further(data);
    });

    it("Retrieve the payment -> failed", () => {
      if (!shouldContinue) return;
      cy.retrievePaymentCallTest({
        globalState,
        data: connectorEntry("No3DSFailPayment"),
      });
    });
  });
});
