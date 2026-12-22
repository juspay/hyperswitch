import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { payment_methods_enabled } from "../../configs/Payment/Commons";
import {
  pmCustomer,
  pmGet,
  pmSavedList,
} from "../../configs/ModularPmService/Commons";
import { merchantCards } from "../../configs/ModularPmServiceMerchants/Commons";

let globalState;

// A merchant whose returning customers are looked up by id or by its own reference id before they pay with a saved card: look up, list, update a card and read it back, pay, then add a second card and pay with that.
// Each spec creates its own merchant and connector and turns the modular payment
// method service on for its organization, as a merchant on the service has it.
// Expected requests/responses live in configs/ModularPmServiceMerchants/Commons.js
// and configs/ModularPmService/Commons.js.
describe("Modular Payment Method Service - Merchant use case: returning customer lookup", () => {
  let specShouldSkip = false;

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);
      globalState.set("usageReferenceId", `s2s_merchant_${Date.now()}`);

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

  context("Look the customer up", () => {
    it("Create the customer with the merchant's own reference id", () => {
      cy.pmCustomerCreateTest(pmCustomer.PmCustomerUsagePattern, globalState);
    });

    it("By id", () => {
      cy.pmCustomerRetrieveTest(pmCustomer.PmCustomerRetrieveById, globalState);
    });

    it("By reference id", () => {
      cy.pmCustomerRetrieveTest(
        pmCustomer.PmCustomerRetrieveByReference,
        globalState
      );
    });

    it("An unknown reference id is rejected", () => {
      cy.pmCustomerRetrieveTest(
        pmCustomer.PmCustomerRetrieveUnknownReference,
        globalState
      );
    });
  });

  context("First card", () => {
    it("Save the card", () => {
      cy.pmCreateTest(merchantCards.ReturningCardA, globalState);
    });

    it("The customer has one saved card", () => {
      cy.pmSavedListTest(pmSavedList.PmSavedListOne, globalState);
    });

    it("Update the holder name and nick name, then read them back", () => {
      cy.updateSavedPMCall(globalState, fixtures.paymentMethodUpdate);
      cy.pmGetTest(pmGet.PmGetAfterUpdate, globalState);
    });

    it("Pay with the card -> Retrieve Payment", () => {
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        merchantCards.ReturningCardA,
        globalState
      );
    });
  });

  context("Second card", () => {
    it("Save a second card", () => {
      cy.pmCreateTest(merchantCards.ReturningCardB, globalState);
    });

    it("The customer now has two saved cards", () => {
      cy.pmSavedListTest(pmSavedList.PmSavedListTwo, globalState);
    });

    it("Pay with the second card -> Retrieve Payment", () => {
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        merchantCards.ReturningCardB,
        globalState
      );
    });
  });
});
