import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { payment_methods_enabled } from "../../configs/Payment/Commons";
import {
  pmCardDelete,
  pmCustomer,
  pmEligibility,
  pmGet,
  pmSavedList,
} from "../../configs/ModularPmService/Commons";
import { getSavedCards } from "../../configs/ModularPmService/Utils";

let globalState;
let savedCards;

// Checkout with a saved card: create the customer with a reference id and look it up by that id, save a card, run the eligibility check with it as the payment token, pay with it, list it, set it as the default and delete it.
// Each spec creates its own merchant and connector and turns the modular payment
// method service on for its organization.
// Expected requests/responses live in configs/ModularPmService/Commons.js.
describe("Modular Payment Method Service - checkout with a saved card", () => {
  let specShouldSkip = false;

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);
      savedCards = getSavedCards(globalState.get("connectorId"));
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

  context(
    "Setup - merchant, api key, connector account and modular service",
    () => {
      it("merchant create call", () => {
        cy.merchantCreateCallTest(fixtures.merchantCreateBody, globalState);
      });

      it("API key create call", () => {
        cy.apiKeyCreateTest(fixtures.apiKeyCreateBody, globalState);
      });

      it("Connector create call", () => {
        cy.createConnectorCallTest(
          "payment_processor",
          fixtures.createConnectorBody,
          payment_methods_enabled,
          globalState
        );
      });

      it("org - enable the modular payment method service", () => {
        cy.setSuperpositionConfigs(
          globalState,
          { "system.should_call_pm_modular_service": true },
          { organization_id: globalState.get("organizationId") }
        );
      });
    }
  );

  context("Customer", () => {
    it("Create the customer with the merchant's own reference id", () => {
      cy.pmCustomerCreateTest(
        pmCustomer.PmCustomerWithReferenceId,
        globalState
      );
    });

    it("Look the customer up by reference id", () => {
      cy.pmCustomerRetrieveTest(
        pmCustomer.PmCustomerRetrieveByReference,
        globalState
      );
    });
  });

  context("Saved card", () => {
    it("Save a card for the customer", () => {
      cy.pmCreateTest(savedCards.CheckoutCard, globalState);
    });
  });

  context("Checkout", () => {
    it("Create the payment intent", () => {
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

    it("Pay with the saved card -> Retrieve Payment", () => {
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        savedCards.CheckoutCard,
        globalState
      );
    });

    // A saved card is listed once its first payment has made it active.
    it("The customer has one saved card", () => {
      cy.pmSavedListTest(pmSavedList.PmSavedListOne, globalState);
    });
  });

  context("Manage the card", () => {
    it("Set the card as the default payment method", () => {
      cy.setDefaultPaymentMethodTest(globalState);
    });

    it("Setting the same default again is rejected as already default", () => {
      cy.setDefaultPaymentMethodTest(globalState);
    });

    it("Delete the card", () => {
      cy.pmDeleteTest(pmCardDelete.CheckoutCard, globalState);
    });

    it("The deleted card is gone", () => {
      cy.pmGetTest(pmGet.PmGetNotFound, globalState);
    });
  });
});
