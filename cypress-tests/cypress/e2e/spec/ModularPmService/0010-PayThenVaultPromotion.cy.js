import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { payment_methods_enabled } from "../../configs/Payment/Commons";
import {
  pmSession,
  pmSessionConfirm,
  pmPayment,
  pmGet,
} from "../../configs/ModularPmService/Commons";

let globalState;

// `PaymentMethodIntegrationType::PayThenVault` (crates/router/src/types/payment_methods.rs)
// always creates the payment method as Volatile at session-confirm time,
// regardless of the session's own storage_type intent, and only promotes it
// to Persistent once a payment against it is acknowledged with
// `customer_acceptance` on file (crates/router/src/core/payment_methods.rs,
// `update_payment_method_core` / `can_promote_volatile_payment_method`).
// This spec exercises both branches of that promotion gate.
describe("Modular Payment Method Service - PayThenVault volatile promotion", () => {
  let specShouldSkip = false;

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);

      if (!globalState.get("pmServiceUrl")) {
        cy.task("cli_log", "PM_SERVICE_URL not set — skipping the spec");
        specShouldSkip = true;
        return;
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

  context("Setup - merchant, api key and connector account", () => {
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
  });

  context("Setup - superposition configs", () => {
    it("org - enable the modular payment method service", () => {
      cy.setSuperpositionConfigs(
        globalState,
        { "system.should_call_pm_modular_service": true },
        { organization_id: globalState.get("organizationId") }
      );
    });

    it("org - force PayThenVault integration type", () => {
      // DimensionsWithProviderMerchantIdAndOrgId, same shape as
      // should_call_pm_modular_service above; the stored enum variant is
      // serialized snake_case, so `pay_then_vault`.
      cy.setSuperpositionConfigs(
        globalState,
        { "system.payment_method_integration_type": "pay_then_vault" },
        { organization_id: globalState.get("organizationId") }
      );
    });
  });

  context("Customer create", () => {
    it("Customer create call", () => {
      cy.customerCreateCall(globalState, fixtures.customerCreate);
    });
  });

  context(
    "Promotion happens - acknowledgement carries customer_acceptance",
    () => {
      it("Create payment method session (storage_type: persistent)", () => {
        cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      });

      it("Confirm session with customer_acceptance -> PM is created Volatile despite the session asking for persistent storage", () => {
        cy.pmSessionConfirmTest(
          pmSessionConfirm.PmSessionConfirmPayThenVaultWithAcceptance,
          globalState
        );
      });

      it("PM-from-token details show storage_type: volatile right after confirm", () => {
        cy.getPMFromTokenCall(globalState);
        cy.pmGetTest(pmGet.PmGetVolatile, globalState);
      });

      it("CIT payment with customer_acceptance against the pm_token promotes the PM to persistent", () => {
        cy.pmPaymentTest(pmPayment.PmPaymentCitWithAcceptance, globalState);
      });

      it("PM details now show storage_type: persistent", () => {
        cy.pmGetTest(pmGet.PmGetPersistent, globalState);
      });
    }
  );

  context(
    "Promotion does NOT happen - acknowledgement carries no customer_acceptance",
    () => {
      it("Create a second payment method session (storage_type: persistent)", () => {
        cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      });

      // A different card number than the first context's, deliberately: same
      // card + same customer would resolve to the PM the first context already
      // promoted, and this test would pass for the wrong reason.
      it("Confirm session WITHOUT customer_acceptance -> PM is created Volatile", () => {
        cy.pmSessionConfirmTest(
          pmSessionConfirm.PmSessionConfirmPayThenVaultWithoutAcceptance,
          globalState
        );
      });

      it("PM-from-token details show storage_type: volatile right after confirm", () => {
        cy.getPMFromTokenCall(globalState);
        cy.pmGetTest(pmGet.PmGetVolatile, globalState);
      });

      it("Plain payment (no customer_acceptance) against the pm_token does NOT promote the PM", () => {
        cy.pmPaymentTest(pmPayment.PmPaymentPlainWithToken, globalState);
      });

      it("PM details still show storage_type: volatile - no promotion without acceptance", () => {
        cy.pmGetTest(pmGet.PmGetVolatile, globalState);
      });
    }
  );
});
