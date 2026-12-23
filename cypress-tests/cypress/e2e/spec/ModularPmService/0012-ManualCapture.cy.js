import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import {} from "../../configs/Payment/Commons";
import getConnectorDetails, * as utils from "../../configs/Payment/Utils";

let globalState;

// A payment authorised with manual capture, of which only part of the amount is captured.
// Uses the merchant, connector and customer that 0001 to 0003 create.
describe("Modular Payment Method Service - manual capture and partial capture", () => {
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

  context("Partial capture", () => {
    let shouldContinue = true;

    it("Create and confirm the payment -> requires_capture", () => {
      const data = connectorEntry("No3DSManualCapture");
      cy.createConfirmPaymentTest(
        fixtures.createConfirmPaymentBody,
        data,
        "no_three_ds",
        "manual",
        globalState
      );
      shouldContinue = utils.should_continue_further(data);
    });

    it("Retrieve the payment", () => {
      if (!shouldContinue) return;
      cy.retrievePaymentCallTest({
        globalState,
        data: connectorEntry("No3DSManualCapture"),
      });
    });

    it("Capture part of the amount", () => {
      if (!shouldContinue) return;
      const data = connectorEntry("PartialCapture");
      cy.captureCallTest(fixtures.captureBody, data, globalState);
      shouldContinue = utils.should_continue_further(data);
    });

    it("Retrieve the payment after the partial capture", () => {
      if (!shouldContinue) return;
      cy.retrievePaymentCallTest({
        globalState,
        data: connectorEntry("PartialCapture"),
      });
    });
  });
});
