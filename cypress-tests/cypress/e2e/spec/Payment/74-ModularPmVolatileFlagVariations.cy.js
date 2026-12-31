import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { isModularPmSpecEnabled } from "../../../utils/modularPmFlow";
import { pmCreate } from "../../configs/Payment/ModularPm";

let globalState;

// Superposition keys are scoped per organization, so this spec creates its own
// merchant (hence its own organization) and the overrides cannot leak into
// other specs. It checks how volatile storage behaves under:
//   - `vaulting.should_generate_merchant_scoped_payment_method_fingerprint`
//     (a volatile card gets a fingerprint, shared with a persistent copy of the
//     same card), and
//   - `system.payment_method_integration_type` (PayThenVault only changes how
//     sessions store a card, so a direct persistent create stays persistent).
// Expected requests/responses live in configs/Payment/ModularPm.js.
describe("Modular Payment Method Service - Volatile storage with the modular flags", () => {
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

  const setOrgConfigs = (overrides) =>
    cy.setSuperpositionConfigs(globalState, overrides, {
      organization_id: globalState.get("organizationId"),
    });

  context("Setup - merchant, api key and customer", () => {
    it("merchant create call", () => {
      cy.merchantCreateCallTest(fixtures.merchantCreateBody, globalState);
    });

    it("API key create call", () => {
      cy.apiKeyCreateTest(fixtures.apiKeyCreateBody, globalState);
    });

    it("Customer create call", () => {
      cy.customerCreateCall(globalState, fixtures.customerCreate);
    });
  });

  context("Merchant-scoped fingerprint on", () => {
    it("org - modular service on, fingerprint on", () => {
      setOrgConfigs({
        "vaulting.should_generate_merchant_scoped_payment_method_fingerprint": true,
      });
    });

    it("Volatile card -> fingerprint_id is returned", () => {
      cy.pmCreateTest(pmCreate.PmCreateVolatileFingerprintFirst, globalState);
    });

    it("The same card saved as persistent -> same fingerprint_id", () => {
      cy.pmCreateTest(
        pmCreate.PmCreatePersistentFingerprintSameCard,
        globalState
      );
    });

    it("A different volatile card -> different fingerprint_id", () => {
      cy.pmCreateTest(
        pmCreate.PmCreateVolatileFingerprintDifferentCard,
        globalState
      );
    });
  });

  context("Merchant-scoped fingerprint off", () => {
    it("org - fingerprint off", () => {
      setOrgConfigs({
        "vaulting.should_generate_merchant_scoped_payment_method_fingerprint": false,
      });
    });

    it("Volatile card -> fingerprint_id is not returned", () => {
      cy.pmCreateTest(
        pmCreate.PmCreateVolatileFingerprintDisabled,
        globalState
      );
    });
  });

  context("PayThenVault", () => {
    it("org - integration type PayThenVault", () => {
      setOrgConfigs({
        "system.payment_method_integration_type": "pay_then_vault",
      });
    });

    it("A direct persistent create stays persistent", () => {
      cy.pmCreateTest(
        pmCreate.PmCreatePersistentUnderPayThenVault,
        globalState
      );
    });

    it("A direct volatile create stays volatile", () => {
      cy.pmCreateTest(pmCreate.PmCreateVolatileMastercard, globalState);
    });
  });
});
