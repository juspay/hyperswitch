import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { isModularPmFlow } from "../../../utils/modularPmFlow";
import {
  pmCreate,
  pmSession,
  pmSessionConfirm,
  pmThreeDs,
} from "../../configs/ModularPmService/Commons";

let globalState;

// Mirrors v1's 05-ThreeDSAutoCapture / 16-ThreeDSManualCapture, but charging
// a PM-service-created saved card rather than a freshly entered one.
// `cy.confirmWithSavedPMCall` only asserts HTTP 200 + amount/currency (not
// payment status), so it's safe to reuse here even though a 3DS confirm
// comes back `requires_customer_action` instead of `succeeded`.
//
// Uses the PmCreate3dsChallenge / PmSessionConfirm3dsChallenge config entries (card 4000027891380961,
// Nuvei.js's `successfulThreeDSCardDetails`) rather than the generic saved-
// card fixtures: a generic test card number completes 3DS frictionlessly on
// Nuvei's sandbox (no redirect/challenge at all), which would make
// `handleRedirection` a no-op and leave the actual redirect path unverified.
// Also overrides amount to 11500 (matching Nuvei.js's `3DSAutoCapture`
// Request) rather than the default payments-call fixture's 200 — Nuvei's
// sandbox risk engine appears to use amount as a frictionless-vs-challenge
// signal, and the default $2.00 didn't trigger a challenge even with the
// challenge card.
const THREE_DS_CHALLENGE_AMOUNT = 11500;
// The shared payments-call fixture's return_url (google.com) 301s to
// www.google.com, so the post-challenge landing URL's origin never
// strictly matches what handleRedirection expects — a test-assertion
// mismatch, not a payment failure (the landing URL carries
// status=succeeded). hyperswitch.io doesn't redirect, so use it here.
const THREE_DS_RETURN_URL = "https://hyperswitch.io";
describe("Modular Payment Method Service - 3DS payment flows on a saved PM", () => {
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

  context("3DS via pm_id - automatic capture", () => {
    it("Create a PM with customer_acceptance on file", () => {
      cy.pmCreateTest(pmCreate.PmCreate3dsChallenge, globalState);
    });

    it("Payment call with pm_id, three_ds, confirm -> handle redirection -> retrieve", () => {
      cy.step("Payment call with pm_id (three_ds)", () => {
        globalState.set("paymentAmount", THREE_DS_CHALLENGE_AMOUNT);

        cy.paymentWithSavedPMCall(globalState, {
          ...fixtures.modularPmServicePaymentsCall,
          amount: THREE_DS_CHALLENGE_AMOUNT,
          return_url: THREE_DS_RETURN_URL,
          authentication_type: "three_ds",
          confirm: false,
        });

        cy.confirmWithSavedPMCall(globalState, {
          ...fixtures.modularPmServicePaymentsCall,
          amount: THREE_DS_CHALLENGE_AMOUNT,
          return_url: THREE_DS_RETURN_URL,
          authentication_type: "three_ds",
          payment_method_data: {
            card_token: {
              card_cvc:
                pmCreate.PmCreate3dsChallenge.Request.payment_method_data.card
                  .card_cvc,
            },
          },
        });
      });

      cy.step("handle redirection", () => {
        cy.handleRedirection(globalState, THREE_DS_RETURN_URL);
      });

      cy.step("Retrieve Payment", () => {
        cy.retrievePaymentCallTest({
          globalState,
          data: { Configs: {} },
          expectedIntentStatus: "succeeded",
        });
      });
    });
  });

  context("3DS via pm_token - payment method session", () => {
    it("Create and confirm a payment method session with customer_acceptance", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirm3dsChallenge,
        globalState
      );
    });

    it("Payment call with pm_token, three_ds, confirm -> handle redirection -> retrieve", () => {
      cy.step("Payment call with pm_token (three_ds)", () => {
        globalState.set("paymentAmount", THREE_DS_CHALLENGE_AMOUNT);

        cy.paymentWithSavedPMCall(
          globalState,
          {
            ...fixtures.modularPmServicePaymentsCall,
            amount: THREE_DS_CHALLENGE_AMOUNT,
            return_url: THREE_DS_RETURN_URL,
            authentication_type: "three_ds",
            confirm: false,
          },
          true
        );

        cy.confirmWithSavedPMCall(
          globalState,
          {
            ...fixtures.modularPmServicePaymentsCall,
            amount: THREE_DS_CHALLENGE_AMOUNT,
            return_url: THREE_DS_RETURN_URL,
            authentication_type: "three_ds",
            payment_method_data: {
              card_token: {
                card_cvc:
                  pmSessionConfirm.PmSessionConfirm3dsChallenge.Request
                    .payment_method_data.card.card_cvc,
              },
            },
          },
          true
        );
      });

      cy.step("handle redirection", () => {
        cy.handleRedirection(globalState, THREE_DS_RETURN_URL);
      });

      cy.step("Retrieve Payment", () => {
        cy.retrievePaymentCallTest({
          globalState,
          data: { Configs: {} },
          expectedIntentStatus: "succeeded",
        });
      });
    });
  });

  const threeDsRequest = {
    ...fixtures.modularPmServicePaymentsCall,
    amount: THREE_DS_CHALLENGE_AMOUNT,
    return_url: THREE_DS_RETURN_URL,
  };

  context("3DS via pm_id - manual capture", () => {
    it("Create a PM -> 3DS payment, manual capture -> redirection -> requires_capture -> capture -> retrieve", () => {
      cy.pmCreateTest(pmCreate.PmCreate3dsChallenge, globalState);
      cy.pmThreeDsPayTest(
        threeDsRequest,
        pmCreate.PmCreate3dsChallenge,
        globalState,
        { manual: true }
      );
    });
  });

  context("3DS via pm_id - the same saved card paid again", () => {
    it("Second 3DS payment with the already used payment method -> redirection -> retrieve", () => {
      cy.pmThreeDsPayTest(
        threeDsRequest,
        pmCreate.PmCreate3dsChallenge,
        globalState
      );
    });
  });

  context("3DS via pm_id - challenge abandoned", () => {
    it("3DS payment waits for the challenge -> void -> cancelled", () => {
      cy.pmThreeDsPayTest(
        threeDsRequest,
        pmCreate.PmCreate3dsChallenge,
        globalState,
        { abandon: true }
      );
    });
  });

  context("3DS via pm_token - manual capture", () => {
    it("Create and confirm a payment method session", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirm3dsChallenge,
        globalState
      );
    });

    it("3DS payment with pm_token, manual capture -> redirection -> requires_capture -> capture -> retrieve", () => {
      cy.pmThreeDsPayTest(
        threeDsRequest,
        pmSessionConfirm.PmSessionConfirm3dsChallenge,
        globalState,
        { useToken: true, manual: true }
      );
    });
  });

  context("3DS payment request validations", () => {
    it("Create a PM to pay with", () => {
      cy.pmCreateTest(pmCreate.PmCreate3dsChallenge, globalState);
    });

    it("3DS payment with an invalid return_url", () => {
      cy.pmPaymentTest(pmThreeDs.PmThreeDsInvalidReturnUrl, globalState);
    });

    it("3DS payment without browser_info", () => {
      cy.pmPaymentTest(pmThreeDs.PmThreeDsNoBrowserInfo, globalState);
    });
  });
});
