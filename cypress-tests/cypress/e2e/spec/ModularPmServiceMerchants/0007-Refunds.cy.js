import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { payment_methods_enabled } from "../../configs/Payment/Commons";
import { pmCustomer, pmRefund } from "../../configs/ModularPmService/Commons";
import { merchantCards } from "../../configs/ModularPmServiceMerchants/Commons";

let globalState;

// A merchant that refunds: its customer pays 1000 with a saved card, and the merchant refunds the payment in parts until nothing is left, or in full, and reads the refunds back.
// Each spec creates its own merchant and connector and turns the modular payment
// method service on for its organization, as a merchant on the service has it.
// Expected requests/responses live in configs/ModularPmServiceMerchants/Commons.js
// and configs/ModularPmService/Commons.js.
describe("Modular Payment Method Service - Merchant use case: refunds", () => {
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

  context("Setup - the customer", () => {
    it("Create the customer", () => {
      cy.pmCustomerCreateTest(pmCustomer.PmCustomerUsagePattern, globalState);
    });
  });

  context("Partial refunds until nothing is left", () => {
    it("Save a card and pay 1000", () => {
      cy.pmCreateTest(merchantCards.RefundPartialCard, globalState);
      cy.pmPaymentTest(pmRefund.PaySaved1000, globalState);
    });

    it("Refund 300, then another 300", () => {
      cy.pmRefundTest(pmRefund.Partial300, globalState);
      cy.pmRefundTest(pmRefund.Partial300, globalState);
    });

    it("Retrieve the refund with a connector sync", () => {
      cy.pmRefundRetrieveTest(pmRefund.Retrieve, globalState);
    });

    it("Refund 500 when only 400 is left -> rejected", () => {
      cy.pmRefundTest(pmRefund.Exceeds500, globalState);
    });

    it("Refund the remaining 400", () => {
      cy.pmRefundTest(pmRefund.Remaining400, globalState);
    });

    it("List the refunds of the payment -> 3", () => {
      cy.pmRefundListTest(pmRefund.ListThree, globalState);
    });
  });

  context("Full refund", () => {
    it("Save a card and pay 1000", () => {
      cy.pmCreateTest(merchantCards.RefundFullCard, globalState);
      cy.pmPaymentTest(pmRefund.PaySaved1000, globalState);
    });

    it("Refund without an amount refunds the whole payment", () => {
      cy.pmRefundTest(pmRefund.Full, globalState);
    });

    it("Retrieve the refund with a connector sync", () => {
      cy.pmRefundRetrieveTest(pmRefund.Retrieve, globalState);
    });

    it("Refund the fully refunded payment again -> rejected", () => {
      cy.pmRefundTest(pmRefund.AgainAfterFull, globalState);
    });
  });
});
