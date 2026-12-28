import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import getConnectorDetails, * as utils from "../../configs/Payment/Utils";
import { isModularPmFlow } from "../../../utils/modularPmFlow";
import { payment_methods_enabled } from "../../configs/Payment/Commons";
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

let modularPmGlobalState;
let globalState;

describe("Card - NoThreeDS Manual payment flow test", () => {
  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);
    });
  });

  after("flush global state", () => {
    cy.task("setGlobalState", globalState.data);
  });

  context(
    "Card - NoThreeDS Manual Full Capture payment flow test - Create and Confirm",
    () => {
      it("Create Payment Intent -> Payment Methods Call -> Confirm Payment Intent -> Retrieve Payment after Confirmation -> Capture Payment -> Retrieve Payment after Capture", () => {
        let shouldContinue = true;

        cy.step("Create Payment Intent", () => {
          const data = getConnectorDetails(globalState.get("connectorId"))[
            "card_pm"
          ]["PaymentIntent"];

          cy.createPaymentIntentTest(
            fixtures.createPaymentBody,
            data,
            "no_three_ds",
            "manual",
            globalState
          );

          if (!utils.should_continue_further(data)) {
            shouldContinue = false;
          }
        });

        cy.step("Payment Methods Call", () => {
          if (!shouldContinue) {
            cy.task("cli_log", "Skipping step: Payment Methods Call");
            return;
          }
          cy.paymentMethodsCallTest(globalState);
        });

        cy.step("Confirm Payment Intent", () => {
          if (!shouldContinue) {
            cy.task("cli_log", "Skipping step: Confirm Payment Intent");
            return;
          }
          const confirmData = getConnectorDetails(
            globalState.get("connectorId")
          )["card_pm"]["No3DSManualCapture"];

          cy.confirmCallTest(
            fixtures.confirmBody,
            confirmData,
            true,
            globalState
          );

          if (!utils.should_continue_further(confirmData)) {
            shouldContinue = false;
          }
        });

        cy.step("Retrieve Payment after Confirmation", () => {
          if (!shouldContinue) {
            cy.task(
              "cli_log",
              "Skipping step: Retrieve Payment after Confirmation"
            );
            return;
          }
          const confirmData = getConnectorDetails(
            globalState.get("connectorId")
          )["card_pm"]["No3DSManualCapture"];

          cy.retrievePaymentCallTest({ globalState, data: confirmData });

          if (!utils.should_continue_further(confirmData)) {
            shouldContinue = false;
          }
        });

        cy.step("Capture Payment", () => {
          if (!shouldContinue) {
            cy.task("cli_log", "Skipping step: Capture Payment");
            return;
          }
          const captureData = getConnectorDetails(
            globalState.get("connectorId")
          )["card_pm"]["Capture"];

          cy.captureCallTest(fixtures.captureBody, captureData, globalState);

          if (!utils.should_continue_further(captureData)) {
            shouldContinue = false;
          }
        });

        cy.step("Retrieve Payment after Capture", () => {
          if (!shouldContinue) {
            cy.task("cli_log", "Skipping step: Retrieve Payment after Capture");
            return;
          }
          const captureData = getConnectorDetails(
            globalState.get("connectorId")
          )["card_pm"]["Capture"];

          cy.retrievePaymentCallTest({ globalState, data: captureData });
        });
      });
    }
  );

  context(
    "Card - NoThreeDS Manual Full Capture payment flow test - Create+Confirm",
    () => {
      it("Create and Confirm Payment Intent -> Retrieve Payment after Confirmation -> Capture Payment -> Retrieve Payment after Capture", () => {
        let shouldContinue = true;

        cy.step("Create and Confirm Payment Intent", () => {
          const data = getConnectorDetails(globalState.get("connectorId"))[
            "card_pm"
          ]["No3DSManualCapture"];

          cy.createConfirmPaymentTest(
            fixtures.createConfirmPaymentBody,
            data,
            "no_three_ds",
            "manual",
            globalState
          );

          if (!utils.should_continue_further(data)) {
            shouldContinue = false;
          }
        });

        cy.step("Retrieve Payment after Confirmation", () => {
          if (!shouldContinue) {
            cy.task(
              "cli_log",
              "Skipping step: Retrieve Payment after Confirmation"
            );
            return;
          }
          const data = getConnectorDetails(globalState.get("connectorId"))[
            "card_pm"
          ]["No3DSManualCapture"];

          cy.retrievePaymentCallTest({ globalState, data });

          if (!utils.should_continue_further(data)) {
            shouldContinue = false;
          }
        });

        cy.step("Capture Payment", () => {
          if (!shouldContinue) {
            cy.task("cli_log", "Skipping step: Capture Payment");
            return;
          }
          const captureData = getConnectorDetails(
            globalState.get("connectorId")
          )["card_pm"]["Capture"];

          cy.captureCallTest(fixtures.captureBody, captureData, globalState);

          if (!utils.should_continue_further(captureData)) {
            shouldContinue = false;
          }
        });

        cy.step("Retrieve Payment after Capture", () => {
          if (!shouldContinue) {
            cy.task("cli_log", "Skipping step: Retrieve Payment after Capture");
            return;
          }
          const captureData = getConnectorDetails(
            globalState.get("connectorId")
          )["card_pm"]["Capture"];

          cy.retrievePaymentCallTest({ globalState, data: captureData });
        });
      });
    }
  );

  context(
    "Card - NoThreeDS Manual Partial Capture payment flow test - Create and Confirm",
    () => {
      it("Create Payment Intent -> Payment Methods Call -> Confirm Payment Intent -> Retrieve Payment after Confirmation -> Partial Capture Payment -> Retrieve Payment after Partial Capture", () => {
        let shouldContinue = true;

        cy.step("Create Payment Intent", () => {
          const data = getConnectorDetails(globalState.get("connectorId"))[
            "card_pm"
          ]["PaymentIntent"];

          cy.createPaymentIntentTest(
            fixtures.createPaymentBody,
            data,
            "no_three_ds",
            "manual",
            globalState
          );

          if (!utils.should_continue_further(data)) {
            shouldContinue = false;
          }
        });

        cy.step("Payment Methods Call", () => {
          if (!shouldContinue) {
            cy.task("cli_log", "Skipping step: Payment Methods Call");
            return;
          }
          cy.paymentMethodsCallTest(globalState);
        });

        cy.step("Confirm Payment Intent", () => {
          if (!shouldContinue) {
            cy.task("cli_log", "Skipping step: Confirm Payment Intent");
            return;
          }
          const confirmData = getConnectorDetails(
            globalState.get("connectorId")
          )["card_pm"]["No3DSManualCapture"];

          cy.confirmCallTest(
            fixtures.confirmBody,
            confirmData,
            true,
            globalState
          );

          if (!utils.should_continue_further(confirmData)) {
            shouldContinue = false;
          }
        });

        cy.step("Retrieve Payment after Confirmation", () => {
          if (!shouldContinue) {
            cy.task(
              "cli_log",
              "Skipping step: Retrieve Payment after Confirmation"
            );
            return;
          }
          const confirmData = getConnectorDetails(
            globalState.get("connectorId")
          )["card_pm"]["No3DSManualCapture"];

          cy.retrievePaymentCallTest({ globalState, data: confirmData });

          if (!utils.should_continue_further(confirmData)) {
            shouldContinue = false;
          }
        });

        cy.step("Partial Capture Payment", () => {
          if (!shouldContinue) {
            cy.task("cli_log", "Skipping step: Partial Capture Payment");
            return;
          }
          const partialCaptureData = getConnectorDetails(
            globalState.get("connectorId")
          )["card_pm"]["PartialCapture"];

          cy.captureCallTest(
            fixtures.captureBody,
            partialCaptureData,
            globalState
          );

          if (!utils.should_continue_further(partialCaptureData)) {
            shouldContinue = false;
          }
        });

        cy.step("Retrieve Payment after Partial Capture", () => {
          if (!shouldContinue) {
            cy.task(
              "cli_log",
              "Skipping step: Retrieve Payment after Partial Capture"
            );
            return;
          }
          const partialCaptureData = getConnectorDetails(
            globalState.get("connectorId")
          )["card_pm"]["PartialCapture"];

          cy.retrievePaymentCallTest({ globalState, data: partialCaptureData });
        });
      });
    }
  );

  context(
    "Card - NoThreeDS Manual Partial Capture payment flow test - Create+Confirm",
    () => {
      it("Create and Confirm Payment Intent -> Retrieve Payment after Confirmation -> Partial Capture Payment -> Retrieve Payment after Partial Capture", () => {
        let shouldContinue = true;

        cy.step("Create and Confirm Payment Intent", () => {
          const data = getConnectorDetails(globalState.get("connectorId"))[
            "card_pm"
          ]["No3DSManualCapture"];

          cy.createConfirmPaymentTest(
            fixtures.createConfirmPaymentBody,
            data,
            "no_three_ds",
            "manual",
            globalState
          );

          if (!utils.should_continue_further(data)) {
            shouldContinue = false;
          }
        });

        cy.step("Retrieve Payment after Confirmation", () => {
          if (!shouldContinue) {
            cy.task(
              "cli_log",
              "Skipping step: Retrieve Payment after Confirmation"
            );
            return;
          }
          const data = getConnectorDetails(globalState.get("connectorId"))[
            "card_pm"
          ]["No3DSManualCapture"];

          cy.retrievePaymentCallTest({ globalState, data });

          if (!utils.should_continue_further(data)) {
            shouldContinue = false;
          }
        });

        cy.step("Partial Capture Payment", () => {
          if (!shouldContinue) {
            cy.task("cli_log", "Skipping step: Partial Capture Payment");
            return;
          }
          const partialCaptureData = getConnectorDetails(
            globalState.get("connectorId")
          )["card_pm"]["PartialCapture"];

          cy.captureCallTest(
            fixtures.captureBody,
            partialCaptureData,
            globalState
          );

          if (!utils.should_continue_further(partialCaptureData)) {
            shouldContinue = false;
          }
        });

        cy.step("Retrieve Payment after Partial Capture", () => {
          if (!shouldContinue) {
            cy.task(
              "cli_log",
              "Skipping step: Retrieve Payment after Partial Capture"
            );
            return;
          }
          const partialCaptureData = getConnectorDetails(
            globalState.get("connectorId")
          )["card_pm"]["PartialCapture"];

          cy.retrievePaymentCallTest({ globalState, data: partialCaptureData });
        });
      });
    }
  );
});

