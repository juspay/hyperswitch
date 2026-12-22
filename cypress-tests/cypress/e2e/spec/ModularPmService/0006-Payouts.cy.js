import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import * as utils from "../../configs/Payout/Utils";

let globalState;

// Payouts to a card. They follow the v1 payout suite: the
// payout connector account comes from the connector credentials file (`<connector>_payout`),
// the expected requests and responses from configs/Payout, and the spec skips
// itself when the connector under test has no payout credentials or no card payout.
// Run it with a payout connector, for example CYPRESS_CONNECTOR=adyen.
describe("Modular Payment Method Service - payouts", () => {
  let specShouldSkip = false;

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);
      // Decided again by this spec's payout connector step; a value left by an
      // earlier spec or run must not skip this one.
      globalState.set("payoutsExecution", undefined);

      if (
        utils.shouldExcludeConnector(
          globalState.get("connectorId"),
          utils.CONNECTOR_LISTS.EXCLUDE.CARD_TEST
        )
      ) {
        specShouldSkip = true;
      }
    });
  });

  beforeEach(function () {
    if (specShouldSkip || globalState.get("payoutsExecution") === false) {
      this.skip();
    }
  });

  afterEach("flush global state", () => {
    cy.task("setGlobalState", globalState.data);
  });

  context(
    "Setup - merchant, api key, payouts, customer and payout connector",
    () => {
      it("merchant create call", () => {
        cy.merchantCreateCallTest(fixtures.merchantCreateBody, globalState);
      });

      it("API key create call", () => {
        cy.apiKeyCreateTest(fixtures.apiKeyCreateBody, globalState);
      });

      it("Enable payouts for the merchant", () => {
        // The wait for the router to pick it up happens below, by polling.
        cy.enablePayouts(globalState, undefined, false);
      });

      it("Customer create call", () => {
        cy.createCustomerCallTest(fixtures.customerCreateBody, globalState);
      });

      it("Payout connector create call", () => {
        cy.createPayoutConnectorCallTest(
          "payout_processor",
          fixtures.createConnectorBody,
          globalState
        );
      });

      it("Wait until the router allows payouts (asks every 10 s, up to 310 s)", () => {
        cy.waitForPayoutsEnabled(fixtures.createPayoutBody, globalState);
      });
    }
  );

  context("Payout to a card with auto fulfill", () => {
    let shouldContinue = true;

    beforeEach(function () {
      if (!shouldContinue) {
        this.skip();
      }
    });

    it("Create and confirm the payout with auto fulfill", () => {
      const data = utils.getConnectorDetails(globalState.get("connectorId"))[
        "card_pm"
      ]["Fulfill"];

      cy.createConfirmPayoutTest(
        fixtures.createPayoutBody,
        data,
        true,
        true,
        globalState
      );

      shouldContinue = utils.should_continue_further(data);
    });

    it("Retrieve the payout with force sync", () => {
      cy.retrievePayoutCallTest(globalState);
    });
  });
});
