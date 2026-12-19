import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import {
  pmCustomer,
  pmDeposit,
  pmGet,
  pmSession,
  pmSessionConfirm,
} from "../../configs/ModularPmService/Commons";

let globalState;

// Mirrors the "Supergroup S2S card flow" in the Supergroup_Modular_PM
// Postman collection (folders 08.1-08.5, section "S"): a real deposit
// journey for a gaming/merchant-of-record use case where the player's card
// is tokenized through a payment-method-session DURING a live deposit, not
// as a standalone PM-create call.
//
// Deliberately connector-agnostic: it runs against whatever connector
// 0000-CoreFlows.cy.js configured for this run, the same way every other
// spec in this directory does. The Postman collection repeats this exact
// sequence once per connector (Worldpay XML, Nuvei, Citigate, Ilixium,
// Zift) by swapping the connector account under the same merchant; do the
// same here by changing the connector create call in 0000-CoreFlows and
// re-running, rather than parameterizing this spec itself.
//
// Visit 1 (new card):
//   create player -> create $0 on_session manual-capture deposit intent ->
//   set the real deposit amount -> tokenize the NEW card via a PM session
//   confirm (consent given) -> confirm the deposit with that token ->
//   capture -> the resulting PM is persistent and owned by the player.
// Visit 2/3 (returning player, saved card):
//   re-creating the same player (same merchant_reference_id) is rejected
//   (IR_12, already exists) -> new deposit intent -> re-enter the CVC via
//   payment-method-session update-saved-payment-method (not a fresh card
//   capture) -> confirm with the saved card's token + fresh CVC token ->
//   capture.
describe("Modular Payment Method Service - Returning customer S2S deposit flow", () => {
  let specShouldSkip = false;

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);
      globalState.set("playerReferenceId", `s2s_player_${Date.now()}`);
      globalState.set("playerVoidReferenceId", `s2s_player_void_${Date.now()}`);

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

  // The deposit's actual amount is only known once the player picks it in
  // the product UI — the intent is created at amount 0 first, same as the
  // Postman collection's WPG-S02/S09/S14 steps.
  const createZeroAmountDepositIntent = () => {
    cy.createPaymentIntentTest(
      fixtures.modularPmServicePaymentsCall,
      pmDeposit.PmDepositZeroAmountIntent,
      "no_three_ds",
      "manual",
      globalState
    );
  };

  context("Visit 1 - new card deposit", () => {
    it("Create the player as a customer (merchant_reference_id = player id)", () => {
      cy.pmCustomerCreateTest(pmCustomer.PmCustomerPlayer, globalState);
    });

    it("Create deposit intent (amount 0, on_session, manual capture)", () => {
      createZeroAmountDepositIntent();
    });

    it("Set the deposit amount", () => {
      cy.paymentUpdate(
        globalState.get("paymentID"),
        pmDeposit.PmDepositAmount1311.Request,
        globalState,
        { expectedStatus: pmDeposit.PmDepositAmount1311.Response.status }
      );
    });

    it("Cards SDK tokenizes the NEW card (payment-method-session confirm)", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirmWithAcceptance,
        globalState
      );
    });

    it("Confirm with the vault token + consent -> requires_capture", () => {
      globalState.set("paymentAmount", 1311);

      cy.confirmWithSavedPMCall(
        globalState,
        {
          ...fixtures.modularPmServicePaymentsCall,
          amount: 1311,
          payment_method_data: {
            card_token: {
              card_cvc:
                pmSessionConfirm.PmSessionConfirmWithAcceptance.Request
                  .payment_method_data.card.card_cvc,
            },
          },
        },
        true
      );
    });

    it("Capture the deposit", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCapture1311.Request,
        pmDeposit.PmDepositCapture1311,
        globalState
      );
    });

    it("Card saved by the first deposit is persistent and owned by the player", () => {
      cy.getPMFromTokenCall(globalState);
      cy.pmGetTest(pmGet.PmGetPersistentOwnedByCustomer, globalState);
    });
  });

  context("Visit 2 - returning player, saved card", () => {
    it("Create the player again (same player id) -> IR_12 already exists", () => {
      cy.pmCustomerCreateTest(
        pmCustomer.PmCustomerPlayerDuplicate,
        globalState
      );
    });

    it("Create deposit intent (amount 0, on_session, manual capture)", () => {
      createZeroAmountDepositIntent();
    });

    it("Set the deposit amount", () => {
      cy.paymentUpdate(
        globalState.get("paymentID"),
        pmDeposit.PmDepositAmount1312.Request,
        globalState,
        { expectedStatus: pmDeposit.PmDepositAmount1312.Response.status }
      );
    });

    it("Cards SDK re-enters the CVC (update-saved-payment-method)", () => {
      // A fresh PM session is required to carry a new client_secret/consent
      // for this deposit; the update targets the SAME saved card via
      // paymentMethodToken left over from Visit 1, it does not re-tokenize
      // the card number.
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionUpdatePMCall(
        globalState,
        fixtures.paymentMethodSessionUpdate
      );
    });

    it("Confirm with the saved card's payment_token + card_cvc_token -> requires_capture", () => {
      globalState.set("paymentAmount", 1312);

      cy.confirmWithSavedPMCall(
        globalState,
        {
          ...fixtures.modularPmServicePaymentsCall,
          amount: 1312,
          payment_method_data: {
            card_token: {
              card_cvc:
                pmSessionConfirm.PmSessionConfirmWithAcceptance.Request
                  .payment_method_data.card.card_cvc,
            },
          },
        },
        true
      );
    });

    it("Capture the deposit", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCapture1312.Request,
        pmDeposit.PmDepositCapture1312,
        globalState
      );
    });
  });

  context("Void - cancel a deposit before and after authorisation", () => {
    it("Create the player for the void tests", () => {
      cy.pmCustomerCreateTest(pmCustomer.PmCustomerPlayerForVoid, globalState);
    });

    it("Void before confirm - create a deposit intent, then void it (requires_payment_method -> cancelled)", () => {
      createZeroAmountDepositIntent();

      cy.voidCallTest(
        pmDeposit.PmDepositVoidBeforeConfirm.Request,
        pmDeposit.PmDepositVoidBeforeConfirm,
        globalState
      );
    });

    it("Void before confirm - confirming the now-cancelled intent is rejected", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirmWithAcceptance,
        globalState
      );

      cy.confirmWithSavedPMCall(
        globalState,
        {
          ...fixtures.modularPmServicePaymentsCall,
          amount: 1341,
          payment_method_data: {
            card_token: {
              card_cvc:
                pmSessionConfirm.PmSessionConfirmWithAcceptance.Request
                  .payment_method_data.card.card_cvc,
            },
          },
        },
        true
      ).then(
        () => {
          throw new Error(
            "Confirming a cancelled payment intent should have been rejected"
          );
        },
        () => {
          // confirmWithSavedPMCall throws on a non-200 - the rejection
          // itself is the assertion.
        }
      );
    });

    it("Void after authorisation - create, tokenize, confirm (requires_capture) then void -> cancelled", () => {
      createZeroAmountDepositIntent();

      cy.paymentUpdate(
        globalState.get("paymentID"),
        pmDeposit.PmDepositAmount1342.Request,
        globalState,
        { expectedStatus: pmDeposit.PmDepositAmount1342.Response.status }
      );

      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirmWithAcceptance,
        globalState
      );

      globalState.set("paymentAmount", 1342);
      cy.confirmWithSavedPMCall(
        globalState,
        {
          ...fixtures.modularPmServicePaymentsCall,
          amount: 1342,
          payment_method_data: {
            card_token: {
              card_cvc:
                pmSessionConfirm.PmSessionConfirmWithAcceptance.Request
                  .payment_method_data.card.card_cvc,
            },
          },
        },
        true
      );

      cy.voidCallTest(
        pmDeposit.PmDepositVoidAfterAuthorisation.Request,
        pmDeposit.PmDepositVoidAfterAuthorisation,
        globalState
      );
    });

    it("Capturing a voided deposit is rejected", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCapture1342.Request,
        pmDeposit.PmDepositCapture1342,
        globalState
      ).then(() => {
        cy.retrievePaymentCallTest({
          globalState,
          data: { Configs: {} },
          expectedIntentStatus: "cancelled",
        });
      });
    });

    it("Refunding a voided deposit is rejected", () => {
      cy.refundCallTest(
        pmDeposit.PmDepositRefundVoided.Request,
        pmDeposit.PmDepositRefundVoided,
        globalState
      );
    });
  });
});
