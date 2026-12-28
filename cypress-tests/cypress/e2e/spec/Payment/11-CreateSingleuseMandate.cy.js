import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import {
  isModularPmFlow,
  isModularPmSpecEnabled,
} from "../../../utils/modularPmFlow";
import getConnectorDetails, * as utils from "../../configs/Payment/Utils";
import {
  pmDeposit,
  pmMandate,
  pmPayment,
} from "../../configs/Payment/ModularPm";
import { withConnectorCard } from "../../configs/Payment/ModularPmCards";

let globalState;
let modularPmGlobalState;
let originalCustomerId;

describe("Card - SingleUse Mandates flow test", () => {
  before(function () {
    // Changed to regular function instead of arrow function
    let skip = false;

    cy.task("getGlobalState")
      .then((state) => {
        globalState = new State(state);
        originalCustomerId = globalState.get("customerId");

        // Skip running test against a connector that is added in the exclude list,
        // and skip mandate flows entirely for modular PM flow runs
        if (
          isModularPmFlow(globalState) ||
          utils.shouldExcludeConnector(
            globalState.get("connectorId"),
            utils.CONNECTOR_LISTS.EXCLUDE.MANDATE_ID_TEST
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

  after("flush global state", () => {
    // This spec's contexts create their own customers for local mandate
    // testing, overwriting globalState.customerId. Restore the original
    // customer before flushing so later specs don't inherit one scoped to
    // this spec's own mandate tests.
    globalState.set("customerId", originalCustomerId);
    cy.task("setGlobalState", globalState.data);
  });

  context(
    "Card - NoThreeDS Create + Confirm Automatic CIT and MIT payment flow test",
    () => {
      let shouldContinue = true; // variable that will be used to skip tests if a previous test fails

      beforeEach(function () {
        if (!shouldContinue) {
          this.skip();
        }
      });

      it("Confirm No 3DS CIT", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["MandateSingleUseNo3DSAutoCapture"];

        cy.citForMandatesCallTest(
          fixtures.citConfirmBody,
          data,
          true,
          "automatic",
          "new_mandate",
          globalState
        );

        if (shouldContinue)
          shouldContinue = utils.should_continue_further(data);
      });

      it("Confirm No 3DS MIT", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["MITAutoCapture"];

        cy.mitForMandatesCallTest(
          fixtures.mitConfirmBody,
          data,
          true,
          "automatic",
          globalState
        );
      });
    }
  );

  context(
    "Card - NoThreeDS Create + Confirm Manual CIT and MIT payment flow test",
    () => {
      let shouldContinue = true; // variable that will be used to skip tests if a previous test fails

      beforeEach(function () {
        if (!shouldContinue) {
          this.skip();
        }
      });

      it("Confirm No 3DS CIT", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["MandateSingleUseNo3DSManualCapture"];

        cy.citForMandatesCallTest(
          fixtures.citConfirmBody,
          data,
          true,
          "manual",
          "new_mandate",
          globalState
        );

        if (shouldContinue)
          shouldContinue = utils.should_continue_further(data);
      });

      it("cit-capture-call-test", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["Capture"];

        cy.captureCallTest(fixtures.captureBody, data, globalState);

        if (shouldContinue)
          shouldContinue = utils.should_continue_further(data);
      });

      it("Confirm No 3DS MIT", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["MITManualCapture"];

        cy.mitForMandatesCallTest(
          fixtures.mitConfirmBody,
          data,
          true,
          "manual",
          globalState
        );

        if (shouldContinue)
          shouldContinue = utils.should_continue_further(data);
      });

      it("mit-capture-call-test", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["Capture"];

        cy.captureCallTest(fixtures.captureBody, data, globalState);

        if (shouldContinue)
          shouldContinue = utils.should_continue_further(data);
      });

      it("list-mandate-call-test", () => {
        cy.listMandateCallTest(globalState);
      });
    }
  );

  context(
    "Card - No threeDS Create + Confirm Manual CIT and MIT payment flow test",
    () => {
      let shouldContinue = true; // variable that will be used to skip tests if a previous test fails

      beforeEach(function () {
        if (!shouldContinue) {
          this.skip();
        }
      });

      it("Create No 3DS CIT", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["MandateSingleUseNo3DSManualCapture"];

        cy.citForMandatesCallTest(
          fixtures.citConfirmBody,
          data,
          true,
          "manual",
          "new_mandate",
          globalState
        );

        if (shouldContinue)
          shouldContinue = utils.should_continue_further(data);
      });

      it("cit-capture-call-test", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["Capture"];

        cy.captureCallTest(fixtures.captureBody, data, globalState);

        if (shouldContinue)
          shouldContinue = utils.should_continue_further(data);
      });

      it("Confirm No 3DS MIT", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["MITAutoCapture"];

        cy.mitForMandatesCallTest(
          fixtures.mitConfirmBody,
          data,
          true,
          "automatic",
          globalState
        );
      });

      it("list-mandate-call-test", () => {
        cy.listMandateCallTest(globalState);
      });
    }
  );

  context(
    "Card - Recurring mandate with greater mandate amount flow test",
    () => {
      let shouldContinue = true; // variable that will be used to skip tests if a previous test fails

      beforeEach(function () {
        if (!shouldContinue) {
          this.skip();
        }
      });

      it("No 3DS CIT", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["MandateSingleUseNo3DSManualCapture"];

        cy.citForMandatesCallTest(
          fixtures.citConfirmBody,
          data,
          true,
          "manual",
          "new_mandate",
          globalState
        );

        if (shouldContinue)
          shouldContinue = utils.should_continue_further(data);
      });

      it("cit-capture-call-test", () => {
        if (!shouldContinue) {
          this.skip();
        }
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["Capture"];

        cy.captureCallTest(fixtures.captureBody, data, globalState);

        if (shouldContinue)
          shouldContinue = utils.should_continue_further(data);
      });

      it("Retrieve payment", () => {
        if (!shouldContinue) {
          this.skip();
        }
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["Capture"];

        cy.retrievePaymentCallTest({ globalState, data });
      });

      it("Confirm No 3DS MIT", () => {
        if (!shouldContinue) {
          this.skip();
        }
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["MITExceedingMandateAmount"];

        cy.mitForMandatesCallTest(
          fixtures.mitConfirmBody,
          data,
          true,
          "manual",
          globalState
        );
      });
    }
  );

  context(
    "Card - NoThreeDS Zero Auth Mandate Create + Confirm Automatic CIT and Single use MIT payment flow test",
    () => {
      let shouldContinue = true; // variable that will be used to skip tests if a previous test fails

      beforeEach(function () {
        if (!shouldContinue) {
          this.skip();
        }
      });

      it("customer-create-call-test", () => {
        cy.createCustomerCallTest(fixtures.customerCreateBody, globalState);
      });

      it("Confirm No 3DS CIT", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["ZeroAuthMandate"];

        cy.citForMandatesCallTest(
          fixtures.citConfirmBody,
          data,
          true,
          "automatic",
          "setup_mandate",
          globalState
        );

        if (shouldContinue)
          shouldContinue = utils.should_continue_further(data);
      });

      it("retrieve-payment-call-test", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["ZeroAuthMandate"];

        cy.retrievePaymentCallTest({ globalState, data });
      });

      it("Confirm No 3DS MIT", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["MITAutoCapture"];

        cy.mitForMandatesCallTest(
          fixtures.mitConfirmBody,
          data,
          true,
          "automatic",
          globalState
        );
      });

      it("retrieve-payment-call-test", () => {
        const data = getConnectorDetails(globalState.get("connectorId"))[
          "card_pm"
        ]["MITAutoCapture"];

        cy.retrievePaymentCallTest({ globalState, data });
      });
    }
  );
});

