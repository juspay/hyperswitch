import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import getConnectorDetails, * as utils from "../../configs/Payment/Utils";

let globalState;

const getCardScenario = (scenario) =>
  getConnectorDetails(globalState.get("connectorId"))["card_pm"][scenario];

describe("Card - Account Funded Transaction with recipient details", () => {
  before("seed global state", function () {
    let skip = false;

    cy.task("getGlobalState")
      .then((state) => {
        globalState = new State(state);

        if (
          utils.shouldIncludeConnector(
            globalState.get("connectorId"),
            utils.CONNECTOR_LISTS.INCLUDE.AFT_RECIPIENT_DETAILS
          )
        ) {
          skip = true;
        }
      })
      .then(() => {
        if (skip) {
          this.skip();
        }
      });
  });

  afterEach("flush global state", () => {
    cy.task("setGlobalState", globalState.data);
  });

  context("Card-NoThreeDS AFT payment", () => {
    it("Create and Confirm AFT payment -> Retrieve payment", () => {
      let shouldContinue = true;

      cy.step("Create and Confirm AFT payment", () => {
        const data = getCardScenario("AFTNo3DSAutoCapture");

        cy.createConfirmPaymentTest(
          fixtures.createConfirmPaymentBody,
          data,
          "no_three_ds",
          "automatic",
          globalState
        );

        if (!utils.should_continue_further(data)) {
          shouldContinue = false;
        }
      });

      cy.step("Retrieve AFT payment", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: Retrieve AFT payment");
          return;
        }

        cy.retrievePaymentCallTest({
          globalState,
          data: getCardScenario("AFTNo3DSAutoCapture"),
          expectedIntentStatus: "succeeded",
          allKeysRequired: true,
        });
      });
    });
  });

  context("Card-ThreeDS AFT payment", () => {
    it("Create and Confirm 3DS AFT payment -> Handle redirection -> Retrieve payment", () => {
      let shouldContinue = true;

      cy.step("Create and Confirm 3DS AFT payment", () => {
        const data = getCardScenario("AFT3DSAutoCapture");

        cy.createConfirmPaymentTest(
          fixtures.createConfirmPaymentBody,
          data,
          "three_ds",
          "automatic",
          globalState
        );

        if (!utils.should_continue_further(data)) {
          shouldContinue = false;
        }
      });

      cy.step("Handle AFT payment redirection", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: Handle AFT payment redirection");
          return;
        }

        const expectedRedirection = fixtures.confirmBody["return_url"];
        cy.handleRedirection(globalState, expectedRedirection);
      });

      cy.step("Retrieve 3DS AFT payment", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: Retrieve 3DS AFT payment");
          return;
        }

        cy.retrievePaymentCallTest({
          globalState,
          data: getCardScenario("AFT3DSAutoCapture"),
          expectedIntentStatus: "succeeded",
          allKeysRequired: true,
        });
      });
    });
  });

  context("Card-NoThreeDS AFT payment with manual capture", () => {
    it("Create and Confirm AFT payment -> Capture -> Retrieve payment", () => {
      let shouldContinue = true;

      cy.step("Create and Confirm AFT payment for manual capture", () => {
        const data = getCardScenario("AFTNo3DSManualCapture");

        cy.createConfirmPaymentTest(
          fixtures.createConfirmPaymentBody,
          data,
          "no_three_ds",
          "manual",
          globalState
        );

        if (!utils.should_continue_further(data)) {
          shouldContinue = false;
        }
      });

      cy.step("Capture AFT payment", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: Capture AFT payment");
          return;
        }

        const data = getCardScenario("Capture");

        cy.captureCallTest(fixtures.captureBody, data, globalState);

        if (!utils.should_continue_further(data)) {
          shouldContinue = false;
        }
      });

      cy.step("Retrieve captured AFT payment", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: Retrieve captured AFT payment");
          return;
        }

        cy.retrievePaymentCallTest({
          globalState,
          data: getCardScenario("AFTNo3DSManualCapture"),
          expectedIntentStatus: "succeeded",
        });
      });
    });
  });

  context("Card-NoThreeDS AFT instant buy", () => {
    it("Create and Confirm AFT payment with a digital asset category", function () {
      const data = getCardScenario("AFTInstantBuy");

      // The digital asset category is a Stripe connector_metadata field.
      if (!data) {
        this.skip();
      }

      cy.createConfirmPaymentTest(
        fixtures.createConfirmPaymentBody,
        data,
        "no_three_ds",
        "automatic",
        globalState
      );
    });
  });

  context(
    "Card-NoThreeDS AFT payment without the recipient's last name",
    () => {
      it("Create and Confirm AFT payment -> 400 naming the missing field", () => {
        cy.createConfirmPaymentTest(
          fixtures.createConfirmPaymentBody,
          getCardScenario("AFTMissingRecipientName"),
          "no_three_ds",
          "automatic",
          globalState
        );
      });
    }
  );
});
