import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import {
  payment_methods_enabled,
  pmCustomer,
  pmGet,
  pmSavedList,
  pmSession,
  pmSessionPayment,
} from "../../configs/Payment/Commons";
import { getSessionConfirm } from "../../configs/Payment/Utils";

let globalState;
let sessionConfirm;

// Payments made through a payment method session: the first payment saves a new card, the second re-enters the CVC of the saved card, and each payment is captured, or the third is voided.
// Each spec creates its own merchant and connector and turns the modular payment
// method service on for its organization.
// Expected requests/responses live in configs/Payment/Commons.js.
describe("Modular Payment Method Service - payments through payment method sessions", () => {
  let specShouldSkip = false;

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);
      sessionConfirm = getSessionConfirm(globalState.get("connectorId"));
      globalState.set("referenceId", `ref_${Date.now()}`);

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

  // The payment is created at amount 0 and its real amount is set once the
  // customer has picked it.
  const createZeroAmountIntent = () => {
    cy.createPaymentIntentTest(
      fixtures.modularPmServicePaymentsCall,
      pmSessionPayment.PmSessionPaymentZeroAmountIntent,
      "no_three_ds",
      "manual",
      globalState
    );
  };

  // Confirms the payment with the session token; the fixture captures
  // automatically, so the manual capture method is sent.
  const confirmPayment = (amount) => {
    cy.then(() => globalState.set("paymentAmount", amount));
    cy.confirmWithSavedPMCall(
      globalState,
      {
        ...fixtures.modularPmServicePaymentsCall,
        capture_method: "manual",
        ...pmSessionPayment.PmSessionPaymentConfirmAcceptance.Request,
        amount,
        payment_method_data: {
          card_token: {
            card_cvc:
              sessionConfirm.PmSessionConfirmWithAcceptance.Request
                .payment_method_data.card.card_cvc,
          },
        },
      },
      true,
      null,
      pmSessionPayment.PmSessionPaymentConfirmedRequiresCapture.Response.body
    );
  };

  context("First payment - a new card", () => {
    it("Create the customer", () => {
      cy.pmCustomerCreateTest(
        pmCustomer.PmCustomerWithReferenceId,
        globalState
      );
    });

    it("Create the payment intent and set its amount", () => {
      createZeroAmountIntent();
      cy.pmPaymentUpdateTest(
        pmSessionPayment.PmSessionPaymentAmount1313,
        globalState
      );
    });

    it("Tokenize the new card in a payment method session", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        sessionConfirm.PmSessionConfirmPayThenVaultWithAcceptance,
        globalState
      );
      // The session token stops resolving once the payment promotes the card.
      cy.getPMFromTokenCall(globalState);
    });

    it("Confirm the payment with the token -> requires_capture", () => {
      confirmPayment(1313);
    });

    it("Capture the payment", () => {
      cy.captureCallTest(
        pmSessionPayment.PmSessionPaymentCapture1313.Request,
        pmSessionPayment.PmSessionPaymentCapture1313,
        globalState
      );
    });

    it("Retrieve the payment with force sync -> succeeded", () => {
      cy.retrievePaymentCallTest({
        globalState,
        data: { Configs: {} },
        expectedIntentStatus: "succeeded",
      });
    });

    it("The card is saved, persistent and owned by the customer", () => {
      cy.pmGetTest(pmGet.PmGetPersistentOwnedByCustomer, globalState);
      cy.pmSavedListTest(pmSavedList.PmSavedListOne, globalState);
    });
  });

  context("Second payment - the saved card with its CVC re-entered", () => {
    it("Create the payment intent and set its amount", () => {
      createZeroAmountIntent();
      cy.pmPaymentUpdateTest(
        pmSessionPayment.PmSessionPaymentAmount1314,
        globalState
      );
    });

    it("Re-enter the CVC through the session", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionListPMCall(globalState);
      cy.pmSessionUpdatePMCall(
        globalState,
        fixtures.paymentMethodSessionUpdate
      );
    });

    it("Confirm the payment with the saved card -> requires_capture", () => {
      confirmPayment(1314);
    });

    it("Capture the payment; the customer still has one card", () => {
      cy.captureCallTest(
        pmSessionPayment.PmSessionPaymentCapture1314.Request,
        pmSessionPayment.PmSessionPaymentCapture1314,
        globalState
      );
      cy.pmSavedListTest(pmSavedList.PmSavedListOne, globalState);
    });

    it("Retrieve the second payment with force sync -> succeeded", () => {
      cy.retrievePaymentCallTest({
        globalState,
        data: { Configs: {} },
        expectedIntentStatus: "succeeded",
      });
    });
  });

  context("Third payment - voided", () => {
    it("Create the payment intent and set its amount", () => {
      createZeroAmountIntent();
      cy.pmPaymentUpdateTest(
        pmSessionPayment.PmSessionPaymentAmount1315,
        globalState
      );
    });

    it("Re-enter the CVC through the session", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionListPMCall(globalState);
      cy.pmSessionUpdatePMCall(
        globalState,
        fixtures.paymentMethodSessionUpdate
      );
    });

    it("Confirm the payment with the saved card -> requires_capture", () => {
      confirmPayment(1315);
    });

    it("Void the payment -> cancelled", () => {
      cy.voidCallTest(
        pmSessionPayment.PmSessionPaymentVoidAfterAuthorisation.Request,
        pmSessionPayment.PmSessionPaymentVoidAfterAuthorisation,
        globalState
      );
    });

    it("A voided payment cannot be captured, and stays cancelled", () => {
      cy.captureCallTest(
        pmSessionPayment.PmSessionPaymentCapture1315.Request,
        pmSessionPayment.PmSessionPaymentCapture1315,
        globalState
      ).then(() => {
        cy.retrievePaymentCallTest({
          globalState,
          // The two earlier payments already made the card active; a void leaves it so.
          data: { Configs: { expectedPaymentMethodStatus: "active" } },
          expectedIntentStatus: "cancelled",
        });
      });
    });

    it("The saved card is still there after the void", () => {
      cy.pmSavedListTest(pmSavedList.PmSavedListOne, globalState);
    });
  });
});
