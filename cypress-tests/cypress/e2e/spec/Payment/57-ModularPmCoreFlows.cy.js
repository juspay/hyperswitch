import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { isModularPmSpecEnabled } from "../../../utils/modularPmFlow";
import getConnectorDetails from "../../configs/Payment/Utils";

let globalState;

describe("Modular Payment Method Service - Core Flows", () => {
  let specShouldSkip = false;

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);

      // The whole spec depends on the modular payment method service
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

  // In a full run the specs before this one (49, 50) create merchants of their
  // own and leave them in the global state, with an API key and profile that
  // the modular service rejects. Go back to the merchant that 03 created
  before("use the suite merchant", function () {
    if (specShouldSkip) {
      return;
    }
    cy.task("getGlobalState").then((state) => {
      cy.restoreSuiteMerchant(new State(state)).then(() => {
        cy.task("getGlobalState").then((restored) => {
          globalState = new State(restored);
        });
      });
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

  context("Customer and payment method core flows", () => {
    it("Customer create call", () => {
      cy.customerCreateCall(globalState, fixtures.customerCreate);
    });

    it("Payment Method Create call", () => {
      cy.paymentMethodCreateCall(globalState, fixtures.paymentMethodCreate);
    });

    it("Get Raw Payment Method Details call", () => {
      cy.getRawPaymentMethodDetailsCall(
        globalState,
        fixtures.paymentMethodCreate
      );
    });

    it("Payments call with pm_id -> Retrieve Payment", () => {
      cy.step("Payments call with pm_id", () => {
        // `retrievePaymentCallTest` asserts the retrieved amount against
        // `paymentAmount`, which `paymentWithSavedPMCall` does not set
        globalState.set(
          "paymentAmount",
          fixtures.modularPmServicePaymentsCall.amount
        );

        cy.paymentWithSavedPMCall(globalState, {
          ...fixtures.modularPmServicePaymentsCall,
          confirm: false,
        });

        cy.confirmWithSavedPMCall(globalState, {
          ...fixtures.modularPmServicePaymentsCall,
          payment_method_data: {
            card_token: {
              card_cvc:
                fixtures.paymentMethodCreate.payment_method_data.card.card_cvc,
            },
          },
        });
      });

      cy.step("Retrieve Payment", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["No3DSAutoCapture"];

        cy.retrievePaymentCallTest({
          globalState,
          data,
          expectedIntentStatus: "succeeded",
        });
      });
    });

    it("Update Payment Method call", () => {
      cy.updateSavedPMCall(globalState, fixtures.paymentMethodUpdate);
    });

    it("Payment Method List call", () => {
      cy.listSavedPMCall(globalState);
    });
  });

  context("Payment method session core flows", () => {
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
      cy.step("Payments call with pm_token", () => {
        globalState.set(
          "paymentAmount",
          fixtures.modularPmServicePaymentsCall.amount
        );

        cy.paymentWithSavedPMCall(
          globalState,
          {
            ...fixtures.modularPmServicePaymentsCall,
            confirm: false,
          },
          true
        );

        cy.confirmWithSavedPMCall(
          globalState,
          {
            ...fixtures.modularPmServicePaymentsCall,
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

      cy.step("Retrieve Payment", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["No3DSAutoCapture"];

        cy.retrievePaymentCallTest({
          globalState,
          data,
          expectedIntentStatus: "succeeded",
        });
      });
    });
  });
});
