import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { isModularPmFlow } from "../../../utils/modularPmFlow";
import { payment_methods_enabled } from "../../configs/Payment/Commons";
import {
  pmCreate,
  pmCvcAtConfirm,
} from "../../configs/ModularPmService/Commons";

let globalState;

// Follow-up to 0018 (card CVC variations): pays saved cards with and without a
// CVC at confirm while `payments.requires_cvv` is on and off. With it on a
// payment without a CVC must be rejected (a 4xx, never a 500); with it off the
// CVC is not read, so the payment goes through with or without one. The flag is
// scoped to the merchant, so the spec creates its own merchant and connector.
// Expected requests/responses live in configs/ModularPmService/Commons.js.
describe("Modular Payment Method Service - Card CVC with requires_cvv on and off", () => {
  let specShouldSkip = false;
  const setRequiresCvv = (value) =>
    cy.setSuperpositionConfig(globalState, "payments.requires_cvv", value, {
      provider_merchant_id: globalState.get("merchantId"),
      processor_merchant_id: globalState.get("merchantId"),
    });

  // A new customer, so each context can save the same cards again.
  const newCustomer = () =>
    cy.customerCreateCall(globalState, fixtures.customerCreate);

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);

      if (!isModularPmFlow(globalState)) {
        cy.task(
          "cli_log",
          "PM_FLOW=modular and PM_CARD_MODE=raw_card not set — skipping the spec"
        );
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

  context("Setup - merchant, api key, connector account", () => {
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
  });

  context("requires_cvv on (default)", () => {
    it("merchant - requires_cvv on, new customer", () => {
      setRequiresCvv(true);
      newCustomer();
    });

    it("Card saved without a CVC, paid with a CVC -> retrieve", () => {
      cy.pmCreateTest(pmCreate.PmCreateNoCvcPayWithCvc, globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreateNoCvcPayWithCvc,
        globalState,
        "123"
      );
    });

    it("Card saved with a CVC, paid with it -> retrieve", () => {
      cy.pmCreateTest(pmCreate.PmCreatePersistent, globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreatePersistent,
        globalState
      );
    });

    it("Card saved without a CVC, paid with no CVC -> rejected", () => {
      cy.pmCreateTest(pmCreate.PmCreateNoCvc, globalState);
      cy.pmSavedCardConfirmTest(
        fixtures.modularPmServicePaymentsCall,
        pmCvcAtConfirm.MissingCvcRejected,
        globalState
      );
    });

    it("Card saved with a CVC, paid with no CVC -> rejected", () => {
      cy.pmCreateTest(pmCreate.PmCreateWithCvcPayWithoutCvc, globalState);
      cy.pmSavedCardConfirmTest(
        fixtures.modularPmServicePaymentsCall,
        pmCvcAtConfirm.MissingCvcRejected,
        globalState
      );
    });

    it("Card saved without a CVC, paid with an empty CVC -> fails at the connector", () => {
      cy.pmCreateTest(pmCreate.PmCreateNoCvcNoHolderName, globalState);
      cy.pmSavedCardConfirmTest(
        fixtures.modularPmServicePaymentsCall,
        pmCvcAtConfirm.EmptyCvcFailsAtConnector,
        globalState
      );
    });
  });

  context("requires_cvv off", () => {
    it("merchant - requires_cvv off, new customer", () => {
      setRequiresCvv(false);
      newCustomer();
    });

    it("Card saved without a CVC, paid with no CVC -> retrieve", () => {
      cy.pmCreateTest(pmCreate.PmCreateNoCvc, globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreateNoCvc,
        globalState
      );
    });

    it("Card saved with a CVC, paid with no CVC -> retrieve", () => {
      cy.pmCreateTest(pmCreate.PmCreateWithCvcPayWithoutCvc, globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreateWithCvcPayWithoutCvc,
        globalState,
        null
      );
    });

    it("A CVC sent at confirm still works -> retrieve", () => {
      cy.pmCreateTest(pmCreate.PmCreateNoCvcPayWithCvc, globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreateNoCvcPayWithCvc,
        globalState,
        "123"
      );
    });

    it("merchant - requires_cvv back on", () => {
      setRequiresCvv(true);
    });
  });
});
