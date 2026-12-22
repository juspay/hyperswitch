import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { payment_methods_enabled } from "../../configs/Payment/Commons";
import { pmCustomer, pmRefund } from "../../configs/ModularPmService/Commons";
import { getSavedCards } from "../../configs/ModularPmService/Utils";

let globalState;
let savedCards;

// Connectors that accept one partial refund per payment; the steps that need a second refund are skipped for them, as Payment/Zift.js does.
const SINGLE_PARTIAL_REFUND_CONNECTORS = ["zift"];
const singlePartialRefundOnly = () =>
  SINGLE_PARTIAL_REFUND_CONNECTORS.includes(globalState.get("connectorId"));

// Refunds: a customer pays 1000 with a saved card, and the payment is refunded in parts until nothing is left, or in full, and the refunds are read back.
// Each spec creates its own merchant and connector and turns the modular payment
// method service on for its organization.
// Expected requests/responses live in configs/ModularPmService/Commons.js.
describe("Modular Payment Method Service - refunds", () => {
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

  context("Setup - the customer", () => {
    it("Create the customer", () => {
      cy.pmCustomerCreateTest(
        pmCustomer.PmCustomerWithReferenceId,
        globalState
      );
    });
  });

  context("Partial refunds until nothing is left", () => {
    it("Save a card and pay 1000", () => {
      cy.pmCreateTest(savedCards.RefundCard, globalState);
      cy.pmPaymentTest(pmRefund.PaySaved1000, globalState);
    });

    it("Refund 300", () => {
      cy.pmRefundTest(pmRefund.Partial300, globalState);
    });

    it("Refund another 300", function () {
      if (singlePartialRefundOnly()) this.skip();
      cy.pmRefundTest(pmRefund.Partial300, globalState);
    });

    it("Retrieve the refund with a connector sync", () => {
      cy.pmRefundRetrieveTest(pmRefund.Retrieve, globalState);
    });

    it("Refund 500 when only 400 is left -> rejected", function () {
      if (singlePartialRefundOnly()) this.skip();
      cy.pmRefundTest(pmRefund.Exceeds500, globalState);
    });

    it("Refund the remaining 400", function () {
      if (singlePartialRefundOnly()) this.skip();
      cy.pmRefundTest(pmRefund.Remaining400, globalState);
    });

    it("List the refunds of the payment -> 3", function () {
      if (singlePartialRefundOnly()) this.skip();
      cy.pmRefundListTest(pmRefund.ListThree, globalState);
    });
  });

  context("Full refund", () => {
    it("Pay 1000 again with the same saved card", () => {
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
