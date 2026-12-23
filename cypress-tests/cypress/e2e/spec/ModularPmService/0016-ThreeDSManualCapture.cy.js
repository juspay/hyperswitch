import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import {} from "../../configs/Payment/Commons";
import getConnectorDetails, * as utils from "../../configs/Payment/Utils";

let globalState;

// A card payment that needs a 3DS challenge, authorised and then captured.
// Uses the merchant, connector and customer that 0001 to 0003 create.
describe("Modular Payment Method Service - 3DS payment with manual capture", () => {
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

  context("3DS payment, manual capture", () => {
    let shouldContinue = true;

    it("Create the payment", () => {
      const data = connectorEntry("PaymentIntent");
      cy.createPaymentIntentTest(
        fixtures.createPaymentBody,
        data,
        "three_ds",
        "manual",
        globalState
      );
      shouldContinue = utils.should_continue_further(data);
    });

    it("Confirm the payment -> requires_customer_action", () => {
      if (!shouldContinue) return;
      const data = connectorEntry("3DSManualCapture");
      cy.confirmCallTest(fixtures.confirmBody, data, true, globalState);
      shouldContinue = utils.should_continue_further(data);
    });

    it("Complete the 3DS challenge", () => {
      if (!shouldContinue) return;
      cy.handleRedirection(globalState, fixtures.confirmBody["return_url"]);
    });

    it("Retrieve the payment", () => {
      if (!shouldContinue) return;
      cy.retrievePaymentCallTest({
        globalState,
        data: connectorEntry("3DSManualCapture"),
      });
    });

    it("Capture the payment", () => {
      if (!shouldContinue) return;
      const data = connectorEntry("Capture");
      cy.captureCallTest(fixtures.captureBody, data, globalState);
      shouldContinue = utils.should_continue_further(data);
    });

    it("Retrieve the payment after the capture", () => {
      if (!shouldContinue) return;
      cy.retrievePaymentCallTest({
        globalState,
        data: connectorEntry("Capture"),
      });
    });
  });
});
