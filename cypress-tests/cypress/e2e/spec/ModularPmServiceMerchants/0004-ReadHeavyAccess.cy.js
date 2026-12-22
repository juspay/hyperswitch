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

// A merchant that mostly reads: it saves a card, takes one payment, then lists the customer's cards, retrieves the card and retrieves the payment repeatedly.
// Each spec creates its own merchant and connector and turns the modular payment
// method service on for its organization, as a merchant on the service has it.
// Expected requests/responses live in configs/ModularPmServiceMerchants/Commons.js
// and configs/ModularPmService/Commons.js.
describe("Modular Payment Method Service - Merchant use case: read-heavy access", () => {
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

  context("One card, one payment", () => {
    it("Create the customer", () => {
      cy.pmCustomerCreateTest(pmCustomer.PmCustomerUsagePattern, globalState);
    });

    it("Save a card", () => {
      cy.pmCreateTest(merchantCards.ReadHeavyCard, globalState);
    });

    it("Pay with the card -> Retrieve Payment", () => {
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        merchantCards.ReadHeavyCard,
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
