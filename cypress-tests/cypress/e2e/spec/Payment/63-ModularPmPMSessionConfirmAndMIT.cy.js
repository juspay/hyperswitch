import State from "../../../utils/State";
import { isModularPmSpecEnabled } from "../../../utils/modularPmFlow";
import * as fixtures from "../../../fixtures/imports";
import getConnectorDetails from "../../configs/Payment/Utils";
import {
  pmSession,
  pmPayment,
  pmDelete,
} from "../../configs/Payment/ModularPm";

let globalState;

// The connector's own test cards (configs/Payment/<Connector>.js, card_pm)
const pmCard = (name) =>
  getConnectorDetails(globalState.get("connectorId"))["card_pm"][name];

// Expected requests/responses live in configs/Payment/ModularPm.js.
describe("Modular Payment Method Service - Payment method session confirm and MIT", () => {
  let specShouldSkip = false;

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);

      if (!isModularPmSpecEnabled(globalState)) {
        cy.task(
          "cli_log",
          "PM_FLOW=modular and PM_CARD_MODE=raw_card not set, or the connector is not supported — skipping the spec"
        );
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
      cy.pmSessionConfirmTest(pmCard("PmServiceSessionConfirm"), globalState);
    });

    it("Confirm a persistent session WITHOUT customer_acceptance stores it as volatile -> Pay with pm_token -> Retrieve Payment", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmCard("PmServiceMastercardSessionConfirmWithoutAcceptance"),
        globalState
      );
      cy.pmPayWithTokenTest(
        fixtures.modularPmServicePaymentsCall,
        pmCard("PmServiceMastercardSessionConfirmWithoutAcceptance"),
        globalState
      );
    });
  });

  context("On-session payment with the session's payment token", () => {
    it("Confirm with acceptance, then pay with the resulting token", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(pmCard("PmServiceSessionConfirm"), globalState);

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
                card_cvc: pmCard("PmServiceSessionConfirm").Request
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
      cy.pmCreateTest(pmCard("PmServiceMitSource"), globalState);
    });

    it("Make the CIT payment that gives the payment method a mandate to reuse", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentCitForMit, globalState);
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
      cy.pmCreateTest(pmCard("PmServiceMitSourceToDelete"), globalState);
      cy.pmDeleteTest(pmDelete.PmDeleteMitSource, globalState);
      cy.pmPaymentTest(pmPayment.PmPaymentMitDeletedPm, globalState);
    });
  });

  context("MIT request validations", () => {
    it("Create the saved payment method to validate against", () => {
      cy.pmCreateTest(pmCard("PmServiceMitSource"), globalState);
    });

    it("off_session false with recurring_details", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentMitOffSessionFalse, globalState);
    });

    it("off_session missing with recurring_details", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentMitOffSessionMissing, globalState);
    });

    it("unknown recurring_details type", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentMitUnknownRecurringType, globalState);
    });

    it("recurring_details data null", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentMitRecurringDataNull, globalState);
    });

    it("recurring_details data is a number", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentMitRecurringDataNumeric, globalState);
    });

    it("recurring_details data missing", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentMitRecurringDataMissing, globalState);
    });

    it("recurring_details as a string", () => {
      cy.pmPaymentTest(
        pmPayment.PmPaymentMitRecurringDetailsString,
        globalState
      );
    });

    it("recurring_details data empty", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentMitRecurringDataEmpty, globalState);
    });

    it("customer_id missing", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentMitNoCustomer, globalState);
    });

    it("unknown customer_id", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentMitUnknownCustomer, globalState);
    });

    it("negative amount", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentMitNegativeAmount, globalState);
    });

    it("invalid currency", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentMitInvalidCurrency, globalState);
    });

    it("payment_token and recurring_details together", () => {
      cy.pmPaymentTest(
        pmPayment.PmPaymentMitWithPaymentTokenAndRecurringDetails,
        globalState
      );
    });

    it("Payment method of another customer is rejected", () => {
      const originalCustomerId = globalState.get("customerId");

      cy.customerCreateCall(globalState, {
        ...fixtures.customerCreate,
        merchant_reference_id: `mit_other_customer_${Date.now()}`,
      });
      cy.pmCreateTest(pmCard("PmServiceOtherCustomersPm"), globalState);
      // `customerCreateCall` replaced the spec's customer; put it back so the
      // payment below is made by the first customer.
      cy.then(() => {
        globalState.set("customerId", originalCustomerId);
      });
      cy.pmPaymentTest(pmPayment.PmPaymentMitOtherCustomersPm, globalState);
    });
  });

  context("Payment token validations", () => {
    it("Unknown payment token is rejected", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentInvalidToken, globalState);
    });

    it("Session token of another customer is rejected", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(pmCard("PmServiceSessionConfirm"), globalState);
      cy.pmPaymentTest(pmPayment.PmPaymentTokenOfAnotherCustomer, globalState);
    });
  });

  context("pm_token off_session payment", () => {
    it("Confirm with acceptance, then an off_session payment with the token is rejected", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(pmCard("PmServiceSessionConfirm"), globalState);
      cy.pmPaymentTest(pmPayment.PmPaymentOffSessionWithToken, globalState);
    });
  });
});