// Modular Payment Method Service (70-ModularPmManualCaptureAnd3DSNegative), runs only with PM_FLOW=modular
// Manual-capture edge cases and 3DS negative cases from the Supergroup_Modular_PM
// collection's per-connector "S5. Manual capture" and "S6. 3DS negative
// cases" folders (08.1-08.5) - the parts of the S2S deposit journey
// (69-ModularPmReturningCustomerS2SFlow.cy.js) not yet covered: over/partial/double
// capture, and a 3DS deposit the player never completes.
//
// Same connector-agnostic convention as 0012: runs against whatever
// connector 57-ModularPmCoreFlows.cy.js configured for this run.
describe("Modular Payment Method Service - Manual capture edge cases and 3DS negative flows", () => {
  let modularPmSavedGlobalState;

  // The modular specs can create their own customer (and, for the flag specs,
  // their own merchant), so put the shared state back when they are done: the
  // legacy specs that follow keep using the merchant, API key and customer
  // they started with
  before("snapshot the shared global state", () => {
    cy.task("getGlobalState").then((state) => {
      modularPmSavedGlobalState = JSON.parse(JSON.stringify(state));
    });
  });

  after("restore the shared global state", () => {
    if (modularPmSavedGlobalState) {
      cy.task("setGlobalState", modularPmSavedGlobalState);
    }
  });

  let modularPmSpecShouldSkip = false;

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      modularPmGlobalState = new State(state);
      modularPmGlobalState.set(
        "captureReferenceId",
        `s2s_capture_${Date.now()}`
      );
      modularPmGlobalState.set(
        "threeDsNegativeReferenceId",
        `s2s_3ds_neg_${Date.now()}`
      );

      if (!isModularPmFlow(modularPmGlobalState)) {
        cy.task(
          "cli_log",
          "PM_FLOW=modular and PM_CARD_MODE=raw_card not set — skipping the spec"
        );
        modularPmSpecShouldSkip = true;
        return;
      }
    });
  });

  beforeEach(function () {
    if (modularPmSpecShouldSkip) {
      this.skip();
    }
  });

  afterEach("flush global state", () => {
    cy.task("setGlobalState", modularPmGlobalState.data);
  });

  const createZeroAmountDepositIntent = (
    authentication_type = "no_three_ds"
  ) => {
    cy.createPaymentIntentTest(
      fixtures.modularPmServicePaymentsCall,
      pmDeposit.PmDepositZeroAmountIntent,
      authentication_type,
      "manual",
      modularPmGlobalState
    );
  };

  const tokenizeAndConfirm = (
    amount,
    cardEntry = pmSessionConfirm.PmSessionConfirmWithAcceptance,
    authentication_type = "no_three_ds"
  ) => {
    cy.pmSessionCreateTest(pmSession.PmSessionPersistent, modularPmGlobalState);
    cy.pmSessionConfirmTest(cardEntry, modularPmGlobalState);

    cy.then(() => modularPmGlobalState.set("paymentAmount", amount));
    cy.confirmWithSavedPMCall(
      modularPmGlobalState,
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
      cy.pmCustomerCreateTest(
        pmCustomer.PmCustomerCaptureFlow,
        modularPmGlobalState
      );
    });

    it("Create deposit intent, set amount 1361, tokenize + confirm -> requires_capture", () => {
      createZeroAmountDepositIntent();
      cy.then(() => {
        cy.paymentUpdate(
          modularPmGlobalState.get("paymentID"),
          pmDeposit.PmDepositAmount1361.Request,
          modularPmGlobalState,
          { expectedStatus: pmDeposit.PmDepositAmount1361.Response.status }
        );
      });
      tokenizeAndConfirm(1361);
    });

    it("Over-capture 2000 of 1361 -> rejected", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCaptureOverAmount.Request,
        pmDeposit.PmDepositCaptureOverAmount,
        modularPmGlobalState
      );
    });

    it("Partial capture 500 of 1361", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCapturePartial500.Request,
        pmDeposit.PmDepositCapturePartial500,
        modularPmGlobalState
      );
    });

    it("Capture again after a partial capture -> rejected", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCaptureAgainAfterPartial.Request,
        pmDeposit.PmDepositCaptureAgainAfterPartial,
        modularPmGlobalState
      );
    });

    it("Retrieve: partially captured, 500 received", () => {
      cy.retrievePaymentCallTest({
        modularPmGlobalState,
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
            modularPmGlobalState.get("paymentID"),
            pmDeposit.PmDepositAmount1362.Request,
            modularPmGlobalState,
            { expectedStatus: pmDeposit.PmDepositAmount1362.Response.status }
          );
        });
        tokenizeAndConfirm(1362);
      });

      it("Capture without amount_to_capture captures the full 1362", () => {
        cy.captureCallTest(
          pmDeposit.PmDepositCaptureWithoutAmount.Request,
          pmDeposit.PmDepositCaptureWithoutAmount,
          modularPmGlobalState
        );
      });

      it("Capture an already-captured deposit -> rejected", () => {
        cy.captureCallTest(
          pmDeposit.PmDepositCaptureAlreadyCaptured.Request,
          pmDeposit.PmDepositCaptureAlreadyCaptured,
          modularPmGlobalState
        );
      });
    }
  );

  context("Capture failures on an authorised deposit", () => {
    it("Create deposit intent, set amount 1363, tokenize + confirm -> requires_capture", () => {
      createZeroAmountDepositIntent();
      cy.then(() => {
        cy.paymentUpdate(
          modularPmGlobalState.get("paymentID"),
          pmDeposit.PmDepositAmount1363.Request,
          modularPmGlobalState,
          { expectedStatus: pmDeposit.PmDepositAmount1363.Response.status }
        );
      });
      tokenizeAndConfirm(1363);
    });

    it("Refund before the deposit is captured -> rejected", () => {
      cy.refundCallTest(
        pmDeposit.PmDepositRefundBeforeCapture.Request,
        pmDeposit.PmDepositRefundBeforeCapture,
        modularPmGlobalState
      );
    });

    it("Capture an unknown payment", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCaptureUnknownPayment.Request,
        pmDeposit.PmDepositCaptureUnknownPayment,
        modularPmGlobalState
      );
    });

    it("Capture without an api key", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCaptureNoApiKey.Request,
        pmDeposit.PmDepositCaptureNoApiKey,
        modularPmGlobalState
      );
    });

    it("Capture with a non-numeric amount_to_capture", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCaptureWrongType.Request,
        pmDeposit.PmDepositCaptureWrongType,
        modularPmGlobalState
      );
    });

    it("Capture the full 1363 after the failed attempts", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCapture1363.Request,
        pmDeposit.PmDepositCapture1363,
        modularPmGlobalState
      );
    });

    it("Refund more than was captured -> rejected", () => {
      cy.refundCallTest(
        pmDeposit.PmDepositRefundExceedsCaptured.Request,
        pmDeposit.PmDepositRefundExceedsCaptured,
        modularPmGlobalState
      );
    });

    it("Partial refund of the captured deposit", () => {
      cy.refundCallTest(
        pmDeposit.PmDepositRefundPartial500.Request,
        pmDeposit.PmDepositRefundPartial500,
        modularPmGlobalState
      );
    });
  });

  context("Void after a partial capture", () => {
    it("Create deposit intent, set amount 1364, tokenize + confirm -> requires_capture", () => {
      createZeroAmountDepositIntent();
      cy.then(() => {
        cy.paymentUpdate(
          modularPmGlobalState.get("paymentID"),
          pmDeposit.PmDepositAmount1364.Request,
          modularPmGlobalState,
          { expectedStatus: pmDeposit.PmDepositAmount1364.Response.status }
        );
      });
      tokenizeAndConfirm(1364);
    });

    it("Partial capture 500", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCapturePartial500.Request,
        pmDeposit.PmDepositCapturePartial500,
        modularPmGlobalState
      );
    });

    it("Void the partially captured deposit -> accepted", () => {
      cy.voidCallTest(
        pmDeposit.PmDepositVoidAfterPartial.Request,
        pmDeposit.PmDepositVoidAfterPartial,
        modularPmGlobalState
      );
    });
  });

  context("Manual capture on a saved card paid by pm id", () => {
    it("Create a saved card", () => {
      cy.pmCreateTest(pmCreate.PmCreateMandateSource, modularPmGlobalState);
    });

    it("Pay with the pm id -> requires_capture", () => {
      cy.pmPaymentTest(
        pmPayment.PmPaymentManualCaptureWithPmId,
        modularPmGlobalState
      );
    });

    it("Retrieve: requires_capture", () => {
      cy.then(() => modularPmGlobalState.set("paymentAmount", 200));
      cy.retrievePaymentCallTest({
        modularPmGlobalState,
        data: { Configs: {} },
        expectedIntentStatus: "requires_capture",
      });
    });

    it("Partial capture 100 of 200", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCaptureSavedPartial100.Request,
        pmDeposit.PmDepositCaptureSavedPartial100,
        modularPmGlobalState
      );
    });

    it("Pay again with the pm id and capture the full 200", () => {
      cy.updateSavedPMCall(modularPmGlobalState, fixtures.paymentMethodUpdate);
      cy.pmPaymentTest(
        pmPayment.PmPaymentManualCaptureWithPmId,
        modularPmGlobalState
      );
      cy.captureCallTest(
        pmDeposit.PmDepositCaptureSaved200.Request,
        pmDeposit.PmDepositCaptureSaved200,
        modularPmGlobalState
      );
    });

    it("Pay again with the pm id and void it -> cancelled", () => {
      cy.updateSavedPMCall(modularPmGlobalState, fixtures.paymentMethodUpdate);
      cy.pmPaymentTest(
        pmPayment.PmPaymentManualCaptureWithPmId,
        modularPmGlobalState
      );
      cy.voidCallTest(
        pmDeposit.PmDepositVoidAfterAuthorisation.Request,
        pmDeposit.PmDepositVoidAfterAuthorisation,
        modularPmGlobalState
      );
    });

    it("The saved card is still persistent after the void", () => {
      cy.pmGetTest(pmGet.PmGetPersistent, modularPmGlobalState);
    });
  });

  context("3DS negative cases", () => {
    before(() => {
      cy.pmCustomerCreateTest(
        pmCustomer.PmCustomerThreeDsNegative,
        modularPmGlobalState
      );
    });

    it("Invalid authentication_type 'four_ds' -> rejected", () => {
      cy.pmPaymentTest(
        pmPayment.PmPaymentInvalidAuthenticationType,
        modularPmGlobalState
      );
    });

    it("3DS abandoned - create, tokenize, confirm (pending challenge)", () => {
      createZeroAmountDepositIntent("three_ds");
      cy.then(() => {
        cy.paymentUpdate(
          modularPmGlobalState.get("paymentID"),
          pmDeposit.PmDepositAmount3dsChallenge.Request,
          modularPmGlobalState,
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
        modularPmGlobalState,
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
        modularPmGlobalState
      );
    });

    it("Refund while waiting for the 3DS challenge -> rejected", () => {
      cy.refundCallTest(
        pmDeposit.PmDepositRefundWhile3dsPending.Request,
        pmDeposit.PmDepositRefundWhile3dsPending,
        modularPmGlobalState
      );
    });

    it("Confirm again while waiting for the 3DS challenge -> rejected", () => {
      cy.confirmWithSavedPMCall(
        modularPmGlobalState,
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
        modularPmGlobalState
      );
    });
  });

  // Postman section f: refunds of a payment made with a saved card.
  const payWithNewCard = (cardEntry) => {
    cy.pmCreateTest(cardEntry, modularPmGlobalState);
    cy.pmPaymentTest(pmRefund.PaySaved1000, modularPmGlobalState);
  };

  context("Refunds - full refund and its failures", () => {
    it("Create a customer, save a card and pay 1000", () => {
      cy.customerCreateCall(modularPmGlobalState, {
        ...fixtures.customerCreate,
        merchant_reference_id: `s2s_refund_${Date.now()}`,
      });
      payWithNewCard(pmCreate.PmCreateRefundFull);
    });

    it("Full refund without an amount refunds 1000", () => {
      cy.pmRefundTest(pmRefund.Full, modularPmGlobalState);
    });

    it("Retrieve the refund with a connector sync", () => {
      cy.pmRefundRetrieveTest(pmRefund.Retrieve, modularPmGlobalState);
    });

    it("Refund a fully refunded payment -> rejected", () => {
      cy.pmRefundTest(pmRefund.AgainAfterFull, modularPmGlobalState);
    });

    it("Refund amount 0 -> rejected", () => {
      cy.pmRefundTest(pmRefund.ZeroAmount, modularPmGlobalState);
    });

    it("Negative refund amount -> rejected", () => {
      cy.pmRefundTest(pmRefund.NegativeAmount, modularPmGlobalState);
    });

    it("Refund a payment that does not exist -> rejected", () => {
      cy.pmRefundTest(pmRefund.UnknownPayment, modularPmGlobalState);
    });
  });

  context("Refunds - partial refunds until nothing is left", () => {
    it("Save a card and pay 1000", () => {
      payWithNewCard(pmCreate.PmCreateRefundPartial);
    });

    it("Partial refund 300, then another 300", () => {
      cy.pmRefundTest(pmRefund.Partial300, modularPmGlobalState);
      cy.pmRefundTest(pmRefund.Partial300, modularPmGlobalState);
    });

    it("Refund 500 when only 400 is left -> rejected", () => {
      cy.pmRefundTest(pmRefund.Exceeds500, modularPmGlobalState);
    });

    it("Refund the remaining 400", () => {
      cy.pmRefundTest(pmRefund.Remaining400, modularPmGlobalState);
    });

    it("List the refunds of the payment -> 3", () => {
      cy.pmRefundListTest(pmRefund.ListThree, modularPmGlobalState);
    });
  });

  context("Refunds - a merchant refund_id is used once", () => {
    it("Save a card and pay 1000", () => {
      payWithNewCard(pmCreate.PmCreateRefundIdempotency);
    });

    it("Refund 100 with a merchant refund_id", () => {
      cy.pmRefundTest(pmRefund.WithRefundId, modularPmGlobalState);
    });

    it("The same refund_id again -> rejected", () => {
      cy.pmRefundTest(pmRefund.DuplicateRefundId, modularPmGlobalState);
    });
  });
});

