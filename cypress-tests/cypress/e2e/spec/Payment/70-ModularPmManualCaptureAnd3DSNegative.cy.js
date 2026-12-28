import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { isModularPmFlow } from "../../../utils/modularPmFlow";
import {
  pmCreate,
  pmCustomer,
  pmDeposit,
  pmGet,
  pmPayment,
  pmRefund,
  pmSession,
  pmSessionConfirm,
} from "../../configs/Payment/ModularPm";

let globalState;

// Manual-capture edge cases and 3DS negative cases from the Supergroup_Modular_PM
// collection's per-connector "S5. Manual capture" and "S6. 3DS negative
// cases" folders (08.1-08.5) - the parts of the S2S deposit journey
// (69-ModularPmReturningCustomerS2SFlow.cy.js) not yet covered: over/partial/double
// capture, and a 3DS deposit the player never completes.
//
// Same connector-agnostic convention as 0012: runs against whatever
// connector 57-ModularPmCoreFlows.cy.js configured for this run.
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
    cardEntry = pmSessionConfirm.PmSessionConfirmWithAcceptance,
    authentication_type = "no_three_ds"
  ) => {
    cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
    cy.pmSessionConfirmTest(cardEntry, globalState);

    cy.then(() => globalState.set("paymentAmount", amount));
    cy.confirmWithSavedPMCall(
      globalState,
      {
        ...fixtures.modularPmServicePaymentsCall,
        // The fixture captures automatically; the deposit must stay manual.
        capture_method: "manual",
        // The fixture is no_three_ds; the confirm must keep the intent's type.
        authentication_type,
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
      cy.then(() => {
        cy.paymentUpdate(
          globalState.get("paymentID"),
          pmDeposit.PmDepositAmount1361.Request,
          globalState,
          { expectedStatus: pmDeposit.PmDepositAmount1361.Response.status }
        );
      });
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
        cy.then(() => {
          cy.paymentUpdate(
            globalState.get("paymentID"),
            pmDeposit.PmDepositAmount1362.Request,
            globalState,
            { expectedStatus: pmDeposit.PmDepositAmount1362.Response.status }
          );
        });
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

  context("Capture failures on an authorised deposit", () => {
    it("Create deposit intent, set amount 1363, tokenize + confirm -> requires_capture", () => {
      createZeroAmountDepositIntent();
      cy.then(() => {
        cy.paymentUpdate(
          globalState.get("paymentID"),
          pmDeposit.PmDepositAmount1363.Request,
          globalState,
          { expectedStatus: pmDeposit.PmDepositAmount1363.Response.status }
        );
      });
      tokenizeAndConfirm(1363);
    });

    it("Refund before the deposit is captured -> rejected", () => {
      cy.refundCallTest(
        pmDeposit.PmDepositRefundBeforeCapture.Request,
        pmDeposit.PmDepositRefundBeforeCapture,
        globalState
      );
    });

    it("Capture an unknown payment", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCaptureUnknownPayment.Request,
        pmDeposit.PmDepositCaptureUnknownPayment,
        globalState
      );
    });

    it("Capture without an api key", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCaptureNoApiKey.Request,
        pmDeposit.PmDepositCaptureNoApiKey,
        globalState
      );
    });

    it("Capture with a non-numeric amount_to_capture", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCaptureWrongType.Request,
        pmDeposit.PmDepositCaptureWrongType,
        globalState
      );
    });

    it("Capture the full 1363 after the failed attempts", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCapture1363.Request,
        pmDeposit.PmDepositCapture1363,
        globalState
      );
    });

    it("Refund more than was captured -> rejected", () => {
      cy.refundCallTest(
        pmDeposit.PmDepositRefundExceedsCaptured.Request,
        pmDeposit.PmDepositRefundExceedsCaptured,
        globalState
      );
    });

    it("Partial refund of the captured deposit", () => {
      cy.refundCallTest(
        pmDeposit.PmDepositRefundPartial500.Request,
        pmDeposit.PmDepositRefundPartial500,
        globalState
      );
    });
  });

  context("Void after a partial capture", () => {
    it("Create deposit intent, set amount 1364, tokenize + confirm -> requires_capture", () => {
      createZeroAmountDepositIntent();
      cy.then(() => {
        cy.paymentUpdate(
          globalState.get("paymentID"),
          pmDeposit.PmDepositAmount1364.Request,
          globalState,
          { expectedStatus: pmDeposit.PmDepositAmount1364.Response.status }
        );
      });
      tokenizeAndConfirm(1364);
    });

    it("Partial capture 500", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCapturePartial500.Request,
        pmDeposit.PmDepositCapturePartial500,
        globalState
      );
    });

    it("Void the partially captured deposit -> accepted", () => {
      cy.voidCallTest(
        pmDeposit.PmDepositVoidAfterPartial.Request,
        pmDeposit.PmDepositVoidAfterPartial,
        globalState
      );
    });
  });

  context("Manual capture on a saved card paid by pm id", () => {
    it("Create a saved card", () => {
      cy.pmCreateTest(pmCreate.PmCreateMandateSource, globalState);
    });

    it("Pay with the pm id -> requires_capture", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentManualCaptureWithPmId, globalState);
    });

    it("Retrieve: requires_capture", () => {
      cy.then(() => globalState.set("paymentAmount", 200));
      cy.retrievePaymentCallTest({
        globalState,
        data: { Configs: {} },
        expectedIntentStatus: "requires_capture",
      });
    });

    it("Partial capture 100 of 200", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCaptureSavedPartial100.Request,
        pmDeposit.PmDepositCaptureSavedPartial100,
        globalState
      );
    });

    it("Pay again with the pm id and capture the full 200", () => {
      cy.updateSavedPMCall(globalState, fixtures.paymentMethodUpdate);
      cy.pmPaymentTest(pmPayment.PmPaymentManualCaptureWithPmId, globalState);
      cy.captureCallTest(
        pmDeposit.PmDepositCaptureSaved200.Request,
        pmDeposit.PmDepositCaptureSaved200,
        globalState
      );
    });

    it("Pay again with the pm id and void it -> cancelled", () => {
      cy.updateSavedPMCall(globalState, fixtures.paymentMethodUpdate);
      cy.pmPaymentTest(pmPayment.PmPaymentManualCaptureWithPmId, globalState);
      cy.voidCallTest(
        pmDeposit.PmDepositVoidAfterAuthorisation.Request,
        pmDeposit.PmDepositVoidAfterAuthorisation,
        globalState
      );
    });

    it("The saved card is still persistent after the void", () => {
      cy.pmGetTest(pmGet.PmGetPersistent, globalState);
    });
  });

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
      cy.then(() => {
        cy.paymentUpdate(
          globalState.get("paymentID"),
          pmDeposit.PmDepositAmount3dsChallenge.Request,
          globalState,
          {
            expectedStatus:
              pmDeposit.PmDepositAmount3dsChallenge.Response.status,
          }
        );
      });
      tokenizeAndConfirm(
        11500,
        pmSessionConfirm.PmSessionConfirm3dsChallenge,
        "three_ds"
      );
    });

    it("Retrieve while waiting: requires_customer_action", () => {
      cy.retrievePaymentCallTest({
        globalState,
        // The generic check expects an inactive payment method until the
        // payment succeeds; the saved card here is already active.
        data: { Configs: { skipPaymentMethodStatusAssertion: true } },
        expectedIntentStatus: "requires_customer_action",
      });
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
          capture_method: "manual",
          authentication_type: "three_ds",
          amount: 11500,
          payment_method_data: {
            card_token: {
              card_cvc:
                pmSessionConfirm.PmSessionConfirm3dsChallenge.Request
                  .payment_method_data.card.card_cvc,
            },
          },
        },
        true,
        pmDeposit.PmDepositConfirmWhile3dsPending.Response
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

  // Postman section f: refunds of a payment made with a saved card.
  const payWithNewCard = (cardEntry) => {
    cy.pmCreateTest(cardEntry, globalState);
    cy.pmPaymentTest(pmRefund.PaySaved1000, globalState);
  };

  context("Refunds - full refund and its failures", () => {
    it("Create a customer, save a card and pay 1000", () => {
      cy.customerCreateCall(globalState, {
        ...fixtures.customerCreate,
        merchant_reference_id: `s2s_refund_${Date.now()}`,
      });
      payWithNewCard(pmCreate.PmCreateRefundFull);
    });

    it("Full refund without an amount refunds 1000", () => {
      cy.pmRefundTest(pmRefund.Full, globalState);
    });

    it("Retrieve the refund with a connector sync", () => {
      cy.pmRefundRetrieveTest(pmRefund.Retrieve, globalState);
    });

    it("Refund a fully refunded payment -> rejected", () => {
      cy.pmRefundTest(pmRefund.AgainAfterFull, globalState);
    });

    it("Refund amount 0 -> rejected", () => {
      cy.pmRefundTest(pmRefund.ZeroAmount, globalState);
    });

    it("Negative refund amount -> rejected", () => {
      cy.pmRefundTest(pmRefund.NegativeAmount, globalState);
    });

    it("Refund a payment that does not exist -> rejected", () => {
      cy.pmRefundTest(pmRefund.UnknownPayment, globalState);
    });
  });

  context("Refunds - partial refunds until nothing is left", () => {
    it("Save a card and pay 1000", () => {
      payWithNewCard(pmCreate.PmCreateRefundPartial);
    });

    it("Partial refund 300, then another 300", () => {
      cy.pmRefundTest(pmRefund.Partial300, globalState);
      cy.pmRefundTest(pmRefund.Partial300, globalState);
    });

    it("Refund 500 when only 400 is left -> rejected", () => {
      cy.pmRefundTest(pmRefund.Exceeds500, globalState);
    });

    it("Refund the remaining 400", () => {
      cy.pmRefundTest(pmRefund.Remaining400, globalState);
    });

    it("List the refunds of the payment -> 3", () => {
      cy.pmRefundListTest(pmRefund.ListThree, globalState);
    });
  });

  context("Refunds - a merchant refund_id is used once", () => {
    it("Save a card and pay 1000", () => {
      payWithNewCard(pmCreate.PmCreateRefundIdempotency);
    });

    it("Refund 100 with a merchant refund_id", () => {
      cy.pmRefundTest(pmRefund.WithRefundId, globalState);
    });

    it("The same refund_id again -> rejected", () => {
      cy.pmRefundTest(pmRefund.DuplicateRefundId, globalState);
    });
  });
});
