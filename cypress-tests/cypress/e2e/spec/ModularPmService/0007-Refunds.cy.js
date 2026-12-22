import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import {
  payment_methods_enabled,
  pmCustomer,
} from "../../configs/Payment/Commons";
import getConnectorDetails, * as utils from "../../configs/Payment/Utils";

let globalState;
let savedCards;

// The amount the v1 refund configs refund against (Payment/Commons.js).
const paymentAmount = 6000;

// Refunds: a customer pays with a saved card, and the payment is refunded in parts, or in full, with the refund configs of the connector under test (configs/Payment), and the refunds are read back.
// Each spec creates its own merchant and connector and turns the modular payment
// method service on for its organization.
// Expected requests/responses live in configs/Payment/Commons.js.
describe("Modular Payment Method Service - refunds", () => {
  let specShouldSkip = false;

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);
      savedCards = utils.getSavedCards(globalState.get("connectorId"));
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

  const payWithSavedCard = () =>
    cy.pmPayWithPmIdTest(
      { ...fixtures.modularPmServicePaymentsCall, amount: paymentAmount },
      savedCards.RefundCard,
      globalState
    );

  const refund = (entry) => {
    const data = getConnectorDetails(globalState.get("connectorId"))["card_pm"][
      entry
    ];
    cy.refundCallTest(fixtures.refundBody, data, globalState);
    return data;
  };

  const syncRefund = () => {
    const data = getConnectorDetails(globalState.get("connectorId"))["card_pm"][
      "SyncRefund"
    ];
    cy.syncRefundCallTest(data, globalState);
  };

  context("Partial refunds", () => {
    let shouldContinue = true;

    beforeEach(function () {
      if (!shouldContinue) {
        this.skip();
      }
    });

    it("Save a card and pay with it", () => {
      cy.pmCreateTest(savedCards.RefundCard, globalState);
      payWithSavedCard();
    });

    it("Partial refund", () => {
      shouldContinue = utils.should_continue_further(refund("PartialRefund"));
    });

    it("Partial refund - 2nd attempt", () => {
      shouldContinue = utils.should_continue_further(refund("PartialRefund"));
    });

    it("Sync refund", () => {
      syncRefund();
    });

    it("List the refunds", () => {
      cy.listRefundCallTest(fixtures.listRefundCall, globalState);
    });
  });

  context("Full refund", () => {
    let shouldContinue = true;

    beforeEach(function () {
      if (!shouldContinue) {
        this.skip();
      }
    });

    it("Pay again with the same saved card", () => {
      payWithSavedCard();
    });

    it("Full refund", () => {
      shouldContinue = utils.should_continue_further(refund("Refund"));
    });

    it("Sync refund", () => {
      syncRefund();
    });
  });
});
