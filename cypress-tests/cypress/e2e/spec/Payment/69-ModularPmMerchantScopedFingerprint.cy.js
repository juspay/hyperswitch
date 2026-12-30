import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { isModularPmSpecEnabled } from "../../../utils/modularPmFlow";
import { pmCreate } from "../../configs/Payment/ModularPm";

let globalState;

// The merchant-scoped card fingerprint is switched on per organization by the
// Superposition key `vaulting.should_generate_merchant_scoped_payment_method_fingerprint`
// (crates/router/src/core/payment_methods.rs, `resolve_merchant_fingerprint_secret`).
// This spec creates its own merchant, hence its own organization, so the
// organization-scoped overrides cannot leak into other specs.
// Expected requests/responses live in configs/Payment/ModularPm.js.
describe("Modular Payment Method Service - Merchant-scoped card fingerprint", () => {
  let specShouldSkip = false;
  let savedGlobalState;

  // This spec creates a merchant of its own, without a connector account. Put
  // the suite merchant back when it is done, so the specs that follow keep
  // using its api key and connector (03-ConnectorCreate keeps a copy; without
  // one, fall back to the state this spec started with).
  before("snapshot the shared global state", () => {
    cy.task("getGlobalState").then((state) => {
      savedGlobalState = JSON.parse(JSON.stringify(state));
    });
  });

  after("restore the suite merchant", () => {
    cy.task("getGlobalState").then((state) => {
      cy.restoreSuiteMerchant(new State(state)).then((restored) => {
        if (!restored && savedGlobalState) {
          cy.task("setGlobalState", savedGlobalState);
        }
      });
    });
  });

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);

      if (!isModularPmSpecEnabled(globalState)) {
        cy.task(
          "cli_log",
          "PM_FLOW=modular and PM_CARD_MODE=raw_card not set, or the connector is not supported — skipping the spec"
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

    it("org - enable the merchant-scoped fingerprint", () => {
      cy.setSuperpositionConfigs(
        globalState,
        {
          "vaulting.should_generate_merchant_scoped_payment_method_fingerprint": true,
        },
        { organization_id: globalState.get("organizationId") }
      );
    });
  });

  context("Fingerprint enabled", () => {
    it("Create a card -> fingerprint_id is returned", () => {
      cy.pmCreateTest(pmCreate.PmFingerprintFirst, globalState);
    });

    it("Create the same card again for the same customer -> same fingerprint_id", () => {
      cy.pmCreateTest(pmCreate.PmFingerprintSameCardSameCustomer, globalState);
    });

    it("Create a different card -> different fingerprint_id", () => {
      cy.pmCreateTest(pmCreate.PmFingerprintDifferentCard, globalState);
    });

    it("Create the same card for another customer -> new payment method, same fingerprint_id", () => {
      cy.customerCreateCall(globalState, {
        ...fixtures.customerCreate,
        merchant_reference_id: `fingerprint_other_${Date.now()}`,
      });
      cy.pmCreateTest(pmCreate.PmFingerprintSameCardOtherCustomer, globalState);
    });
  });

  context("Fingerprint disabled", () => {
    it("org - disable the merchant-scoped fingerprint", () => {
      cy.setSuperpositionConfigs(
        globalState,
        {
          "vaulting.should_generate_merchant_scoped_payment_method_fingerprint": false,
        },
        { organization_id: globalState.get("organizationId") }
      );
    });

    it("Create a card -> fingerprint_id is not returned", () => {
      cy.pmCreateTest(pmCreate.PmFingerprintDisabled, globalState);
    });
  });
});
