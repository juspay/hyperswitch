import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import getConnectorDetails, * as utils from "../../configs/Payment/Utils";
import { isModularPmSpecEnabled } from "../../../utils/modularPmFlow";
import {
  pmSession,
  pmSessionConfirm,
  pmPayment,
  pmThreeDs,
  pmCustomer,
  pmDeposit,
} from "../../configs/Payment/ModularPm";

let modularPmGlobalState;
let globalState;

describe("Card - ThreeDS Manual payment flow test", () => {
  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);
    });
  });

  afterEach("flush global state", () => {
    cy.task("setGlobalState", globalState.data);
  });

  context(
    "Card - ThreeDS Manual Full Capture payment flow test - Create and Confirm",
    () => {
      it("Create Payment Intent -> Payment Methods Call -> Confirm Payment Intent -> handle redirection -> Retrieve Payment after Confirmation -> Capture Payment -> Retrieve Payment after Capture", () => {
        let shouldContinue = true;

        cy.step("Create Payment Intent", () => {
          const data = getConnectorDetails(globalState.get("connectorId"))[
            "card_pm"
          ]["PaymentIntent"];

          cy.createPaymentIntentTest(
            fixtures.createPaymentBody,
            data,
            "three_ds",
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
          )["card_pm"]["3DSManualCapture"];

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

        cy.step("handle redirection", () => {
          if (!shouldContinue) {
            cy.task("cli_log", "Skipping step: handle redirection");
            return;
          }
          const expected_redirection = fixtures.confirmBody["return_url"];
          cy.handleRedirection(globalState, expected_redirection);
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
          )["card_pm"]["3DSManualCapture"];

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
    "Card - ThreeDS Manual Full Capture payment flow test - Create+Confirm",
    () => {
      it("Create and Confirm Payment -> Handle Redirection -> Retrieve Payment -> Capture Payment -> Retrieve Payment after Capture", () => {
        let shouldContinue = true;

        cy.step("Create and Confirm Payment", () => {
          const data = getConnectorDetails(globalState.get("connectorId"))[
            "card_pm"
          ]["3DSManualCapture"];

          cy.createConfirmPaymentTest(
            fixtures.createConfirmPaymentBody,
            data,
            "three_ds",
            "manual",
            globalState
          );

          if (!utils.should_continue_further(data)) {
            shouldContinue = false;
          }
        });

        cy.step("Handle Redirection", () => {
          if (!shouldContinue) {
            cy.task("cli_log", "Skipping step: Handle Redirection");
            return;
          }
          const expected_redirection =
            fixtures.createConfirmPaymentBody["return_url"];
          cy.handleRedirection(globalState, expected_redirection);
        });

        cy.step("Retrieve Payment", () => {
          if (!shouldContinue) {
            cy.task("cli_log", "Skipping step: Retrieve Payment");
            return;
          }
          const data = getConnectorDetails(globalState.get("connectorId"))[
            "card_pm"
          ]["3DSManualCapture"];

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
    "Card - ThreeDS Manual Partial Capture payment flow test - Create and Confirm",
    () => {
      it("Create Payment Intent -> Payment Methods Call -> Confirm Payment Intent -> handle redirection -> Retrieve Payment after Confirmation -> Partial Capture Payment -> Retrieve Payment after Partial Capture", () => {
        let shouldContinue = true;

        cy.step("Create Payment Intent", () => {
          const data = getConnectorDetails(globalState.get("connectorId"))[
            "card_pm"
          ]["PaymentIntent"];

          cy.createPaymentIntentTest(
            fixtures.createPaymentBody,
            data,
            "three_ds",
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
          )["card_pm"]["3DSManualCapture"];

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

        cy.step("handle redirection", () => {
          if (!shouldContinue) {
            cy.task("cli_log", "Skipping step: handle redirection");
            return;
          }
          const expected_redirection = fixtures.confirmBody["return_url"];
          cy.handleRedirection(globalState, expected_redirection);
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
          )["card_pm"]["3DSManualCapture"];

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
    "Card - ThreeDS Manual Partial Capture payment flow test - Create+Confirm",
    () => {
      it("Create and Confirm Payment -> handle redirection -> Retrieve Payment after Confirmation -> Partial Capture Payment -> Retrieve Payment after Partial Capture", () => {
        let shouldContinue = true;

        cy.step("Create and Confirm Payment", () => {
          const data = getConnectorDetails(globalState.get("connectorId"))[
            "card_pm"
          ]["3DSManualCapture"];

          cy.createConfirmPaymentTest(
            fixtures.createConfirmPaymentBody,
            data,
            "three_ds",
            "manual",
            globalState
          );

          if (!utils.should_continue_further(data)) {
            shouldContinue = false;
          }
        });

        cy.step("handle redirection", () => {
          if (!shouldContinue) {
            cy.task("cli_log", "Skipping step: handle redirection");
            return;
          }
          const expected_redirection =
            fixtures.createConfirmPaymentBody["return_url"];
          cy.handleRedirection(globalState, expected_redirection);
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
          ]["3DSManualCapture"];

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

// Modular Payment Method Service (66-ModularPmThreeDSFlows), runs only with PM_FLOW=modular
// Mirrors v1's 16-ThreeDSManualCapture, but charging
// a PM-service-created saved card rather than a freshly entered one.
// `cy.confirmWithSavedPMCall` only asserts HTTP 200 + amount/currency (not
// payment status), so it's safe to reuse here even though a 3DS confirm
// comes back `requires_customer_action` instead of `succeeded`.
//
// Uses the connector's own PmServiceThreeDSCard / PmServiceThreeDSSessionConfirm
// entries (card_pm, with the card of its 3DS entries) rather than the generic
// saved-card fixtures: a generic test card number completes 3DS frictionlessly
// on a connector's sandbox (no redirect/challenge at all), which would make
// `handleRedirection` a no-op and leave the actual redirect path unverified.
// The payment uses the legacy payment amount (create-payment-body.json), the
// one the connector's `Capture` entry is written for, so the capture below is
// a full capture. A fixed amount from another connector (11500, Nuvei's) made
// Stripe's capture of 6000 a partial one.
const THREE_DS_CHALLENGE_AMOUNT = fixtures.createPaymentBody.amount;
// The connector's own entries (card_pm), like the legacy 3DS entries above
const threeDsPm = () =>
  getConnectorDetails(modularPmGlobalState.get("connectorId"))["card_pm"][
    "PmServiceThreeDSCard"
  ];
const threeDsSessionConfirm = () =>
  getConnectorDetails(modularPmGlobalState.get("connectorId"))["card_pm"][
    "PmServiceThreeDSSessionConfirm"
  ];
// The shared payments-call fixture's return_url (google.com) 301s to
// www.google.com, so the post-challenge landing URL's origin never
// strictly matches what handleRedirection expects — a test-assertion
// mismatch, not a payment failure (the landing URL carries
// status=succeeded). hyperswitch.io doesn't redirect, so use it here.
const THREE_DS_RETURN_URL = "https://hyperswitch.io";
describe("Modular Payment Method Service - 3DS payment flows on a saved PM", () => {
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

      if (!isModularPmSpecEnabled(modularPmGlobalState)) {
        cy.task(
          "cli_log",
          "PM_FLOW=modular and PM_CARD_MODE=raw_card not set, or the connector is not supported — skipping the spec"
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

  const threeDsRequest = {
    ...fixtures.modularPmServicePaymentsCall,
    amount: THREE_DS_CHALLENGE_AMOUNT,
    return_url: THREE_DS_RETURN_URL,
  };

  context("3DS via pm_id - manual capture", () => {
    it("Create a PM -> 3DS payment, manual capture -> redirection -> requires_capture -> capture -> retrieve", () => {
      cy.pmCreateTest(threeDsPm(), modularPmGlobalState);
      cy.pmThreeDsPayTest(threeDsRequest, threeDsPm(), modularPmGlobalState, {
        manual: true,
      });
    });
  });

  context("3DS via pm_id - the same saved card paid again", () => {
    it("Second 3DS payment with the already used payment method -> redirection -> retrieve", () => {
      cy.pmThreeDsPayTest(threeDsRequest, threeDsPm(), modularPmGlobalState);
    });
  });

  context("3DS via pm_id - challenge abandoned", () => {
    it("3DS payment waits for the challenge -> void -> cancelled", () => {
      cy.pmThreeDsPayTest(threeDsRequest, threeDsPm(), modularPmGlobalState, {
        abandon: true,
      });
    });
  });

  context("3DS via pm_token - manual capture", () => {
    it("Create and confirm a payment method session", () => {
      cy.pmSessionCreateTest(
        pmSession.PmSessionPersistent,
        modularPmGlobalState
      );
      cy.pmSessionConfirmTest(threeDsSessionConfirm(), modularPmGlobalState);
    });

    it("3DS payment with pm_token, manual capture -> redirection -> requires_capture -> capture -> retrieve", () => {
      cy.pmThreeDsPayTest(
        threeDsRequest,
        threeDsSessionConfirm(),
        modularPmGlobalState,
        { useToken: true, manual: true }
      );
    });
  });

  context("3DS payment request validations", () => {
    it("Create a PM to pay with", () => {
      cy.pmCreateTest(threeDsPm(), modularPmGlobalState);
    });

    it("3DS payment with an invalid return_url", () => {
      cy.pmPaymentTest(
        pmThreeDs.PmThreeDsInvalidReturnUrl,
        modularPmGlobalState
      );
    });
  });
});

// Modular Payment Method Service (70-ModularPmManualCaptureAnd3DSNegative), runs only with PM_FLOW=modular
// 3DS negative cases from the Supergroup_Modular_PM collection's per-connector
// "S6. 3DS negative cases" folder: a 3DS deposit the player never completes,
// and what capture, refund, a second confirm and a void do while it is pending.
describe("Modular Payment Method Service - 3DS negative flows", () => {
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
        "threeDsNegativeReferenceId",
        `s2s_3ds_neg_${Date.now()}`
      );

      if (!isModularPmSpecEnabled(modularPmGlobalState)) {
        cy.task(
          "cli_log",
          "PM_FLOW=modular and PM_CARD_MODE=raw_card not set, or the connector is not supported — skipping the spec"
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
          {
            ...pmDeposit.PmDepositAmount3dsChallenge.Request,
            amount: THREE_DS_CHALLENGE_AMOUNT,
          },
          modularPmGlobalState,
          {
            expectedStatus:
              pmDeposit.PmDepositAmount3dsChallenge.Response.status,
          }
        );
      });
      tokenizeAndConfirm(
        THREE_DS_CHALLENGE_AMOUNT,
        threeDsSessionConfirm(),
        "three_ds"
      );
    });

    it("Retrieve while waiting: requires_customer_action", () => {
      cy.retrievePaymentCallTest({
        globalState: modularPmGlobalState,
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
          amount: THREE_DS_CHALLENGE_AMOUNT,
          payment_method_data: {
            card_token: {
              card_cvc:
                threeDsSessionConfirm().Request.payment_method_data.card
                  .card_cvc,
            },
          },
        },
        true,
        pmDeposit.PmDepositConfirmWhile3dsPending.Response
      );
    });

    it("Void the abandoned 3DS deposit -> cancelled", () => {
      cy.voidCallTest(
        fixtures.voidBody,
        pmDeposit.PmDepositVoidAbandoned3ds,
        modularPmGlobalState
      );
    });
  });
});
