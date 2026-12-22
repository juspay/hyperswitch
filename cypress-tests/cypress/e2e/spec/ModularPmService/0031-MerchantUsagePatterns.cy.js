import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import {
  pmCreate,
  pmCustomer,
  pmEligibility,
  pmGet,
  pmSavedList,
} from "../../configs/ModularPmService/Commons";

let globalState;

// Flows that live merchants on the modular payment method service use and the
// earlier specs do not exercise directly: looking a customer up by id and by
// merchant reference id, updating a saved card and reading it back, setting a
// default payment method, and the eligibility check with a saved card as the
// payment token. Listing, retrieving, creating and deleting payment methods,
// sessions and customer creation are covered in 0001 to 0030.
// Expected requests/responses live in configs/ModularPmService/Commons.js.
describe("Modular Payment Method Service - Merchant usage patterns", () => {
  let specShouldSkip = false;

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);
      globalState.set("usageReferenceId", `s2s_usage_${Date.now()}`);

      if (!globalState.get("pmServiceUrl")) {
        cy.task("cli_log", "PM_SERVICE_URL not set — skipping the spec");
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

  context("Customer lookup", () => {
    it("Create the customer with a known merchant reference id", () => {
      cy.pmCustomerCreateTest(pmCustomer.PmCustomerUsagePattern, globalState);
    });

    it("Retrieve the customer by id", () => {
      cy.pmCustomerRetrieveTest(pmCustomer.PmCustomerRetrieveById, globalState);
    });

    it("Retrieve the customer by merchant reference id", () => {
      cy.pmCustomerRetrieveTest(
        pmCustomer.PmCustomerRetrieveByReference,
        globalState
      );
    });

    it("An unknown customer id is rejected", () => {
      cy.pmCustomerRetrieveTest(
        pmCustomer.PmCustomerRetrieveUnknownId,
        globalState
      );
    });

    it("An unknown merchant reference id is rejected", () => {
      cy.pmCustomerRetrieveTest(
        pmCustomer.PmCustomerRetrieveUnknownReference,
        globalState
      );
    });
  });

  context("Update a saved card, then set it as the default", () => {
    it("Create a saved card", () => {
      cy.pmCreateTest(pmCreate.PmCreateUsagePattern, globalState);
    });

    it("The customer has one saved card", () => {
      cy.pmSavedListTest(pmSavedList.PmSavedListOne, globalState);
    });

    it("Update the holder name and nick name, then read them back", () => {
      cy.updateSavedPMCall(globalState, fixtures.paymentMethodUpdate);
      cy.pmGetTest(pmGet.PmGetAfterUpdate, globalState);
    });

    it("Set the card as the customer's default payment method", () => {
      cy.setDefaultPaymentMethodTest(globalState);
    });

    it("Setting the same default again is rejected as already default", () => {
      cy.setDefaultPaymentMethodTest(globalState);
    });
  });

  context("Eligibility check with the saved card as the payment token", () => {
    it("Create a payment intent for the customer", () => {
      cy.createPaymentIntentTest(
        fixtures.modularPmServicePaymentsCall,
        pmEligibility.Intent,
        "no_three_ds",
        "automatic",
        globalState
      );
    });

    it("The saved card is eligible", () => {
      cy.pmEligibilityTest(pmEligibility.SavedCardAllowed, globalState);
    });
  });
});
