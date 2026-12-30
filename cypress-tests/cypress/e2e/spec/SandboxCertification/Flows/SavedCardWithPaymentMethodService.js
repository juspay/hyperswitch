import * as fixtures from "../../../../fixtures/imports";
import State from "../../../../utils/State";
import getConnectorDetails from "../../../configs/Payment/Utils";

// Saving a card and paying with it for a merchant whose organization uses the
// payment method service: the same calls as ModularPmService/0000-CoreFlows,
// without its merchant setup and with the customer from the merchant setup.

let globalState;

function payWithSavedCard(useToken, cardCvc) {
  cy.step("Pay with the saved card", () => {
    // retrievePaymentCallTest checks the amount against `paymentAmount`
    globalState.set(
      "paymentAmount",
      fixtures.modularPmServicePaymentsCall.amount
    );

    cy.paymentWithSavedPMCall(
      globalState,
      { ...fixtures.modularPmServicePaymentsCall, confirm: false },
      useToken
    );
    cy.confirmWithSavedPMCall(
      globalState,
      {
        ...fixtures.modularPmServicePaymentsCall,
        payment_method_data: { card_token: { card_cvc: cardCvc } },
      },
      useToken
    );
  });

  cy.step("Retrieve Payment", () => {
    const data = getConnectorDetails(globalState.get("connectorId"))["card_pm"][
      "No3DSAutoCapture"
    ];
    cy.retrievePaymentCallTest({
      globalState,
      data,
      expectedIntentStatus: "succeeded",
    });
  });
}

describe("Saved card through the payment method service", () => {
  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);
    });
  });

  afterEach("flush global state", () => {
    cy.task("setGlobalState", globalState.data);
  });

  context("Payment method saved for a customer", () => {
    it("Payment Method Create call", () => {
      cy.paymentMethodCreateCall(globalState, fixtures.paymentMethodCreate);
    });

    it("Payments call with pm_id -> Retrieve Payment", () => {
      payWithSavedCard(
        false,
        fixtures.paymentMethodCreate.payment_method_data.card.card_cvc
      );
    });

    it("Update Payment Method call", () => {
      cy.updateSavedPMCall(globalState, fixtures.paymentMethodUpdate);
    });

    it("Payment Method List call", () => {
      cy.listSavedPMCall(globalState);
    });
  });

  context("Payment method saved through a payment method session", () => {
    it("Payment Method Session Create call", () => {
      cy.pmSessionCreateCall(globalState, fixtures.paymentMethodSessionCreate);
    });

    it("Payment Method Session Retrieve call", () => {
      cy.pmSessionRetrieveCall(globalState);
    });

    it("Payment Method Session List call", () => {
      cy.pmSessionListPMCall(globalState);
    });

    it("Payment Method Session Update call", () => {
      cy.pmSessionUpdatePMCall(
        globalState,
        fixtures.paymentMethodSessionUpdate
      );
    });

    it("Payment Method Session Confirm call", () => {
      cy.pmSessionConfirmCall(
        globalState,
        fixtures.paymentMethodSessionConfirm
      );
    });

    it("Get Payment Method from session token call", () => {
      cy.getPMFromTokenCall(globalState);
    });

    it("Payments call with pm_token -> Retrieve Payment", () => {
      payWithSavedCard(
        true,
        fixtures.paymentMethodSessionConfirm.payment_method_data.card.card_cvc
      );
    });
  });
});
