import State from "../../../utils/State";
import * as fixtures from "../../../fixtures/imports";
import {
  pmCreate,
  pmSession,
  pmSessionConfirm,
  pmPayment,
  pmDelete,
} from "../../configs/ModularPmService/Commons";

let globalState;

// Expected requests/responses live in configs/ModularPmService/Commons.js.
describe("Modular Payment Method Service - Payment method session confirm and MIT", () => {
  let specShouldSkip = false;

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);

      if (!globalState.get("pmServiceUrl")) {
        cy.task("cli_log", "PM_SERVICE_URL not set — skipping the spec");
        specShouldSkip = true;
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

  context("Session confirm - acceptance variations", () => {
    it("Confirm a persistent session with customer_acceptance", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirmWithAcceptance,
        globalState
      );
    });

    it("Confirm a persistent session WITHOUT customer_acceptance stores it as volatile -> Pay with pm_token -> Retrieve Payment", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirmWithoutAcceptance,
        globalState
      );
      cy.pmPayWithTokenTest(
        fixtures.modularPmServicePaymentsCall,
        pmSessionConfirm.PmSessionConfirmWithoutAcceptance,
        globalState
      );
    });
  });

  context("On-session payment with the session's payment token", () => {
    it("Confirm with acceptance, then pay with the resulting token", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirmWithAcceptance,
        globalState
      );

      cy.step("Payment call with pm_token", () => {
        globalState.set(
          "paymentAmount",
          fixtures.modularPmServicePaymentsCall.amount
        );

        cy.paymentWithSavedPMCall(
          globalState,
          { ...fixtures.modularPmServicePaymentsCall, confirm: false },
          true
        );

        cy.confirmWithSavedPMCall(
          globalState,
          {
            ...fixtures.modularPmServicePaymentsCall,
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
    });
  });

  context("MIT payments via saved payment method id", () => {
    it("Create the saved payment method to charge", () => {
      cy.pmCreateTest(pmCreate.PmCreateMitSource, globalState);
    });

    it("Off-session MIT with recurring_details by payment method id", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentMitOffSessionRecurring, globalState);
    });

    it("Subsequent off-session MIT with the same payment method id", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentMitOffSessionRecurring, globalState);
    });

    it("MIT payment WITHOUT the off_session flag is rejected", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentMitWithoutOffSession, globalState);
    });
  });

  context("MIT payments against a payment method that does not exist", () => {
    it("Off-session MIT with an unknown payment method id is rejected", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentMitUnknownPm, globalState);
    });

    // Known product bug (MODULAR_PM_SERVICE_ISSUES.md): the MIT after the
    // delete returns 500 HE_00 instead of the 404 HE_02 an unknown id gets.
    it("Create a payment method -> Delete it -> Off-session MIT with the deleted payment method id is rejected", () => {
      cy.pmCreateTest(pmCreate.PmCreateMitSourceToDelete, globalState);
      cy.pmDeleteTest(pmDelete.PmDeleteMitSource, globalState);
      cy.pmPaymentTest(pmPayment.PmPaymentMitDeletedPm, globalState);
    });
  });

  context("pm_token off_session payment against a persistent-stored PM", () => {
    it("Confirm with acceptance, then pay off_session with the token", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirmWithAcceptance,
        globalState
      );

      cy.paymentWithSavedPMCall(
        globalState,
        {
          ...fixtures.modularPmServicePaymentsCall,
          off_session: true,
          confirm: true,
        },
        true
      );
    });
  });
});
