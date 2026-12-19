import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import {
  pmCustomer,
  pmDeposit,
  pmPayment,
  pmSession,
  pmSessionConfirm,
} from "../../configs/ModularPmService/Commons";

let globalState;

// Manual-capture edge cases and 3DS negative cases from the Supergroup_Modular_PM
// collection's per-connector "S5. Manual capture" and "S6. 3DS negative
// cases" folders (08.1-08.5) - the parts of the S2S deposit journey
// (0012-ReturningCustomerS2SFlow.cy.js) not yet covered: over/partial/double
// capture, and a 3DS deposit the player never completes.
//
// Same connector-agnostic convention as 0012: runs against whatever
// connector 0000-CoreFlows.cy.js configured for this run.
describe("Modular Payment Method Service - Manual capture edge cases and 3DS negative flows", () => {
  let specShouldSkip = false;

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);
      globalState.set("captureReferenceId", `s2s_capture_${Date.now()}`);
      globalState.set(
        "threeDsNegativeReferenceId",
        `s2s_3ds_neg_${Date.now()}`
      );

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

  const createZeroAmountDepositIntent = (
    authentication_type = "no_three_ds"
  ) => {
    cy.createPaymentIntentTest(
      fixtures.modularPmServicePaymentsCall,
      pmDeposit.PmDepositZeroAmountIntent,
      authentication_type,
      "manual",
      globalState
    );
  };

  const tokenizeAndConfirm = (
    amount,
    cardEntry = pmSessionConfirm.PmSessionConfirmWithAcceptance
  ) => {
    cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
    cy.pmSessionConfirmTest(cardEntry, globalState);

    globalState.set("paymentAmount", amount);
    cy.confirmWithSavedPMCall(
      globalState,
      {
        ...fixtures.modularPmServicePaymentsCall,
        amount,
        payment_method_data: {
          card_token: {
            card_cvc: cardEntry.Request.payment_method_data.card.card_cvc,
          },
        },
      },
      true
    );
  };

  context("Manual capture - new card", () => {
    before(() => {
      cy.pmCustomerCreateTest(pmCustomer.PmCustomerCaptureFlow, globalState);
    });

    it("Create deposit intent, set amount 1361, tokenize + confirm -> requires_capture", () => {
      createZeroAmountDepositIntent();
      cy.paymentUpdate(
        globalState.get("paymentID"),
        pmDeposit.PmDepositAmount1361.Request,
        globalState,
        { expectedStatus: pmDeposit.PmDepositAmount1361.Response.status }
      );
      tokenizeAndConfirm(1361);
    });

    it("Over-capture 2000 of 1361 -> rejected", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCaptureOverAmount.Request,
        pmDeposit.PmDepositCaptureOverAmount,
        globalState
      );
    });

    it("Partial capture 500 of 1361", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCapturePartial500.Request,
        pmDeposit.PmDepositCapturePartial500,
        globalState
      );
    });

    it("Capture again after a partial capture -> rejected", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCaptureAgainAfterPartial.Request,
        pmDeposit.PmDepositCaptureAgainAfterPartial,
        globalState
      );
    });

    it("Retrieve: partially captured, 500 received", () => {
      cy.retrievePaymentCallTest({
        globalState,
        data: { Configs: {} },
        expectedIntentStatus: "partially_captured",
      });
    });
  });

  context(
    "Manual capture - saved card, capture without amount_to_capture",
    () => {
      it("Create deposit intent, set amount 1362, tokenize + confirm -> requires_capture", () => {
        createZeroAmountDepositIntent();
        cy.paymentUpdate(
          globalState.get("paymentID"),
          pmDeposit.PmDepositAmount1362.Request,
          globalState,
          { expectedStatus: pmDeposit.PmDepositAmount1362.Response.status }
        );
        tokenizeAndConfirm(1362);
      });

      it("Capture without amount_to_capture captures the full 1362", () => {
        cy.captureCallTest(
          pmDeposit.PmDepositCaptureWithoutAmount.Request,
          pmDeposit.PmDepositCaptureWithoutAmount,
          globalState
        );
      });

      it("Capture an already-captured deposit -> rejected", () => {
        cy.captureCallTest(
          pmDeposit.PmDepositCaptureAlreadyCaptured.Request,
          pmDeposit.PmDepositCaptureAlreadyCaptured,
          globalState
        );
      });
    }
  );

  context("3DS negative cases", () => {
    before(() => {
      cy.pmCustomerCreateTest(
        pmCustomer.PmCustomerThreeDsNegative,
        globalState
      );
    });

    it("Invalid authentication_type 'four_ds' -> rejected", () => {
      cy.pmPaymentTest(
        pmPayment.PmPaymentInvalidAuthenticationType,
        globalState
      );
    });

    it("3DS abandoned - create, tokenize, confirm (pending challenge)", () => {
      createZeroAmountDepositIntent("three_ds");
      cy.paymentUpdate(
        globalState.get("paymentID"),
        pmDeposit.PmDepositAmount1371.Request,
        globalState,
        { expectedStatus: pmDeposit.PmDepositAmount1371.Response.status }
      );
      tokenizeAndConfirm(1371, pmSessionConfirm.PmSessionConfirm3dsChallenge);
    });

    it("Capture while waiting for the 3DS challenge -> rejected", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCaptureWhile3dsPending.Request,
        pmDeposit.PmDepositCaptureWhile3dsPending,
        globalState
      );
    });

    it("Refund while waiting for the 3DS challenge -> rejected", () => {
      cy.refundCallTest(
        pmDeposit.PmDepositRefundWhile3dsPending.Request,
        pmDeposit.PmDepositRefundWhile3dsPending,
        globalState
      );
    });

    it("Confirm again while waiting for the 3DS challenge -> rejected", () => {
      cy.confirmWithSavedPMCall(
        globalState,
        {
          ...fixtures.modularPmServicePaymentsCall,
          amount: 1371,
          payment_method_data: {
            card_token: {
              card_cvc:
                pmSessionConfirm.PmSessionConfirm3dsChallenge.Request
                  .payment_method_data.card.card_cvc,
            },
          },
        },
        true
      ).then(
        () => {
          throw new Error(
            "Confirming again while a 3DS challenge is pending should have been rejected"
          );
        },
        () => {
          // confirmWithSavedPMCall throws on a non-200 - the rejection
          // itself is the assertion.
        }
      );
    });

    it("Void the abandoned 3DS deposit -> cancelled", () => {
      cy.voidCallTest(
        pmDeposit.PmDepositVoidAbandoned3ds.Request,
        pmDeposit.PmDepositVoidAbandoned3ds,
        globalState
      );
    });
  });
});
