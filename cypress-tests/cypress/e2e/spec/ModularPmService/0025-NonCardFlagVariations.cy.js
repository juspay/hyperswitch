import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { isModularPmFlow } from "../../../utils/modularPmFlow";
import { pmCreateAdditional } from "../../configs/ModularPmService/Commons";

let globalState;

// Superposition keys are scoped per organization, so this spec creates its own
// merchant (hence its own organization) and the overrides cannot leak into
// other specs. It checks that the non-card families (bank debit, bank
// redirect, wallet) behave the same with the modular flags on:
//   - `vaulting.should_generate_merchant_scoped_payment_method_fingerprint`
//     only concerns cards, so no fingerprint is returned for these methods;
//   - `system.payment_method_integration_type` (VaultThenPay / PayThenVault)
//     does not change a direct payment method create.
// Expected requests/responses live in configs/ModularPmService/Commons.js.
describe("Modular Payment Method Service - Non-card families with the modular flags on", () => {
  let specShouldSkip = false;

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

  context("Setup - merchant, api key, customer and org configs", () => {
    it("merchant create call", () => {
      cy.merchantCreateCallTest(fixtures.merchantCreateBody, globalState);
    });

    it("API key create call", () => {
      cy.apiKeyCreateTest(fixtures.apiKeyCreateBody, globalState);
    });

    it("Customer create call", () => {
      cy.customerCreateCall(globalState, fixtures.customerCreate);
    });

    it("org - modular service on, merchant-scoped fingerprint on, VaultThenPay", () => {
      cy.setSuperpositionConfigs(
        globalState,
        {
          "system.should_call_pm_modular_service": true,
          "system.payment_method_integration_type": "VaultThenPay",
          "vaulting.should_generate_merchant_scoped_payment_method_fingerprint": true,
        },
        { organization_id: globalState.get("organizationId") }
      );
    });
  });

  context("Fingerprint flag on, VaultThenPay", () => {
    it("ACH first create", () => {
      cy.pmCreateTest(pmCreateAdditional.PmCreateAchFirst, globalState);
    });

    it("ACH again for the same customer resolves to the same payment method", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateAchSameCustomerAgain,
        globalState
      );
    });

    it("ACH carries no fingerprint", () => {
      cy.pmCreateTest(pmCreateAdditional.PmCreateAchNoFingerprint, globalState);
    });

    it("PayPal first create and repeat", () => {
      cy.pmCreateTest(pmCreateAdditional.PmCreatePaypalFirst, globalState);
      cy.pmCreateTest(
        pmCreateAdditional.PmCreatePaypalSameCustomerAgain,
        globalState
      );
    });

    it("Bancontact first create and repeat", () => {
      cy.pmCreateTest(pmCreateAdditional.PmCreateBancontactFirst, globalState);
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateBancontactSameCustomerAgain,
        globalState
      );
    });

    it("Volatile storage is still rejected for PayPal, bank redirect and proxy card", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateWalletPaypalVolatile,
        globalState
      );
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateBankRedirectBancontactCardVolatile,
        globalState
      );
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateProxyCardVolatile,
        globalState
      );
    });
  });

  context("PayThenVault", () => {
    it("org - switch the integration type to PayThenVault", () => {
      cy.setSuperpositionConfigs(
        globalState,
        {
          "system.should_call_pm_modular_service": true,
          "system.payment_method_integration_type": "PayThenVault",
          "vaulting.should_generate_merchant_scoped_payment_method_fingerprint": true,
        },
        { organization_id: globalState.get("organizationId") }
      );
    });

    it("ACH again resolves to the same payment method", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateAchSameCustomerAgain,
        globalState
      );
    });

    it("ACH with another account number creates a new payment method", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateAchDifferentAccount,
        globalState
      );
    });

    it("Field validation still applies", () => {
      cy.pmCreateTest(
        pmCreateAdditional.PmCreateAchAccountNumberMissing,
        globalState
      );
    });
  });
});
