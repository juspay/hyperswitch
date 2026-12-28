import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { isModularPmFlow } from "../../../utils/modularPmFlow";
import { payment_methods_enabled } from "../../configs/Payment/Commons";
import { pmCreate } from "../../configs/ModularPmService/Commons";

let globalState;

// `payments.requires_cvv` (Superposition, default true) decides whether a saved
// card must be confirmed with its CVC. It is scoped to the merchant, so this
// spec creates its own merchant and connector and cannot change the setting for
// other specs. The card is the 3DS challenge card, so each payment goes through
// the redirect.
// Expected requests/responses live in configs/ModularPmService/Commons.js.
describe("Modular Payment Method Service - 3DS payment with requires_cvv on and off", () => {
  let specShouldSkip = false;
  const threeDsRequest = () => ({
    ...fixtures.modularPmServicePaymentsCall,
    amount: 11500,
    return_url: "https://hyperswitch.io",
  });
  const setRequiresCvv = (value) =>
    cy.setSuperpositionConfig(globalState, "payments.requires_cvv", value, {
      provider_merchant_id: globalState.get("merchantId"),
      processor_merchant_id: globalState.get("merchantId"),
    });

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

  context("Setup - merchant, api key, connector account and customer", () => {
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

    it("Customer create call", () => {
      cy.customerCreateCall(globalState, fixtures.customerCreate);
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
    it("merchant - requires_cvv on", () => {
      setRequiresCvv(true);
    });

    it("Create a card -> 3DS payment with the CVC -> redirection -> retrieve", () => {
      cy.pmCreateTest(pmCreate.PmCreate3dsChallenge, globalState);
      cy.pmThreeDsPayTest(
        threeDsRequest(),
        pmCreate.PmCreate3dsChallenge,
        globalState
      );
    });
  });

  context("requires_cvv off", () => {
    it("merchant - requires_cvv off", () => {
      setRequiresCvv(false);
    });

    it("3DS payment with the saved card and no CVC -> redirection -> retrieve", () => {
      cy.pmCreateTest(pmCreate.PmCreate3dsChallenge, globalState);
      cy.pmThreeDsPayTest(
        threeDsRequest(),
        pmCreate.PmCreate3dsChallenge,
        globalState,
        { confirmCvc: null }
      );
    });

    it("3DS payment with a CVC still works", () => {
      cy.pmThreeDsPayTest(
        threeDsRequest(),
        pmCreate.PmCreate3dsChallenge,
        globalState
      );
    });
  });
});
