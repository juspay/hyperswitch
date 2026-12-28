import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import {
  isModularPmFlow,
  isModularPmSpecEnabled,
} from "../../../utils/modularPmFlow";
import getConnectorDetails, * as utils from "../../configs/Payment/Utils";
import {
  pmCreate,
  pmPayment,
  pmMandate,
} from "../../configs/Payment/ModularPm";
import { withConnectorCard } from "../../configs/Payment/ModularPmCards";

let modularPmGlobalState;
let globalState;

describe("Card - List and revoke Mandates flow test", () => {
  before(function () {
    // Changed to regular function instead of arrow function
    let skip = false;

    cy.task("getGlobalState")
      .then((state) => {
        globalState = new State(state);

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

      it("list-mandate-call-test", () => {
        cy.listMandateCallTest(globalState);
      });

      it("revoke-mandate-call-test", () => {
        cy.revokeMandateCallTest(globalState);
      });

      it("revoke-revoked-mandate-call-test", () => {
        cy.revokeMandateCallTest(globalState);
      });
    }
  );
  context("Card - Zero auth CIT and MIT payment flow test", () => {
    let shouldContinue = true; // variable that will be used to skip tests if a previous test fails

    beforeEach(function () {
      if (!shouldContinue) {
        this.skip();
      }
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

      if (shouldContinue) shouldContinue = utils.should_continue_further(data);
    });

    it("list-mandate-call-test", () => {
      cy.listMandateCallTest(globalState);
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

    it("revoke-mandate-call-test", () => {
      cy.revokeMandateCallTest(globalState);
    });
  });
});

// Modular Payment Method Service (65-ModularPmMandateListAndRevoke), runs only with PM_FLOW=modular
// Expected requests/responses live in configs/Payment/ModularPm.js.
describe("Modular Payment Method Service - Mandate list, get and revoke", () => {
  let modularPmSavedGlobalState;

  // The modular specs can create their own customer (and, for the flag specs,
  // their own merchant), so put the shared state back when they are done: the
  // legacy specs that follow keep using the merchant, API key and customer
  // they started with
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

  context("Saved-method CIT creates no mandate object (known gap)", () => {
    it("Create a PM to charge", () => {
      cy.pmCreateTest(pmCreate.PmCreateMandateSource, modularPmGlobalState);
    });

    it("A CIT on the saved PM succeeds but returns no mandate_id", () => {
      cy.pmPaymentTest(
        pmPayment.PmPaymentSavedCitNoMandateId,
        modularPmGlobalState
      );
    });
  });

  context("Setup - raw-card CIT that establishes a multi-use mandate", () => {
    it("Make the raw-card CIT payment", () => {
      cy.pmPaymentTest(
        withConnectorCard(
          pmPayment.PmPaymentRawCardCitMultiUse,
          modularPmGlobalState
        ),
        modularPmGlobalState
      );
    });
  });

  context("Get and list an active mandate", () => {
    it("Mandate GET call test", () => {
      cy.pmMandateGetTest(pmMandate.PmMandateActive, modularPmGlobalState);
    });

    it("List the customer's mandates", () => {
      cy.pmMandateListTest(
        pmMandate.PmMandateListCustomer,
        modularPmGlobalState
      );
    });

    it("List the merchant's active mandates", () => {
      cy.pmMandateListTest(
        pmMandate.PmMandateListFilterActive,
        modularPmGlobalState
      );
    });

    it("Get an unknown mandate", () => {
      cy.pmMandateGetTest(pmMandate.PmMandateUnknown, modularPmGlobalState);
    });

    it("Get a mandate without an api key", () => {
      cy.pmMandateGetTest(pmMandate.PmMandateNoAuth, modularPmGlobalState);
    });

    it("List the mandates of an unknown customer", () => {
      cy.pmMandateListTest(
        pmMandate.PmMandateListUnknownCustomer,
        modularPmGlobalState
      );
    });

    it("List the customer's mandates without an api key", () => {
      cy.pmMandateListTest(pmMandate.PmMandateListNoAuth, modularPmGlobalState);
    });

    it("List mandates with a negative limit", () => {
      cy.pmMandateListTest(
        pmMandate.PmMandateListNegativeLimit,
        modularPmGlobalState
      );
    });
  });

  context("MIT payments on the mandate", () => {
    it("MIT with the mandate id", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentMitWithMandate, modularPmGlobalState);
    });

    it("A second MIT on the multi-use mandate", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentMitWithMandate, modularPmGlobalState);
    });

    it("MIT with an unknown mandate id", () => {
      cy.pmPaymentTest(
        pmPayment.PmPaymentMitMandateUnknown,
        modularPmGlobalState
      );
    });

    it("MIT without a customer", () => {
      cy.pmPaymentTest(
        pmPayment.PmPaymentMitMandateNoCustomer,
        modularPmGlobalState
      );
    });
  });

  context("MIT with another customer", () => {
    // The second customer replaces `customerId` in the shared global state;
    // restore the spec's customer afterwards so later specs use the original.
    let originalCustomerId;

    before(() => {
      originalCustomerId = modularPmGlobalState.get("customerId");
    });

    after(() => {
      modularPmGlobalState.set("customerId", originalCustomerId);
      cy.task("setGlobalState", modularPmGlobalState.data);
    });

    it("MIT with the mandate of another customer", () => {
      cy.customerCreateCall(modularPmGlobalState, {
        ...fixtures.customerCreate,
        merchant_reference_id: `mandate_other_${Date.now()}`,
      });
      cy.pmPaymentTest(
        pmPayment.PmPaymentMitMandateOtherCustomer,
        modularPmGlobalState
      );
    });
  });

  context("Revoke", () => {
    it("Revoke an unknown mandate", () => {
      cy.pmMandateRevokeTest(
        pmMandate.PmMandateRevokeUnknown,
        modularPmGlobalState
      );
    });

    it("Revoke a mandate without an api key", () => {
      cy.pmMandateRevokeTest(
        pmMandate.PmMandateRevokeNoAuth,
        modularPmGlobalState
      );
    });

    it("Revoke the mandate", () => {
      cy.pmMandateRevokeTest(pmMandate.PmMandateRevoke, modularPmGlobalState);
    });

    it("Revoke the mandate again", () => {
      cy.pmMandateRevokeTest(
        pmMandate.PmMandateRevokeAgain,
        modularPmGlobalState
      );
    });
  });

  context("After the mandate is revoked", () => {
    it("Mandate GET call test shows it as revoked", () => {
      cy.pmMandateGetTest(pmMandate.PmMandateRevoked, modularPmGlobalState);
    });

    it("The customer's mandate list shows it as revoked", () => {
      cy.pmMandateListTest(
        pmMandate.PmMandateListCustomerRevoked,
        modularPmGlobalState
      );
    });

    it("The revoked filter lists it", () => {
      cy.pmMandateListTest(
        pmMandate.PmMandateListFilterRevoked,
        modularPmGlobalState
      );
    });

    it("The active filter no longer lists it", () => {
      cy.pmMandateListTest(
        pmMandate.PmMandateListFilterActiveAbsent,
        modularPmGlobalState
      );
    });

    it("MIT on the revoked mandate is rejected", () => {
      cy.pmPaymentTest(
        pmPayment.PmPaymentMitMandateNotActive,
        modularPmGlobalState
      );
    });
  });

  context("Single-use mandate", () => {
    it("Make the raw-card CIT payment that establishes a single-use mandate", () => {
      cy.pmPaymentTest(
        withConnectorCard(
          pmPayment.PmPaymentRawCardCitSingleUse,
          modularPmGlobalState
        ),
        modularPmGlobalState
      );
    });

    it("MIT with the single-use mandate", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentMitWithMandate, modularPmGlobalState);
    });

    it("A second MIT on the used single-use mandate is rejected", () => {
      cy.pmPaymentTest(
        pmPayment.PmPaymentMitMandateNotActive,
        modularPmGlobalState
      );
    });
  });
});
