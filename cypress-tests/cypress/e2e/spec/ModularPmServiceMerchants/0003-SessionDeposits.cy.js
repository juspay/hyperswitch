import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { payment_methods_enabled } from "../../configs/Payment/Commons";
import {
  pmCustomer,
  pmDeposit,
  pmGet,
  pmSavedList,
  pmSession,
  pmSessionConfirm,
} from "../../configs/ModularPmService/Commons";

let globalState;

// A merchant that takes deposits and tokenizes the player's card through a payment method session while the deposit is made: the first visit saves a new card, a later visit re-enters the CVC of the saved card, and each deposit is captured, or voided when the player abandons it.
// Each spec creates its own merchant and connector and turns the modular payment
// method service on for its organization, as a merchant on the service has it.
// Expected requests/responses live in configs/ModularPmServiceMerchants/Commons.js
// and configs/ModularPmService/Commons.js.
describe("Modular Payment Method Service - Merchant use case: deposits through payment method sessions", () => {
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

  // The deposit is created at amount 0 and its real amount is set once the
  // player has picked it.
  const createZeroAmountDepositIntent = () => {
    cy.createPaymentIntentTest(
      fixtures.modularPmServicePaymentsCall,
      pmDeposit.PmDepositZeroAmountIntent,
      "no_three_ds",
      "manual",
      globalState
    );
  };

  // Confirms the deposit with the session token; the fixture captures
  // automatically, so the manual capture method is sent.
  const confirmDeposit = (amount) => {
    cy.then(() => globalState.set("paymentAmount", amount));
    cy.confirmWithSavedPMCall(
      globalState,
      {
        ...fixtures.modularPmServicePaymentsCall,
        capture_method: "manual",
        ...pmDeposit.PmDepositConfirmAcceptance.Request,
        amount,
        payment_method_data: {
          card_token: {
            card_cvc:
              pmSessionConfirm.PmSessionConfirmWithAcceptance.Request
                .payment_method_data.card.card_cvc,
          },
        },
      },
      true,
      null,
      pmDeposit.PmDepositConfirmedRequiresCapture.Response.body
    );
  };

  context("First visit - a new card", () => {
    it("Create the player as a customer", () => {
      cy.pmCustomerCreateTest(pmCustomer.PmCustomerUsagePattern, globalState);
    });

    it("Create the deposit intent and set its amount", () => {
      createZeroAmountDepositIntent();
      cy.pmPaymentUpdateTest(pmDeposit.PmDepositAmount1313, globalState);
    });

    it("Tokenize the new card in a payment method session", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirmPayThenVaultWithAcceptance,
        globalState
      );
      // The session token stops resolving once the deposit promotes the card.
      cy.getPMFromTokenCall(globalState);
    });

    it("Confirm the deposit with the token -> requires_capture", () => {
      confirmDeposit(1313);
    });

    it("Capture the deposit", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCapture1313.Request,
        pmDeposit.PmDepositCapture1313,
        globalState
      );
    });

    it("Retrieve the deposit with force sync -> succeeded", () => {
      cy.retrievePaymentCallTest({
        globalState,
        data: { Configs: {} },
        expectedIntentStatus: "succeeded",
      });
    });

    it("The card is saved, persistent and owned by the player", () => {
      cy.pmGetTest(pmGet.PmGetPersistentOwnedByCustomer, globalState);
      cy.pmSavedListTest(pmSavedList.PmSavedListOne, globalState);
    });
  });

  context("Second visit - the saved card with its CVC re-entered", () => {
    it("Create the deposit intent and set its amount", () => {
      createZeroAmountDepositIntent();
      cy.pmPaymentUpdateTest(pmDeposit.PmDepositAmount1314, globalState);
    });

    it("Re-enter the CVC through the session", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionListPMCall(globalState);
      cy.pmSessionUpdatePMCall(
        globalState,
        fixtures.paymentMethodSessionUpdate
      );
    });

    it("Confirm the deposit with the saved card -> requires_capture", () => {
      confirmDeposit(1314);
    });

    it("Capture the deposit; the player still has one card", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCapture1314.Request,
        pmDeposit.PmDepositCapture1314,
        globalState
      );
      cy.pmSavedListTest(pmSavedList.PmSavedListOne, globalState);
    });

    it("Retrieve the second deposit with force sync -> succeeded", () => {
      cy.retrievePaymentCallTest({
        globalState,
        data: { Configs: {} },
        expectedIntentStatus: "succeeded",
      });
    });
  });

  context("Third visit - the deposit is voided", () => {
    it("Create the deposit intent and set its amount", () => {
      createZeroAmountDepositIntent();
      cy.pmPaymentUpdateTest(pmDeposit.PmDepositAmount1315, globalState);
    });

    it("Re-enter the CVC through the session", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionListPMCall(globalState);
      cy.pmSessionUpdatePMCall(
        globalState,
        fixtures.paymentMethodSessionUpdate
      );
    });

    it("Confirm the deposit with the saved card -> requires_capture", () => {
      confirmDeposit(1315);
    });

    it("Void the deposit -> cancelled", () => {
      cy.voidCallTest(
        pmDeposit.PmDepositVoidAfterAuthorisation.Request,
        pmDeposit.PmDepositVoidAfterAuthorisation,
        globalState
      );
    });

    it("A voided deposit cannot be captured, and stays cancelled", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCapture1315.Request,
        pmDeposit.PmDepositCapture1315,
        globalState
      ).then(() => {
        cy.retrievePaymentCallTest({
          globalState,
          data: { Configs: {} },
          expectedIntentStatus: "cancelled",
        });
      });
    });

    it("The saved card is still there after the void", () => {
      cy.pmSavedListTest(pmSavedList.PmSavedListOne, globalState);
    });
  });
});
