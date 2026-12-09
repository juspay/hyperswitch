import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import getConnectorDetails, * as utils from "../../configs/Payment/Utils";

const senderTypes = ["Individual", "Corporate"];
let globalState;

const getCardScenario = (scenario) =>
  getConnectorDetails(globalState.get("connectorId"))["card_pm"][scenario];

describe("Card - Account Funded Transaction flow test", () => {
  before("seed global state", function () {
    let skip = false;

    cy.task("getGlobalState")
      .then((state) => {
        globalState = new State(state);

        if (
          utils.shouldIncludeConnector(
            globalState.get("connectorId"),
            utils.CONNECTOR_LISTS.INCLUDE.AFT_SENDER_DETAILS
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

  senderTypes.forEach((senderType) => {
    context(`Card-NoThreeDS ${senderType} AFT payment flow`, () => {
      it("Create and Confirm AFT payment with sender details -> Retrieve Payment", () => {
        let shouldContinue = true;
        const scenario = `AFTNo3DS${senderType}AutoCapture`;

        cy.step("Create and Confirm AFT payment with sender details", () => {
          const data = getCardScenario(scenario);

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
            data: getCardScenario(scenario),
          });
        });
      });
    });

    context(`Card-ThreeDS ${senderType} AFT payment flow`, () => {
      it("Create and Confirm 3DS AFT payment with sender details -> handle redirection", () => {
        let shouldContinue = true;
        const scenario = `AFT3DS${senderType}AutoCapture`;

        cy.step(
          "Create and Confirm 3DS AFT payment with sender details",
          () => {
            const data = getCardScenario(scenario);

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
          }
        );

        cy.step("Handle AFT payment redirection", () => {
          if (!shouldContinue) {
            cy.task("cli_log", "Skipping step: Handle AFT payment redirection");
            return;
          }

          const expectedRedirection = fixtures.confirmBody["return_url"];
          cy.handleRedirection(globalState, expectedRedirection);
        });
      });
    });

    context(`Card-MIT ${senderType} AFT payment flow`, () => {
      it("Create off-session AFT CIT -> Create AFT MIT with sender details", function () {
        const mandateScenario = `AFTNo3DS${senderType}MandateAutoCapture`;
        const mitScenario = `AFT${senderType}MITAutoCapture`;

        // WorldpayXML does not support mandates or merchant-initiated payments.
        if (
          !getCardScenario(mandateScenario) ||
          !getCardScenario(mitScenario)
        ) {
          this.skip();
        }

        let shouldContinue = true;

        cy.step("Create off-session AFT CIT with sender details", () => {
          const data = getCardScenario(mandateScenario);

          cy.citForMandatesCallTest(
            fixtures.citConfirmBody,
            data,
            true,
            "automatic",
            "new_mandate",
            globalState
          );

          if (!utils.should_continue_further(data)) {
            shouldContinue = false;
          }
        });

        cy.step("Validate off-session payment method", () => {
          if (!shouldContinue) {
            cy.task(
              "cli_log",
              "Skipping step: Validate off-session payment method"
            );
            return;
          }

          cy.then(() => {
            expect(
              globalState.get("mandateSetupFutureUsage"),
              "CIT setup_future_usage"
            ).to.equal("off_session");
            expect(globalState.get("paymentMethodId"), "payment_method_id")
              .to.be.a("string")
              .and.match(/^pm_/);
          });
        });

        cy.step("Create AFT MIT with sender details", () => {
          if (!shouldContinue) {
            cy.task(
              "cli_log",
              "Skipping step: Create AFT MIT with sender details"
            );
            return;
          }

          cy.mitUsingPMId(
            fixtures.pmIdConfirmBody,
            getCardScenario(mitScenario),
            true,
            "automatic",
            globalState
          );
        });
      });
    });
  });
});
