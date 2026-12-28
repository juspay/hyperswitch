import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { isModularPmFlow } from "../../../utils/modularPmFlow";
import { payment_methods_enabled } from "../../configs/Payment/Commons";
import {
  pmCardFields,
  pmCardValidation,
} from "../../configs/ModularPmService/Commons";

let globalState;

// Follow-up to 0016 (card field validation). 0016 only checks that bad values
// are rejected at create; this spec pays with the edge values that are
// accepted, sends bad CVCs when paying with a saved card, and checks the two
// flags that bear on those rules: `payments.requires_cvv` (is the CVC read at
// all) and `system.should_call_pm_modular_service` (is validation the
// service's or the router's). The merchant is its own, so the flags do not
// leak into other specs.
// Expected requests/responses live in configs/ModularPmService/Commons.js.
describe("Modular Payment Method Service - Card field variations", () => {
  let specShouldSkip = false;
  const setRequiresCvv = (value) =>
    cy.setSuperpositionConfig(globalState, "payments.requires_cvv", value, {
      provider_merchant_id: globalState.get("merchantId"),
      processor_merchant_id: globalState.get("merchantId"),
    });
  const setModular = (value) =>
    cy.setSuperpositionConfigs(
      globalState,
      { "system.should_call_pm_modular_service": value },
      { organization_id: globalState.get("organizationId") }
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
      setModular(true);
    });
  });

  context("Edge values that are accepted at create, then paid", () => {
    it("Expiry month '1' -> pay with pm_id -> retrieve", () => {
      cy.pmCreateTest(pmCardFields.EdgeMonthOne, globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCardFields.EdgeMonthOne,
        globalState
      );
    });

    it("Holder name with accents -> pay with pm_id -> retrieve", () => {
      cy.pmCreateTest(pmCardFields.EdgeHolderAccents, globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCardFields.EdgeHolderAccents,
        globalState
      );
    });

    it("Card that expires this month -> pay with pm_id -> retrieve", () => {
      cy.pmCreateTest(pmCardFields.EdgeCurrentMonthExpiry, globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCardFields.EdgeCurrentMonthExpiry,
        globalState
      );
    });
  });

  // requires_cvv is on by default; the CVC at confirm is read and checked.
  context("Bad CVC at confirm, requires_cvv on", () => {
    it("merchant - requires_cvv on", () => {
      setRequiresCvv(true);
    });

    [
      ["2-digit CVC", pmCardFields.ConfirmCvcTwoDigits],
      ["5-digit CVC", pmCardFields.ConfirmCvcFiveDigits],
      ["letters in the CVC", pmCardFields.ConfirmCvcLetters],
    ].forEach(([label, entry]) => {
      it(`Saved card paid with ${label} fails at the connector`, () => {
        cy.pmCreateTest(pmCardFields.EdgeMonthOne, globalState);
        cy.pmSavedCardConfirmTest(
          fixtures.modularPmServicePaymentsCall,
          entry,
          globalState
        );
      });
    });
  });

  context("Bad CVC at confirm, requires_cvv off", () => {
    it("merchant - requires_cvv off", () => {
      setRequiresCvv(false);
    });

    // requires_cvv decides whether a CVC is required, not whether one that is
    // sent is used, so the connector still receives the malformed CVC.
    it("Saved card paid with a 2-digit CVC still fails at the connector", () => {
      cy.pmCreateTest(pmCardFields.EdgeCvcNotRead, globalState);
      cy.pmSavedCardConfirmTest(
        fixtures.modularPmServicePaymentsCall,
        pmCardFields.ConfirmCvcTwoDigits,
        globalState
      );
    });

    it("merchant - requires_cvv back on", () => {
      setRequiresCvv(true);
    });
  });

  // The raw-card rules (PV-01..PV-09 in 0016) live in the router; they must
  // hold when the modular service is off.
  context("Raw card validation with the modular service off", () => {
    it("org - modular payment method service off", () => {
      setModular(false);
    });

    [
      ["2-digit CVC", "PaymentCvcTwoDigits"],
      ["month 13", "PaymentMonthThirteen"],
      ["Luhn failure", "PaymentLuhnFailure"],
    ].forEach(([label, entry]) => {
      it(`Raw card with ${label} is still rejected`, () => {
        cy.pmPaymentTest(pmCardValidation[entry], globalState);
      });
    });

    it("org - modular payment method service back on", () => {
      setModular(true);
    });
  });
});
