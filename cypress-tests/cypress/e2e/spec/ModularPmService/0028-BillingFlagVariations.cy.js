import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { isModularPmFlow } from "../../../utils/modularPmFlow";
import { payment_methods_enabled } from "../../configs/Payment/Commons";
import { pmCreate, pmPayment } from "../../configs/ModularPmService/Commons";

let globalState;

// `payments.should_prefer_request_billing_over_saved_pm_billing` (merchant
// scoped, default off) decides which billing a payment on a saved card carries
// as its payment method billing (payment_confirm.rs):
//   off - the saved card's billing is used;
//   on  - a top-level billing WITH location details replaces it; a billing
//         without location details (names only) never does.
// The saved cards carry a San Francisco billing and the payments send a
// Toronto one. A card is paid once (a second payment by pm id returns a known
// 500), so every payment uses its own card. The spec has its own merchant,
// connector and customer, so the flag cannot leak into other specs.
// Expected requests/responses live in configs/ModularPmService/Commons.js.
describe("Modular Payment Method Service - Saved card billing with the prefer-request-billing flag", () => {
  let specShouldSkip = false;
  const setPreferRequestBilling = (value) =>
    cy.setSuperpositionConfig(
      globalState,
      "payments.should_prefer_request_billing_over_saved_pm_billing",
      value,
      {
        provider_merchant_id: globalState.get("merchantId"),
        processor_merchant_id: globalState.get("merchantId"),
      }
    );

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

  context("Flag off (default): the saved card's billing is used", () => {
    it("merchant - flag off", () => {
      setPreferRequestBilling(false);
    });

    it("A payment with a Toronto billing carries the San Francisco billing", () => {
      cy.pmCreateTest(pmCreate.PmCreateBillingSavedA, globalState);
      cy.pmPaymentTest(pmPayment.PmPaymentBillingSavedWins, globalState);
    });
  });

  context("Flag on: the request billing replaces the saved one", () => {
    it("merchant - flag on", () => {
      setPreferRequestBilling(true);
    });

    it("A payment with a Toronto billing carries the Toronto billing", () => {
      cy.pmCreateTest(pmCreate.PmCreateBillingSavedB, globalState);
      cy.pmPaymentTest(
        pmPayment.PmPaymentBillingRequestWithLocation,
        globalState
      );
    });

    it("A billing with only names does not replace the saved billing", () => {
      cy.pmCreateTest(pmCreate.PmCreateBillingSavedC, globalState);
      cy.pmPaymentTest(pmPayment.PmPaymentBillingRequestNameOnly, globalState);
    });
  });

  context("Flag switched back off", () => {
    it("merchant - flag off again", () => {
      setPreferRequestBilling(false);
    });

    it("A payment with a Toronto billing carries the San Francisco billing again", () => {
      cy.pmCreateTest(pmCreate.PmCreateBillingSavedD, globalState);
      cy.pmPaymentTest(pmPayment.PmPaymentBillingSavedWins, globalState);
    });
  });
});
