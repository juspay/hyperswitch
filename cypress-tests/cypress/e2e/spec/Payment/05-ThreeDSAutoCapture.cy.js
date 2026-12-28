import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import getConnectorDetails, * as utils from "../../configs/Payment/Utils";
import { isModularPmSpecEnabled } from "../../../utils/modularPmFlow";
import {
  pmCreate,
  pmSession,
  pmSessionConfirm,
} from "../../configs/Payment/ModularPm";

let modularPmGlobalState;
let globalState;

describe("Card - ThreeDS payment flow test", () => {
  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);
    });
  });

  afterEach("flush global state", () => {
    cy.task("setGlobalState", globalState.data);
  });

  context("Card-ThreeDS payment flow test Create and Confirm", () => {
    it("create payment intent -> payment methods call -> confirm payment intent -> handle redirection", () => {
      let shouldContinue = true;

      cy.step("create payment intent", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["PaymentIntent"];

        cy.createPaymentIntentTest(
          fixtures.createPaymentBody,
          data,
          "three_ds",
          "automatic",
          globalState
        );

        if (!utils.should_continue_further(data)) {
          shouldContinue = false;
        }
      });

      cy.step("payment methods call", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: payment methods call");
          return;
        }
        cy.paymentMethodsCallTest(globalState);
      });

      cy.step("confirm payment intent", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: confirm payment intent");
          return;
        }
        const confirmData = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["3DSAutoCapture"];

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
    });
  });
});

// Modular Payment Method Service (66-ModularPmThreeDSFlows), runs only with PM_FLOW=modular
// Mirrors v1's 05-ThreeDSAutoCapture, but charging a PM-service-created saved
// card rather than a freshly entered one. The manual capture cases are in
// 16-ThreeDSManualCapture.
//
// Uses the PmCreate3dsChallenge / PmSessionConfirm3dsChallenge config entries
// (card 4000027891380961) rather than the generic saved-card fixtures: a
// generic test card number completes 3DS frictionlessly on some sandboxes
// (no redirect/challenge at all), which would make `handleRedirection` a
// no-op and leave the actual redirect path unverified. The amount is 11500
// because the sandbox risk engine uses the amount as a frictionless-versus-
// challenge signal.
const THREE_DS_CHALLENGE_AMOUNT = 11500;
// The shared payments-call fixture's return_url (google.com) 301s to
// www.google.com, so the post-challenge landing URL's origin never
// strictly matches what handleRedirection expects — a test-assertion
// mismatch, not a payment failure (the landing URL carries
// status=succeeded). hyperswitch.io doesn't redirect, so use it here.
const THREE_DS_RETURN_URL = "https://hyperswitch.io";
describe("Modular Payment Method Service - 3DS automatic capture on a saved PM", () => {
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

  context("3DS via pm_id - automatic capture", () => {
    it("Create a PM with customer_acceptance on file", () => {
      cy.pmCreateTest(pmCreate.PmCreate3dsChallenge, modularPmGlobalState);
    });

    it("Payment call with pm_id, three_ds, confirm -> handle redirection -> retrieve", () => {
      cy.step("Payment call with pm_id (three_ds)", () => {
        modularPmGlobalState.set("paymentAmount", THREE_DS_CHALLENGE_AMOUNT);

        cy.paymentWithSavedPMCall(modularPmGlobalState, {
          ...fixtures.modularPmServicePaymentsCall,
          amount: THREE_DS_CHALLENGE_AMOUNT,
          return_url: THREE_DS_RETURN_URL,
          authentication_type: "three_ds",
          confirm: false,
        });

        cy.confirmWithSavedPMCall(modularPmGlobalState, {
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
        cy.handleRedirection(modularPmGlobalState, THREE_DS_RETURN_URL);
      });

      cy.step("Retrieve Payment", () => {
        cy.retrievePaymentCallTest({
          globalState: modularPmGlobalState,
          data: { Configs: {} },
          expectedIntentStatus: "succeeded",
        });
      });
    });
  });

  context("3DS via pm_token - payment method session", () => {
    it("Create and confirm a payment method session with customer_acceptance", () => {
      cy.pmSessionCreateTest(
        pmSession.PmSessionPersistent,
        modularPmGlobalState
      );
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirm3dsChallenge,
        modularPmGlobalState
      );
    });

    it("Payment call with pm_token, three_ds, confirm -> handle redirection -> retrieve", () => {
      cy.step("Payment call with pm_token (three_ds)", () => {
        modularPmGlobalState.set("paymentAmount", THREE_DS_CHALLENGE_AMOUNT);

        cy.paymentWithSavedPMCall(
          modularPmGlobalState,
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
          modularPmGlobalState,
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
        cy.handleRedirection(modularPmGlobalState, THREE_DS_RETURN_URL);
      });

      cy.step("Retrieve Payment", () => {
        cy.retrievePaymentCallTest({
          globalState: modularPmGlobalState,
          data: { Configs: {} },
          expectedIntentStatus: "succeeded",
        });
      });
    });
  });
});
