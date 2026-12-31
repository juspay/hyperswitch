import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { isModularPmSpecEnabled } from "../../../utils/modularPmFlow";
import getConnectorDetails from "../../configs/Payment/Utils";
import {
  pmCustomer,
  pmDeposit,
  pmGet,
  pmSavedList,
  pmSession,
  pmSessionConfirm,
} from "../../configs/Payment/ModularPm";

let globalState;

const pmCard = (name) =>
  getConnectorDetails(globalState.get("connectorId"))["card_pm"][name];

// Mirrors the "Supergroup S2S card flow" in the Supergroup_Modular_PM
// Postman collection (folders 08.1-08.5, section "S"): a real deposit
// journey for a gaming/merchant-of-record use case where the player's card
// is tokenized through a payment-method-session DURING a live deposit, not
// as a standalone PM-create call.
//
// Deliberately connector-agnostic: it runs against whatever connector
// 57-ModularPmCoreFlows.cy.js configured for this run, the same way every other
// spec in this directory does. The Postman collection repeats this exact
// sequence once per connector (Worldpay XML, Nuvei, Citigate, Ilixium,
// Zift) by swapping the connector account under the same merchant; do the
// same here by changing the connector create call in 57-ModularPmCoreFlows and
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
      globalState.set(
        "playerUpdateReferenceId",
        `s2s_player_update_${Date.now()}`
      );

      if (!isModularPmSpecEnabled(globalState)) {
        cy.task(
          "cli_log",
          "PM_FLOW=modular and PM_CARD_MODE=raw_card not set, or the connector is not supported — skipping the spec"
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

  // Confirms the deposit with the token of the session confirmed just before.
  // The fixture captures automatically, so the capture method is sent.
  const confirmDeposit = (
    amount,
    captureMethod,
    expectedBody,
    expectedFailure = null
  ) => {
    cy.then(() => globalState.set("paymentAmount", amount));
    cy.confirmWithSavedPMCall(
      globalState,
      {
        ...fixtures.modularPmServicePaymentsCall,
        capture_method: captureMethod,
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
      expectedFailure,
      expectedBody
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
        pmCard("PmServicePayThenVaultWithAcceptance"),
        globalState
      );
      // The session token stops resolving once the authorised payment
      // promotes the card, so remember the card's id now.
      cy.getPMFromTokenCall(globalState);
    });

    it("Confirm with the vault token + consent -> requires_capture", () => {
      globalState.set("paymentAmount", 1311);

      cy.confirmWithSavedPMCall(
        globalState,
        {
          ...fixtures.modularPmServicePaymentsCall,
          // The fixture captures automatically; the deposit was created with
          // manual capture and must stay that way.
          capture_method: "manual",
          ...pmDeposit.PmDepositConfirmAcceptance.Request,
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
      cy.pmGetTest(pmGet.PmGetPersistentOwnedByCustomer, globalState);
      // Visits 3 to 6 refer back to this card.
      cy.then(() => {
        globalState.set("playerCard1PmId", globalState.get("paymentMethodId"));
      });
    });

    it("The player has one saved card", () => {
      cy.pmSavedListTest(pmSavedList.PmSavedListOne, globalState);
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
      // The list associates the player's saved card with this session and
      // returns its token, which the update then targets.
      cy.pmSessionListPMCall(globalState);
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
          // The fixture captures automatically; the deposit was created with
          // manual capture and must stay that way.
          capture_method: "manual",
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

  // Visit 3 repeats visit 2 for the same card: a third deposit, still one card.
  // `chosenCardKey` selects which saved card's token is used.
  const depositWithSavedCard = (amount, chosenCardKey) => {
    cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
    cy.pmSessionListPMCall(globalState, chosenCardKey);
    cy.pmSessionUpdatePMCall(globalState, fixtures.paymentMethodSessionUpdate);
    confirmDeposit(
      amount,
      "manual",
      pmDeposit.PmDepositConfirmedRequiresCapture.Response.body
    );
  };

  context("Visit 3 - the same saved card again", () => {
    it("Create deposit intent and set the amount 1313", () => {
      createZeroAmountDepositIntent();
      cy.pmPaymentUpdateTest(pmDeposit.PmDepositAmount1313, globalState);
    });

    it("Confirm with the saved card and a re-entered CVC -> requires_capture", () => {
      depositWithSavedCard(1313, "playerCard1PmId");
    });

    it("Capture the deposit; the player still has one card", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCapture1313.Request,
        pmDeposit.PmDepositCapture1313,
        globalState
      );
      cy.pmSavedListTest(pmSavedList.PmSavedListOne, globalState);
    });
  });

  context("Visit 4 - a second new card", () => {
    it("Create deposit intent and set the amount 1314", () => {
      createZeroAmountDepositIntent();
      cy.pmPaymentUpdateTest(pmDeposit.PmDepositAmount1314, globalState);
    });

    it("Tokenize the second card, then confirm with consent -> requires_capture", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(pmCard("PmServicePlayerSecondCard"), globalState);
      confirmDeposit(
        1314,
        "manual",
        pmDeposit.PmDepositConfirmedRequiresCapture.Response.body
      );
    });

    it("Capture the deposit; the player now has two cards", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCapture1314.Request,
        pmDeposit.PmDepositCapture1314,
        globalState
      );
      cy.pmSavedListTest(pmSavedList.PmSavedListTwo, globalState);
    });
  });

  context("Visit 5 - two saved cards, the first one is charged", () => {
    it("Create deposit intent and set the amount 1315", () => {
      createZeroAmountDepositIntent();
      cy.pmPaymentUpdateTest(pmDeposit.PmDepositAmount1315, globalState);
    });

    it("Confirm with the first card picked out of two -> requires_capture", () => {
      depositWithSavedCard(1315, "playerCard1PmId");
    });

    it("Capture the deposit; the player still has two cards", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCapture1315.Request,
        pmDeposit.PmDepositCapture1315,
        globalState
      );
      cy.pmSavedListTest(pmSavedList.PmSavedListTwo, globalState);
    });
  });

  context("Visit 6 - the first card typed again in a session", () => {
    it("The card is the one already saved, not a duplicate", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmCard("PmServicePayThenVaultWithAcceptance"),
        globalState
      );
      cy.getPMFromTokenCall(globalState);
      cy.pmGetTest(pmGet.PmGetFirstCardAgain, globalState);
    });

    it("Deposit with the session token -> requires_capture", () => {
      createZeroAmountDepositIntent();
      cy.pmPaymentUpdateTest(pmDeposit.PmDepositAmount1316, globalState);
      confirmDeposit(
        1316,
        "manual",
        pmDeposit.PmDepositConfirmedRequiresCapture.Response.body
      );
    });

    it("The player still has two saved cards", () => {
      cy.pmSavedListTest(pmSavedList.PmSavedListTwo, globalState);
    });
  });

  context("Void - cancel a deposit before and after authorisation", () => {
    it("Create the player for the void tests", () => {
      cy.pmCustomerCreateTest(pmCustomer.PmCustomerPlayerForVoid, globalState);
    });

    it("Void before confirm - create a deposit intent, then void it (requires_payment_method -> cancelled)", () => {
      createZeroAmountDepositIntent();

      cy.voidCallTest(
        fixtures.voidBody,
        pmDeposit.PmDepositVoidBeforeConfirm,
        globalState
      );
    });

    it("Void before confirm - confirming the now-cancelled intent is rejected", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmCard("PmServicePayThenVaultWithAcceptance"),
        globalState
      );

      cy.confirmWithSavedPMCall(
        globalState,
        {
          ...fixtures.modularPmServicePaymentsCall,
          // The fixture captures automatically; the deposit was created with
          // manual capture and must stay that way.
          capture_method: "manual",
          amount: 1341,
          payment_method_data: {
            card_token: {
              card_cvc:
                pmSessionConfirm.PmSessionConfirmWithAcceptance.Request
                  .payment_method_data.card.card_cvc,
            },
          },
        },
        true,
        pmDeposit.PmDepositConfirmCancelled.Response
      );
    });

    it("Void after authorisation - create, tokenize, confirm (requires_capture) then void -> cancelled", () => {
      createZeroAmountDepositIntent();

      // The intent is created by a queued command, so its id is read when
      // this step runs, not when the test body is queued.
      cy.then(() => {
        cy.paymentUpdate(
          globalState.get("paymentID"),
          pmDeposit.PmDepositAmount1342.Request,
          globalState,
          { expectedStatus: pmDeposit.PmDepositAmount1342.Response.status }
        );
      });

      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmCard("PmServicePayThenVaultWithAcceptance"),
        globalState
      );

      cy.then(() => globalState.set("paymentAmount", 1342));
      cy.confirmWithSavedPMCall(
        globalState,
        {
          ...fixtures.modularPmServicePaymentsCall,
          // The fixture captures automatically; the deposit was created with
          // manual capture and must stay that way.
          capture_method: "manual",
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
        fixtures.voidBody,
        pmDeposit.PmDepositVoidAfterAuthorisation,
        globalState
      );
    });

    // Reads the stored status with no connector sync, to tell a status the
    // service stored from one a connector sync reports.
    it("The voided deposit is cancelled in the service's own record (no connector sync)", () => {
      cy.retrievePaymentCallTest({
        globalState,
        // The payment method stays active after the void.
        data: { Configs: { skipPaymentMethodStatusAssertion: true } },
        expectedIntentStatus: "cancelled",
        unconfirmedPayment: true,
      });
    });

    it("Capturing a voided deposit is rejected", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCapture1342.Request,
        pmDeposit.PmDepositCapture1342,
        globalState
      ).then(() => {
        cy.retrievePaymentCallTest({
          globalState,
          data: { Configs: { skipPaymentMethodStatusAssertion: true } },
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

    it("Voiding the voided deposit again is rejected", () => {
      cy.pmPaymentCancelTest(pmDeposit.PmDepositVoidAgain, globalState);
    });

    it("Updating the amount of the cancelled deposit is rejected", () => {
      cy.pmPaymentUpdateTest(pmDeposit.PmDepositUpdateCancelled, globalState);
    });
  });

  // Postman section S4: the intent is created at amount 0 and updated before
  // it is confirmed (POST /payments/{id}).
  context("Update the deposit intent", () => {
    it("Create the player for the update tests", () => {
      cy.pmCustomerCreateTest(
        pmCustomer.PmCustomerPlayerForUpdate,
        globalState
      );
    });

    it("Create deposit intent (amount 0, manual capture)", () => {
      createZeroAmountDepositIntent();
    });

    it("Set amount 1351: the amount is updated", () => {
      cy.pmPaymentUpdateTest(pmDeposit.PmDepositUpdateAmount1351, globalState);
    });

    it("Cards SDK tokenizes the card", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmCard("PmServicePayThenVaultWithAcceptance"),
        globalState
      );
    });

    it("Change the amount after the card is tokenized (1352)", () => {
      cy.pmPaymentUpdateTest(pmDeposit.PmDepositUpdateAmount1352, globalState);
    });

    it("Change the billing city and the description", () => {
      cy.pmPaymentUpdateTest(
        pmDeposit.PmDepositUpdateBillingAndDescription,
        globalState
      );
    });

    it("Negative amount -> rejected", () => {
      cy.pmPaymentUpdateTest(
        pmDeposit.PmDepositUpdateNegativeAmount,
        globalState
      );
    });

    it("Invalid currency XYZ -> rejected", () => {
      cy.pmPaymentUpdateTest(
        pmDeposit.PmDepositUpdateInvalidCurrency,
        globalState
      );
    });

    it("Switch capture_method to automatic", () => {
      cy.pmPaymentUpdateTest(
        pmDeposit.PmDepositUpdateCaptureAutomatic,
        globalState
      );
    });

    it("Confirm charges the updated amount 1352 and captures automatically", () => {
      confirmDeposit(
        1352,
        "automatic",
        pmDeposit.PmDepositConfirmedUpdatedAmount.Response.body
      );
    });

    it("Update after confirm -> rejected", () => {
      cy.pmPaymentUpdateTest(
        pmDeposit.PmDepositUpdateAfterConfirm,
        globalState
      );
    });
  });

  context("Update the deposit intent - setup_future_usage added", () => {
    it("Create deposit intent without setup_future_usage", () => {
      createZeroAmountDepositIntent();
    });

    it("Set setup_future_usage on_session and amount 1354", () => {
      cy.pmPaymentUpdateTest(
        pmDeposit.PmDepositUpdateSetupFutureUsage,
        globalState
      );
    });

    it("Cards SDK tokenizes the card, then confirm with consent -> requires_capture", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmCard("PmServicePayThenVaultWithAcceptance"),
        globalState
      );
      // The session token stops resolving once the authorised payment
      // promotes the card, so remember the card's id now.
      cy.getPMFromTokenCall(globalState);
      confirmDeposit(
        1354,
        "manual",
        pmDeposit.PmDepositConfirmedUpdatedForCapture.Response.body
      );
    });

    it("The card is persistent: the update made the deposit save it", () => {
      cy.pmGetTest(pmGet.PmGetPersistent, globalState);
    });

    it("Void the deposit", () => {
      cy.voidCallTest(
        fixtures.voidBody,
        pmDeposit.PmDepositVoidAfterAuthorisation,
        globalState
      );
    });
  });

  context("Void after a full capture, and a vault token used twice", () => {
    it("Authorise a deposit of 1344 (requires_capture)", () => {
      createZeroAmountDepositIntent();
      cy.pmPaymentUpdateTest(pmDeposit.PmDepositAmount1344, globalState);
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmCard("PmServicePayThenVaultWithAcceptance"),
        globalState
      );
      confirmDeposit(1344, "manual", { status: "requires_capture" });
    });

    it("Capture the full deposit", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCapture1344.Request,
        pmDeposit.PmDepositCapture1344,
        globalState
      );
    });

    it("Void the captured deposit -> rejected", () => {
      cy.pmPaymentCancelTest(pmDeposit.PmDepositVoidAfterCapture, globalState);
    });

    it("A second deposit confirmed with the already used vault token is rejected", () => {
      createZeroAmountDepositIntent();
      cy.pmPaymentUpdateTest(pmDeposit.PmDepositAmount1344, globalState);
      confirmDeposit(
        1344,
        "manual",
        null,
        pmDeposit.PmDepositConfirmUsedToken.Response
      );
    });
  });
});
