import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import {
  pmCreate,
  pmSession,
  pmSessionConfirm,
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
});
