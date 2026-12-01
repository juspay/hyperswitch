import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import {
  captureFullAmount,
  cardData,
  isSurchargeServiceAvailable,
  refundShareOfOrderAmount,
  retrieveAfterCapture,
  shouldSkipExternalSurcharge,
} from "../../../utils/externalSurcharge";
import { should_continue_further } from "../../configs/Payment/Utils";

let globalState;
let originalCustomerId;
// Set once the card is saved; the merchant-initiated payments need it.
let cardSaved = false;

// Needs the surcharge connector that 03-ConnectorCreate creates from the
// "interpayments" entry in creds.json, and a router that can reach the
// surcharge service; the spec skips itself without either.
describe("External surcharge - merchant-initiated payments", () => {
  before("seed global state", function () {
    let skip = false;

    cy.task("getGlobalState")
      .then((state) => {
        globalState = new State(state);
        originalCustomerId = globalState.get("customerId");
        return shouldSkipExternalSurcharge(globalState);
      })
      .then((shouldSkip) => {
        skip = shouldSkip;
        if (!skip) {
          return isSurchargeServiceAvailable(globalState);
        }
      })
      .then((available) => {
        if (!skip && !available) {
          cy.task(
            "cli_log",
            "The surcharge service is not reachable in this environment, skipping the external surcharge spec"
          );
          skip = true;
        }
      })
      .then(() => {
        if (skip) {
          this.skip();
        }
      });
  });

  after("unlink the surcharge connector and restore the customer", () => {
    cy.unlinkSurchargeConnectorFromProfile(globalState);
    globalState.set("customerId", originalCustomerId);
    cy.task("setGlobalState", globalState.data);
  });

  it("Point the profile at the surcharge connector", () => {
    cy.linkSurchargeConnectorToProfile(globalState);
  });

  context("Save the card with a customer-initiated payment", () => {
    it("Create Customer -> Create Payment Intent -> Confirm CIT -> Retrieve Payment", () => {
      let shouldContinue = true;

      cy.step("Create Customer", () => {
        cy.createCustomerCallTest(fixtures.customerCreateBody, globalState);
      });

      cy.step("Create Payment Intent (off_session)", () => {
        const data = cardData(globalState, "PaymentIntentOffSession");
        cy.createPaymentIntentTest(
          fixtures.createPaymentBody,
          data,
          "no_three_ds",
          "automatic",
          globalState
        );
        if (!should_continue_further(data)) {
          shouldContinue = false;
        }
      });

      cy.step("Confirm CIT (saves the card for off-session use)", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: Confirm CIT");
          return;
        }
        const data = cardData(
          globalState,
          "PaymentMethodIdMandateNo3DSAutoCapture"
        );
        cy.citForMandatesCallTest(
          fixtures.citConfirmBody,
          data,
          true,
          "automatic",
          "new_mandate",
          globalState
        );
        if (!should_continue_further(data)) {
          shouldContinue = false;
        }
      });

      cy.step("Retrieve the CIT payment", () => {
        if (!shouldContinue) {
          cy.task("cli_log", "Skipping step: Retrieve the CIT payment");
          return;
        }
        cy.retrievePaymentCallTest({
          globalState,
          data: cardData(globalState, "PaymentMethodIdMandateNo3DSAutoCapture"),
        });
      });

      // Runs only if every command above passed.
      cy.then(() => {
        cardSaved = shouldContinue;
      });
    });
  });

  context("Automatic capture MIT", () => {
    it("MIT -> Retrieve Payment -> Partial refund", () => {
      let shouldContinue = true;
      const mitStep = (stepName, run) =>
        cy.step(stepName, () => {
          if (!cardSaved || !shouldContinue) {
            cy.task("cli_log", `Skipping step: ${stepName}`);
            return;
          }
          run();
        });

      // Compare with this payment's own surcharge, not an earlier one.
      cy.resetSurchargeState(globalState);

      mitStep("Confirm MIT (the response carries the surcharge)", () => {
        const data = cardData(globalState, "ExternalSurchargeMITAutoCapture");
        cy.mitUsingPMId(
          fixtures.pmIdConfirmBody,
          data,
          true,
          "automatic",
          globalState
        );
        if (!should_continue_further(data)) {
          shouldContinue = false;
        }
      });

      mitStep("Retrieve Payment (the surcharge is persisted)", () => {
        cy.retrievePaymentCallTest({
          globalState,
          data: cardData(globalState, "ExternalSurchargeRetrieve"),
        });
      });

      mitStep("Partial refund carries a share of the surcharge", () => {
        refundShareOfOrderAmount(globalState, 0.4, "mitSurchargeRefund");
      });
    });
  });

  context("Manual capture MIT", () => {
    it("MIT -> Capture -> Retrieve Payment -> Partial refund", () => {
      let shouldContinue = true;
      const mitStep = (stepName, run) =>
        cy.step(stepName, () => {
          if (!cardSaved || !shouldContinue) {
            cy.task("cli_log", `Skipping step: ${stepName}`);
            return;
          }
          run();
        });

      // Compare with this payment's own surcharge, not an earlier one.
      cy.resetSurchargeState(globalState);

      mitStep("Confirm MIT (the response carries the surcharge)", () => {
        const data = cardData(globalState, "ExternalSurchargeMITManualCapture");
        cy.mitUsingPMId(
          fixtures.pmIdConfirmBody,
          data,
          true,
          "manual",
          globalState
        );
        if (!should_continue_further(data)) {
          shouldContinue = false;
        }
      });

      mitStep("Capture the full charged amount", () => {
        captureFullAmount(globalState);
      });

      mitStep(
        "Retrieve Payment (the surcharge is persisted and all of it was received)",
        () => {
          retrieveAfterCapture(globalState, {
            captureFlow: "Capture",
            expectedReceived: "net_amount",
          });
        }
      );

      mitStep("Partial refund carries a share of the surcharge", () => {
        refundShareOfOrderAmount(globalState, 0.4, "mitManualSurchargeRefund");
      });
    });
  });
});
