import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import {
  rawCustomerCreateCall,
  rawPaymentIntentCreateCall,
} from "../../../utils/modularPmServiceRaw";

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
      {
        Request: { amount: 0, confirm: false },
        Response: { status: 200 },
        Configs: {},
      },
      authentication_type,
      "manual",
      globalState
    );
  };

  const tokenizeAndConfirm = (
    amount,
    cardFixture = fixtures.paymentMethodSessionConfirm
  ) => {
    cy.pmSessionCreateCall(globalState, fixtures.paymentMethodSessionCreate);
    cy.pmSessionConfirmCall(globalState, cardFixture);

    globalState.set("paymentAmount", amount);
    cy.confirmWithSavedPMCall(
      globalState,
      {
        ...fixtures.modularPmServicePaymentsCall,
        amount,
        payment_method_data: {
          card_token: {
            card_cvc: cardFixture.payment_method_data.card.card_cvc,
          },
        },
      },
      true
    );
  };

  context("Manual capture - new card", () => {
    before(() => {
      rawCustomerCreateCall(globalState, {
        ...fixtures.customerCreate,
        merchant_reference_id: `s2s_capture_${Date.now()}`,
      }).then((response) => {
        expect(response.status, "customer create status").to.equal(200);
        globalState.set("customerId", response.body.id);
      });
    });

    it("Create deposit intent, set amount 1361, tokenize + confirm -> requires_capture", () => {
      createZeroAmountDepositIntent();
      cy.paymentUpdate(
        globalState.get("paymentID"),
        { amount: 1361, currency: "USD" },
        globalState,
        { expectedStatus: 200 }
      );
      tokenizeAndConfirm(1361);
    });

    it("Over-capture 2000 of 1361 -> rejected", () => {
      cy.captureCallTest(
        { amount_to_capture: 2000 },
        { Response: { body: {} } },
        globalState
      );
    });

    it("Partial capture 500 of 1361", () => {
      cy.captureCallTest(
        { amount_to_capture: 500 },
        {
          Response: {
            body: { amount_received: 500, status: "partially_captured" },
          },
        },
        globalState
      );
    });

    it("Capture again after a partial capture -> rejected", () => {
      cy.captureCallTest(
        { amount_to_capture: 500 },
        { Response: { body: {} } },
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
          { amount: 1362, currency: "USD" },
          globalState,
          { expectedStatus: 200 }
        );
        tokenizeAndConfirm(1362);
      });

      it("Capture without amount_to_capture captures the full 1362", () => {
        cy.captureCallTest(
          {},
          {
            Response: { body: { amount_received: 1362, status: "succeeded" } },
          },
          globalState
        );
      });

      it("Capture an already-captured deposit -> rejected", () => {
        cy.captureCallTest(
          { amount_to_capture: 1362 },
          { Response: { body: {} } },
          globalState
        );
      });
    }
  );

  context("3DS negative cases", () => {
    before(() => {
      rawCustomerCreateCall(globalState, {
        ...fixtures.customerCreate,
        merchant_reference_id: `s2s_3ds_neg_${Date.now()}`,
      }).then((response) => {
        expect(response.status, "customer create status").to.equal(200);
        globalState.set("customerId", response.body.id);
      });
    });

    it("Invalid authentication_type 'four_ds' -> rejected", () => {
      rawPaymentIntentCreateCall(globalState, {
        ...fixtures.modularPmServicePaymentsCall,
        amount: 0,
        confirm: false,
        capture_method: "manual",
        authentication_type: "four_ds",
      }).then((response) => {
        expect(response.status, "status").to.equal(400);
        expect(response.body.error, "error body").to.be.an("object");
        expect(response.body.error.code, "error code").to.not.equal("HE_00");
      });
    });

    it("3DS abandoned - create, tokenize, confirm (pending challenge)", () => {
      createZeroAmountDepositIntent("three_ds");
      cy.paymentUpdate(
        globalState.get("paymentID"),
        { amount: 1371, currency: "USD" },
        globalState,
        { expectedStatus: 200 }
      );
      tokenizeAndConfirm(1371, fixtures.pmsConfirm3dsChallenge);
    });

    it("Capture while waiting for the 3DS challenge -> rejected", () => {
      cy.captureCallTest(
        { amount_to_capture: 1371 },
        { Response: { body: {} } },
        globalState
      );
    });

    it("Refund while waiting for the 3DS challenge -> rejected", () => {
      cy.refundCallTest(
        { amount: 100, reason: "3ds pending refund attempt" },
        { Response: { body: {} } },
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
                fixtures.pmsConfirm3dsChallenge.payment_method_data.card
                  .card_cvc,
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
        { cancellation_reason: "player_cancelled_deposit" },
        { Response: { body: { status: "cancelled" } } },
        globalState
      );
    });
  });
});
