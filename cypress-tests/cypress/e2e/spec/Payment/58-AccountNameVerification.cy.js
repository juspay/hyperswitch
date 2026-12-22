import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import getConnectorDetails, * as utils from "../../configs/Payment/Utils";

let globalState;

// #15138: enable_account_name_verification (Account Name Inquiry) is a
// connector-agnostic payment-intent-level flag forwarded to UCS.
describe("Card - Account Name Verification payment flow test", () => {
  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);
    });
  });

  afterEach("flush global state", () => {
    cy.task("setGlobalState", globalState.data);
  });

  context(
    "Card-NoThreeDS payment with enable_account_name_verification",
    () => {
      it("Create+Confirm Payment -> Retrieve Payment", () => {
        let shouldContinue = true;

        cy.step(
          "Create+Confirm Payment with enable_account_name_verification",
          () => {
            const data = getConnectorDetails(globalState.get("connectorId"))[
              "card_pm"
            ]["No3DSAutoCaptureWithAccountNameVerification"];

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
          }
        );

        cy.step("Retrieve Payment", () => {
          if (!shouldContinue) {
            cy.task("cli_log", "Skipping step: Retrieve Payment");
            return;
          }

          const data = getConnectorDetails(globalState.get("connectorId"))[
            "card_pm"
          ]["No3DSAutoCaptureWithAccountNameVerification"];

          cy.retrievePaymentCallTest({ globalState, data });
        });
      });
    }
  );
});