// Modular Payment Method Service, runs only with PM_FLOW=modular. The legacy
// single-use mandate contexts above are skipped in modular runs; this covers a
// single-use mandate on the modular path. Expected requests/responses live in
// configs/Payment/ModularPm.js, the card is the connector's own.
describe("Modular Payment Method Service - Single-use mandate", () => {
  let modularPmSavedGlobalState;

  // The spec creates its own customer, so put the shared state back when it is
  // done: the legacy specs that follow keep using the customer they started with
  before("snapshot the shared global state", () => {
    cy.task("getGlobalState").then((state) => {
      modularPmSavedGlobalState = JSON.parse(JSON.stringify(state));
    });
  });

  after("restore the shared global state", () => {
    if (modularPmSavedGlobalState) {
      cy.task("setGlobalState", modularPmSavedGlobalState);
    }
  });

  let modularPmSpecShouldSkip = false;

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      modularPmGlobalState = new State(state);

      if (!isModularPmSpecEnabled(modularPmGlobalState)) {
        cy.task(
          "cli_log",
          "PM_FLOW=modular and PM_CARD_MODE=raw_card not set, or the connector is not supported — skipping the spec"
        );
        modularPmSpecShouldSkip = true;
      }
    });
  });

  beforeEach(function () {
    if (modularPmSpecShouldSkip) {
      this.skip();
    }
  });

  afterEach("flush global state", () => {
    cy.task("setGlobalState", modularPmGlobalState.data);
  });

  context("Automatic capture CIT establishes the single-use mandate", () => {
    it("Create a customer", () => {
      cy.customerCreateCall(modularPmGlobalState, {
        ...fixtures.customerCreate,
        merchant_reference_id: `s2s_single_use_${Date.now()}`,
      });
    });

    it("CIT with a single-use mandate", () => {
      cy.pmPaymentTest(
        withConnectorCard(
          pmPayment.PmPaymentRawCardCitSingleUse,
          modularPmGlobalState
        ),
        modularPmGlobalState
      );
    });

    it("The single-use mandate is active", () => {
      cy.pmMandateGetTest(pmMandate.PmMandateActive, modularPmGlobalState);
    });

    it("List the customer's mandates", () => {
      cy.pmMandateListTest(
        pmMandate.PmMandateListCustomer,
        modularPmGlobalState
      );
    });
  });

  context("MIT with the single-use mandate", () => {
    it("MIT above the mandate amount -> rejected", () => {
      cy.pmPaymentTest(
        pmPayment.PmPaymentMitAboveMandateAmount,
        modularPmGlobalState
      );
    });

    it("MIT within the mandate amount", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentMitWithMandate, modularPmGlobalState);
    });

    it("The mandate is used up -> revoked", () => {
      cy.pmMandateGetTest(pmMandate.PmMandateRevoked, modularPmGlobalState);
    });

    it("A second MIT on the used single-use mandate -> rejected", () => {
      cy.pmPaymentTest(
        pmPayment.PmPaymentMitMandateNotActive,
        modularPmGlobalState
      );
    });
  });

  // Candidate gap, see PmPaymentRawCardCitSingleUseManual in ModularPm.js
  context("Manual capture CIT creates no mandate (known gap)", () => {
    it("Create a customer", () => {
      cy.customerCreateCall(modularPmGlobalState, {
        ...fixtures.customerCreate,
        merchant_reference_id: `s2s_single_use_manual_${Date.now()}`,
      });
    });

    it("Manual capture CIT -> requires_capture without a mandate_id", () => {
      cy.pmPaymentTest(
        withConnectorCard(
          pmPayment.PmPaymentRawCardCitSingleUseManual,
          modularPmGlobalState
        ),
        modularPmGlobalState
      );
    });

    it("Capture the CIT", () => {
      cy.captureCallTest(
        pmDeposit.PmDepositCaptureSingleUseMandate.Request,
        pmDeposit.PmDepositCaptureSingleUseMandate,
        modularPmGlobalState
      );
    });

    it("The customer has no mandate after the capture", () => {
      cy.pmMandateListTest(pmMandate.PmMandateListNone, modularPmGlobalState);
    });
  });
});
