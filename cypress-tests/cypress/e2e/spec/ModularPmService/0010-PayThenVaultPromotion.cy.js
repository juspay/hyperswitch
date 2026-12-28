import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { isModularPmFlow } from "../../../utils/modularPmFlow";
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

      if (!isModularPmFlow(globalState)) {
        cy.task(
          "cli_log",
          "PM_FLOW=modular and PM_CARD_MODE=raw_card not set — skipping the spec"
        );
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

      // Control: the promoted PM is still payable through the session token.
      it("The promoted PM is paid through the pm_token", () => {
        cy.pmPaymentTest(pmPayment.PmPaymentPlainWithToken, globalState);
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

  context("Acceptance on the session only does not promote", () => {
    it("Create a session and confirm it with customer_acceptance", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirmPayThenVaultAcceptanceOnSessionOnly,
        globalState
      );
    });

    it("PM-from-token details show storage_type: volatile", () => {
      cy.getPMFromTokenCall(globalState);
      cy.pmGetTest(pmGet.PmGetVolatile, globalState);
    });

    it("A payment without customer_acceptance does not promote the PM", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentPlainWithToken, globalState);
      cy.pmGetTest(pmGet.PmGetVolatile, globalState);
    });
  });

  context("Acceptance on the payment only promotes", () => {
    it("Create a session and confirm it without customer_acceptance", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirmPayThenVaultAcceptanceOnPaymentOnly,
        globalState
      );
    });

    it("PM-from-token details show storage_type: volatile", () => {
      cy.getPMFromTokenCall(globalState);
      cy.pmGetTest(pmGet.PmGetVolatile, globalState);
    });

    it("A payment with customer_acceptance promotes the PM", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentCitWithAcceptance, globalState);
      cy.pmGetTest(pmGet.PmGetPersistent, globalState);
    });

    it("The promoted PM is paid again with its pm id", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentPlainWithPmId, globalState);
    });
  });

  context("Manual capture payment with acceptance promotes", () => {
    it("Create a session and confirm it", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirmPayThenVaultForManualCapture,
        globalState
      );
    });

    it("An authorized payment (requires_capture) with customer_acceptance promotes the PM", () => {
      cy.getPMFromTokenCall(globalState);
      cy.pmGetTest(pmGet.PmGetVolatile, globalState);
      cy.pmPaymentTest(
        pmPayment.PmPaymentCitManualCaptureWithAcceptance,
        globalState
      );
      cy.pmGetTest(pmGet.PmGetPersistent, globalState);
    });

    it("customer_acceptance as a string is rejected", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentAcceptanceAsString, globalState);
    });
  });

  context(
    "Integration type VaultThenPay: stored as asked, no promotion step",
    () => {
      it("org - switch the integration type to VaultThenPay", () => {
        cy.setSuperpositionConfigs(
          globalState,
          {
            "system.should_call_pm_modular_service": true,
            "system.payment_method_integration_type": "vault_then_pay",
          },
          { organization_id: globalState.get("organizationId") }
        );
      });

      it("Confirm a session with customer_acceptance -> the PM is persistent right away", () => {
        cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
        cy.pmSessionConfirmTest(
          pmSessionConfirm.PmSessionConfirmVaultThenPayWithAcceptance,
          globalState
        );
        cy.getPMFromTokenCall(globalState);
        cy.pmGetTest(pmGet.PmGetPersistent, globalState);
      });

      it("Confirm a session without customer_acceptance -> the PM is volatile", () => {
        cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
        cy.pmSessionConfirmTest(
          pmSessionConfirm.PmSessionConfirmVaultThenPayWithoutAcceptance,
          globalState
        );
        cy.getPMFromTokenCall(globalState);
        cy.pmGetTest(pmGet.PmGetVolatile, globalState);
      });

      it("org - back to PayThenVault", () => {
        cy.setSuperpositionConfigs(
          globalState,
          {
            "system.should_call_pm_modular_service": true,
            "system.payment_method_integration_type": "pay_then_vault",
          },
          { organization_id: globalState.get("organizationId") }
        );
      });

      it("Confirm a session with customer_acceptance -> volatile again until a payment promotes it", () => {
        cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
        cy.pmSessionConfirmTest(
          pmSessionConfirm.PmSessionConfirmPayThenVaultRestored,
          globalState
        );
        cy.getPMFromTokenCall(globalState);
        cy.pmGetTest(pmGet.PmGetVolatile, globalState);
      });
    }
  );
});
