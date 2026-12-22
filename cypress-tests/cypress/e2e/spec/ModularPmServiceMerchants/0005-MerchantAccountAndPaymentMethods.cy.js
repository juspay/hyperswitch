import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { payment_methods_enabled } from "../../configs/Payment/Commons";
import { pmEligibility } from "../../configs/ModularPmService/Commons";
import { merchantAccount } from "../../configs/ModularPmServiceMerchants/Commons";

let globalState;

// A merchant reads its own merchant account and connector accounts, and its checkout reads the payment methods offered for a payment.
// Each spec creates its own merchant and connector and turns the modular payment
// method service on for its organization, as a merchant on the service has it.
// Expected responses live in configs/ModularPmServiceMerchants/Commons.js and
// configs/ModularPmService/Commons.js.
describe("Modular Payment Method Service - Merchant use case: merchant account and payment methods list", () => {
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