// Modular Payment Method Service (84-ModularPmManualCaptureFlagVariations), runs only with PM_FLOW=modular
// Manual-capture deposits under the modular flags. Superposition keys are
// scoped per organization or merchant, so this spec creates its own merchant,
// connector and customer and cannot change another spec's settings.
//   - `system.payment_method_integration_type`:
//       vault_then_pay - the card is persistent as soon as the session is
//         confirmed;
//       pay_then_vault - it is volatile until a payment with
//         customer_acceptance is authorised (requires_capture is enough), so
//         the capture comes after the promotion.
// Other flags are left to the specs they belong to (requires_cvv: 0018 and
// 0024; fingerprint: 0020 and 0026).
// Expected requests/responses live in configs/Payment/ModularPm.js.
describe("Modular Payment Method Service - Manual capture with the modular flags", () => {
  let modularPmSavedGlobalState;

  // The modular specs can create their own customer (and, for the flag specs,
  // their own merchant), so put the shared state back when they are done: the
  // legacy specs that follow keep using the merchant, API key and customer
  // they started with
  before("snapshot the shared global state", () => {
    cy.task("getGlobalState").then((state) => {
      modularPmSavedGlobalState = JSON.parse(JSON.stringify(state));
    });
  });

  after("restore the shared global state", () => {
    if (modularPmSavedGlobalState) {
      cy.task("setGlobalState", modularPmSavedGlobalState);
    }
  });

  let modularPmSpecShouldSkip = false;

  const setOrgConfigs = (overrides) =>
    cy.setSuperpositionConfigs(modularPmGlobalState, overrides, {
      organization_id: modularPmGlobalState.get("organizationId"),
    });

  // Intent (amount 0) -> set the amount -> tokenize the card in a session ->
  // confirm with manual capture. `acceptance` adds customer_acceptance to the
  // payment confirm; `confirmEntry` is the session confirm entry.
  const authoriseDeposit = (amount, confirmEntry, acceptance) => {
    cy.createPaymentIntentTest(
      fixtures.modularPmServicePaymentsCall,
      pmDeposit.PmDepositZeroAmountIntent,
      "no_three_ds",
      "manual",
      modularPmGlobalState
    );
    cy.then(() => {
      cy.paymentUpdate(
        modularPmGlobalState.get("paymentID"),
        { amount, currency: "USD" },
        modularPmGlobalState,
        { expectedStatus: 200 }
      );
    });
    cy.pmSessionCreateTest(pmSession.PmSessionPersistent, modularPmGlobalState);
    cy.pmSessionConfirmTest(confirmEntry, modularPmGlobalState);
    // The session token stops resolving once an authorised payment promotes
    // the card, so remember the card's id now.
    cy.getPMFromTokenCall(modularPmGlobalState);
    cy.then(() => modularPmGlobalState.set("paymentAmount", amount));
    cy.confirmWithSavedPMCall(
      modularPmGlobalState,
      {
        ...fixtures.modularPmServicePaymentsCall,
        capture_method: "manual",
        authentication_type: "no_three_ds",
        amount,
        payment_method_data: {
          card_token: {
            card_cvc: confirmEntry.Request.payment_method_data.card.card_cvc,
          },
        },
        ...(acceptance ? pmDeposit.PmDepositConfirmAcceptance.Request : {}),
      },
      true
    );
  };

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      modularPmGlobalState = new State(state);

      if (!isModularPmFlow(modularPmGlobalState)) {
        cy.task(
          "cli_log",
          "PM_FLOW=modular and PM_CARD_MODE=raw_card not set — skipping the spec"
        );
        modularPmSpecShouldSkip = true;
        return;
      }
      if (!modularPmGlobalState.get("superpositionBaseUrl")) {
        cy.task("cli_log", "Superposition not configured — skipping the spec");
        modularPmSpecShouldSkip = true;
      }
    });
  });

  beforeEach(function () {
    if (modularPmSpecShouldSkip) {
      this.skip();
    }
  });

  afterEach("flush global state", () => {
    cy.task("setGlobalState", modularPmGlobalState.data);
  });

  context("Setup - merchant, api key, connector account and customer", () => {
    it("merchant create call", () => {
      cy.merchantCreateCallTest(
        fixtures.merchantCreateBody,
        modularPmGlobalState
      );
    });

    it("API key create call", () => {
      cy.apiKeyCreateTest(fixtures.apiKeyCreateBody, modularPmGlobalState);
    });

    it("Connector create call", () => {
      cy.createConnectorCallTest(
        "payment_processor",
        fixtures.createConnectorBody,
        payment_methods_enabled,
        modularPmGlobalState
      );
    });

    it("Customer create call", () => {
      cy.customerCreateCall(modularPmGlobalState, fixtures.customerCreate);
    });
  });

  context("VaultThenPay - persistent before the payment", () => {
    it("org - integration type VaultThenPay", () => {
      setOrgConfigs({
        "system.payment_method_integration_type": "vault_then_pay",
      });
    });

    it("Authorise a deposit (requires_capture) with a new card", () => {
      authoriseDeposit(
        1381,
        pmSessionConfirm.PmSessionConfirmWithAcceptance,
        false
      );
    });

    it("The card is persistent before the capture", () => {
      cy.pmGetTest(pmGet.PmGetPersistent, modularPmGlobalState);
    });

    it("Capture the deposit", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCapture1381.Request,
        pmDeposit.PmDepositCapture1381,
        modularPmGlobalState
      );
    });
  });

  context("PayThenVault - promoted by an authorised payment", () => {
    it("org - integration type PayThenVault", () => {
      setOrgConfigs({
        "system.payment_method_integration_type": "pay_then_vault",
      });
    });

    it("Authorise a deposit with customer_acceptance", () => {
      authoriseDeposit(
        1382,
        pmSessionConfirm.PmSessionConfirmPayThenVaultWithAcceptance,
        true
      );
    });

    it("The authorisation alone promotes the card to persistent", () => {
      cy.pmGetTest(pmGet.PmGetPersistent, modularPmGlobalState);
    });

    it("Capture the deposit; the card stays persistent", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCapture1382.Request,
        pmDeposit.PmDepositCapture1382,
        modularPmGlobalState
      );
      cy.pmGetTest(pmGet.PmGetPersistent, modularPmGlobalState);
    });

    it("Authorise a deposit without customer_acceptance", () => {
      authoriseDeposit(
        1383,
        pmSessionConfirm.PmSessionConfirmPayThenVaultWithoutAcceptance,
        false
      );
    });

    it("No acceptance: the card stays volatile after the capture", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCapture1383.Request,
        pmDeposit.PmDepositCapture1383,
        modularPmGlobalState
      );
      cy.pmGetTest(pmGet.PmGetVolatile, modularPmGlobalState);
    });
  });
});
