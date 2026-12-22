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

// Repeated reads: save a card, take one payment, then list the customer's cards, retrieve the card and retrieve the payment several times.
// Each spec creates its own merchant and connector and turns the modular payment
// method service on for its organization.
// Expected requests/responses live in configs/ModularPmService/Commons.js.
describe("Modular Payment Method Service - repeated reads", () => {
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

  context("One card, one payment", () => {
    it("Create the customer", () => {
      cy.pmCustomerCreateTest(
        pmCustomer.PmCustomerWithReferenceId,
        globalState
      );
    });

    it("Save a card", () => {
      cy.pmCreateTest(savedCards.ReadCard, globalState);
    });

    it("Pay with the card -> Retrieve Payment", () => {
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        savedCards.ReadCard,
        globalState
      );
    });
  });

  context("Repeated reads", () => {
    [1, 2, 3].forEach((n) => {
      it(`Read ${n}: list the saved cards, retrieve the card`, () => {
        cy.pmSavedListTest(pmSavedList.PmSavedListOne, globalState);
        cy.pmGetTest(pmGet.PmGetPersistentOwnedByCustomer, globalState);
      });
    });

    it("Retrieve the payment again", () => {
      cy.retrievePaymentCallTest({
        globalState,
        data: { Configs: {} },
        expectedIntentStatus: "succeeded",
      });
    });
  });
});
