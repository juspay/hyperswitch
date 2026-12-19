import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import {
  rawCustomerCreateCall,
  rawPmGetCall,
} from "../../../utils/modularPmServiceRaw";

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
  const playerReferenceId = `s2s_player_${Date.now()}`;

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

  // The deposit's actual amount is only known once the player picks it in
  // the product UI — the intent is created at amount 0 first, same as the
  // Postman collection's WPG-S02/S09/S14 steps.
  const createZeroAmountDepositIntent = () => {
    cy.createPaymentIntentTest(
      fixtures.modularPmServicePaymentsCall,
      {
        Request: { amount: 0, confirm: false },
        Response: { status: 200 },
        Configs: {},
      },
      "no_three_ds",
      "manual",
      globalState
    );
  };

  context("Visit 1 - new card deposit", () => {
    it("Create the player as a customer (merchant_reference_id = player id)", () => {
      rawCustomerCreateCall(globalState, {
        ...fixtures.customerCreate,
        merchant_reference_id: playerReferenceId,
      }).then((response) => {
        expect(response.status, "customer create status").to.equal(200);
        globalState.set("customerId", response.body.id);
      });
    });

    it("Create deposit intent (amount 0, on_session, manual capture)", () => {
      createZeroAmountDepositIntent();
    });

    it("Set the deposit amount", () => {
      cy.paymentUpdate(
        globalState.get("paymentID"),
        { amount: 1311, currency: "USD" },
        globalState,
        { expectedStatus: 200 }
      );
    });

    it("Cards SDK tokenizes the NEW card (payment-method-session confirm)", () => {
      cy.pmSessionCreateCall(globalState, fixtures.paymentMethodSessionCreate);
      cy.pmSessionConfirmCall(
        globalState,
        fixtures.paymentMethodSessionConfirm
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
                fixtures.paymentMethodSessionConfirm.payment_method_data.card
                  .card_cvc,
            },
          },
        },
        true
      );
    });

    it("Capture the deposit", () => {
      cy.captureCallTest(
        { amount_to_capture: 1311 },
        { Response: { body: {} } },
        globalState
      );
    });

    it("Card saved by the first deposit is persistent and owned by the player", () => {
      cy.getPMFromTokenCall(globalState).then(() => {
        rawPmGetCall(globalState, globalState.get("paymentMethodId")).then(
          (response) => {
            expect(response.status, "PM get status").to.equal(200);
            expect(response.body.storage_type, "storage_type").to.equal(
              "persistent"
            );
            expect(response.body.customer_id, "customer_id").to.equal(
              globalState.get("customerId")
            );
          }
        );
      });
    });
  });

  context("Visit 2 - returning player, saved card", () => {
    it("Create the player again (same player id) -> IR_12 already exists", () => {
      rawCustomerCreateCall(globalState, {
        ...fixtures.customerCreate,
        merchant_reference_id: playerReferenceId,
      }).then((response) => {
        expect(response.status, "customer create status").to.equal(400);
        expect(response.body.error.code, "error code").to.equal("IR_12");
        expect(response.body.error.message, "error message").to.equal(
          "Customer with the given `customer_id` already exists"
        );
      });
    });

    it("Create deposit intent (amount 0, on_session, manual capture)", () => {
      createZeroAmountDepositIntent();
    });

    it("Set the deposit amount", () => {
      cy.paymentUpdate(
        globalState.get("paymentID"),
        { amount: 1312, currency: "USD" },
        globalState,
        { expectedStatus: 200 }
      );
    });

    it("Cards SDK re-enters the CVC (update-saved-payment-method)", () => {
      // A fresh PM session is required to carry a new client_secret/consent
      // for this deposit; the update targets the SAME saved card via
      // paymentMethodToken left over from Visit 1, it does not re-tokenize
      // the card number.
      cy.pmSessionCreateCall(globalState, fixtures.paymentMethodSessionCreate);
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
                fixtures.paymentMethodSessionConfirm.payment_method_data.card
                  .card_cvc,
            },
          },
        },
        true
      );
    });

    it("Capture the deposit", () => {
      cy.captureCallTest(
        { amount_to_capture: 1312 },
        { Response: { body: {} } },
        globalState
      );
    });
  });

  context("Void - cancel a deposit before and after authorisation", () => {
    it("Create the player for the void tests", () => {
      rawCustomerCreateCall(globalState, {
        ...fixtures.customerCreate,
        merchant_reference_id: `${playerReferenceId}_void`,
      }).then((response) => {
        expect(response.status, "customer create status").to.equal(200);
        globalState.set("customerId", response.body.id);
      });
    });

    it("Void before confirm - create a deposit intent, then void it (requires_payment_method -> cancelled)", () => {
      createZeroAmountDepositIntent();

      cy.voidCallTest(
        { cancellation_reason: "Player abandoned checkout" },
        { Response: { body: { status: "cancelled" } } },
        globalState
      );
    });

    it("Void before confirm - confirming the now-cancelled intent is rejected", () => {
      cy.pmSessionCreateCall(globalState, fixtures.paymentMethodSessionCreate);
      cy.pmSessionConfirmCall(
        globalState,
        fixtures.paymentMethodSessionConfirm
      );

      cy.confirmWithSavedPMCall(
        globalState,
        {
          ...fixtures.modularPmServicePaymentsCall,
          amount: 1341,
          payment_method_data: {
            card_token: {
              card_cvc:
                fixtures.paymentMethodSessionConfirm.payment_method_data.card
                  .card_cvc,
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
        { amount: 1342, currency: "USD" },
        globalState,
        { expectedStatus: 200 }
      );

      cy.pmSessionCreateCall(globalState, fixtures.paymentMethodSessionCreate);
      cy.pmSessionConfirmCall(
        globalState,
        fixtures.paymentMethodSessionConfirm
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
                fixtures.paymentMethodSessionConfirm.payment_method_data.card
                  .card_cvc,
            },
          },
        },
        true
      );

      cy.voidCallTest(
        { cancellation_reason: "Deposit abandoned after authorisation" },
        { Response: { body: { status: "cancelled" } } },
        globalState
      );
    });

    it("Capturing a voided deposit is rejected", () => {
      cy.captureCallTest(
        { amount_to_capture: 1342 },
        { Response: { body: {} } },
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
        { amount: 1342, reason: "void refund attempt" },
        { Response: { body: {} } },
        globalState
      );
    });
  });
});
