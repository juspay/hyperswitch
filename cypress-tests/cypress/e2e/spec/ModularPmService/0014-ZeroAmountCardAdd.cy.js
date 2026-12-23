import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { pmCustomer, pmSessionPayment } from "../../configs/Payment/Commons";

let globalState;

// A zero amount payment for later use, created to collect a card and then cancelled.
// Uses the merchant, connector and customer that 0001 to 0003 create.
describe("Modular Payment Method Service - zero amount payment that collects a card", () => {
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

  context("Zero amount payment, then cancelled", () => {
    it("Create the customer", () => {
      cy.pmCustomerCreateTest(
        pmCustomer.PmCustomerWithReferenceId,
        globalState
      );
    });

    it("Create the zero amount payment for later use -> requires_payment_method", () => {
      cy.createPaymentIntentTest(
        fixtures.modularPmServicePaymentsCall,
        pmSessionPayment.PmSessionPaymentCardAddIntent,
        "no_three_ds",
        "automatic",
        globalState
      );
    });

    it("Cancel the payment -> cancelled", () => {
      cy.voidCallTest(
        pmSessionPayment.PmSessionPaymentVoidAfterAuthorisation.Request,
        pmSessionPayment.PmSessionPaymentVoidAfterAuthorisation,
        globalState
      );
    });
  });
});
