import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import {
  merchantAccount,
  pmCustomer,
  pmEligibility,
} from "../../configs/Payment/Commons";

let globalState;

// Reading the merchant account and connector accounts, and the payment methods offered for a payment.
// Uses the merchant, connector and customer that 0001 to 0003 create.
// Expected responses live in configs/Payment/Commons.js.
describe("Modular Payment Method Service - merchant account and payment methods list", () => {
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

  context("Merchant account and connector accounts", () => {
    it("Retrieve the merchant account", () => {
      cy.merchantRetrieveCall(globalState);
    });

    it("Retrieve the connector account", () => {
      cy.connectorRetrieveCall(globalState);
    });

    it("List the connector accounts of the merchant", () => {
      cy.merchantConnectorListTest(merchantAccount.ConnectorList, globalState);
    });
  });

  context("Payment methods list for a payment", () => {
    // The payment is made for a customer of this merchant, as the checkout does.
    it("Create the customer with the merchant's own reference id", () => {
      cy.pmCustomerCreateTest(
        pmCustomer.PmCustomerWithReferenceId,
        globalState
      );
    });

    it("Create the payment intent", () => {
      cy.createPaymentIntentTest(
        fixtures.modularPmServicePaymentsCall,
        pmEligibility.Intent,
        "no_three_ds",
        "automatic",
        globalState
      );
    });

    it("List the payment methods offered for the payment", () => {
      cy.merchantPaymentMethodsListTest(
        merchantAccount.PaymentMethodsList,
        globalState
      );
    });
  });
});
