import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { payment_methods_enabled } from "../../configs/Payment/Commons";
import {
  pmCustomer,
  pmGet,
  pmSavedList,
} from "../../configs/ModularPmService/Commons";
import { getSavedCards } from "../../configs/ModularPmService/Utils";

let globalState;
let savedCards;

// A customer looked up by id or by reference id, with saved cards: look up, update a card and read it back, pay, list, then add a second card and pay with that.
// Each spec creates its own merchant and connector and turns the modular payment
// method service on for its organization.
// Expected requests/responses live in configs/ModularPmService/Commons.js.
describe("Modular Payment Method Service - customer lookup and saved cards", () => {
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

  context("Look the customer up", () => {
    it("Create the customer with the merchant's own reference id", () => {
      cy.pmCustomerCreateTest(
        pmCustomer.PmCustomerWithReferenceId,
        globalState
      );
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
      cy.pmCreateTest(savedCards.FirstCard, globalState);
    });

    it("Update the holder name and nick name, then read them back", () => {
      cy.updateSavedPMCall(globalState, fixtures.paymentMethodUpdate);
      cy.pmGetTest(pmGet.PmGetAfterUpdate, globalState);
    });

    it("Pay with the card -> Retrieve Payment", () => {
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        savedCards.FirstCard,
        globalState
      );
    });

    // A saved card is listed once its first payment has made it active.
    it("The customer has one saved card", () => {
      cy.pmSavedListTest(pmSavedList.PmSavedListOne, globalState);
    });
  });

  context("Second card", () => {
    it("Save a second card", function () {
      if (!savedCards.SecondCard) this.skip();
      cy.pmCreateTest(savedCards.SecondCard, globalState);
    });

    it("Pay with the second card -> Retrieve Payment", function () {
      if (!savedCards.SecondCard) this.skip();
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        savedCards.SecondCard,
        globalState
      );
    });

    it("The customer now has two saved cards", function () {
      if (!savedCards.SecondCard) this.skip();
      cy.pmSavedListTest(pmSavedList.PmSavedListTwo, globalState);
    });
  });
});
