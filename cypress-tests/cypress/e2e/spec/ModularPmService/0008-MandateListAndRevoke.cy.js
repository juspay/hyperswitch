import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { isModularPmFlow } from "../../../utils/modularPmFlow";
import {
  pmCreate,
  pmPayment,
  pmMandate,
} from "../../configs/ModularPmService/Commons";

let globalState;

// Expected requests/responses live in configs/ModularPmService/Commons.js.
describe("Modular Payment Method Service - Mandate list, get and revoke", () => {
  let specShouldSkip = false;

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);

      if (!isModularPmFlow(globalState)) {
        cy.task(
          "cli_log",
          "PM_FLOW=modular and PM_CARD_MODE=raw_card not set — skipping the spec"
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

  context("Saved-method CIT creates no mandate object (known gap)", () => {
    it("Create a PM to charge", () => {
      cy.pmCreateTest(pmCreate.PmCreateMandateSource, globalState);
    });

    it("A CIT on the saved PM succeeds but returns no mandate_id", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentSavedCitNoMandateId, globalState);
    });
  });

  context("Setup - raw-card CIT that establishes a multi-use mandate", () => {
    it("Make the raw-card CIT payment", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentRawCardCitMultiUse, globalState);
    });
  });

  context("Get and list an active mandate", () => {
    it("Mandate GET call test", () => {
      cy.pmMandateGetTest(pmMandate.PmMandateActive, globalState);
    });

    it("List the customer's mandates", () => {
      cy.pmMandateListTest(pmMandate.PmMandateListCustomer, globalState);
    });

    it("List the merchant's active mandates", () => {
      cy.pmMandateListTest(pmMandate.PmMandateListFilterActive, globalState);
    });

    it("Get an unknown mandate", () => {
      cy.pmMandateGetTest(pmMandate.PmMandateUnknown, globalState);
    });

    it("Get a mandate without an api key", () => {
      cy.pmMandateGetTest(pmMandate.PmMandateNoAuth, globalState);
    });

    it("List the mandates of an unknown customer", () => {
      cy.pmMandateListTest(pmMandate.PmMandateListUnknownCustomer, globalState);
    });

    it("List the customer's mandates without an api key", () => {
      cy.pmMandateListTest(pmMandate.PmMandateListNoAuth, globalState);
    });

    it("List mandates with a negative limit", () => {
      cy.pmMandateListTest(pmMandate.PmMandateListNegativeLimit, globalState);
    });
  });

  context("MIT payments on the mandate", () => {
    it("MIT with the mandate id", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentMitWithMandate, globalState);
    });

    it("A second MIT on the multi-use mandate", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentMitWithMandate, globalState);
    });

    it("MIT with an unknown mandate id", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentMitMandateUnknown, globalState);
    });

    it("MIT without a customer", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentMitMandateNoCustomer, globalState);
    });
  });

  context("MIT with another customer", () => {
    // The second customer replaces `customerId` in the shared global state;
    // restore the spec's customer afterwards so later specs use the original.
    let originalCustomerId;

    before(() => {
      originalCustomerId = globalState.get("customerId");
    });

    after(() => {
      globalState.set("customerId", originalCustomerId);
      cy.task("setGlobalState", globalState.data);
    });

    it("MIT with the mandate of another customer", () => {
      cy.customerCreateCall(globalState, {
        ...fixtures.customerCreate,
        merchant_reference_id: `mandate_other_${Date.now()}`,
      });
      cy.pmPaymentTest(pmPayment.PmPaymentMitMandateOtherCustomer, globalState);
    });
  });

  context("Revoke", () => {
    it("Revoke an unknown mandate", () => {
      cy.pmMandateRevokeTest(pmMandate.PmMandateRevokeUnknown, globalState);
    });

    it("Revoke a mandate without an api key", () => {
      cy.pmMandateRevokeTest(pmMandate.PmMandateRevokeNoAuth, globalState);
    });

    it("Revoke the mandate", () => {
      cy.pmMandateRevokeTest(pmMandate.PmMandateRevoke, globalState);
    });

    it("Revoke the mandate again", () => {
      cy.pmMandateRevokeTest(pmMandate.PmMandateRevokeAgain, globalState);
    });
  });

  context("After the mandate is revoked", () => {
    it("Mandate GET call test shows it as revoked", () => {
      cy.pmMandateGetTest(pmMandate.PmMandateRevoked, globalState);
    });

    it("The customer's mandate list shows it as revoked", () => {
      cy.pmMandateListTest(pmMandate.PmMandateListCustomerRevoked, globalState);
    });

    it("The revoked filter lists it", () => {
      cy.pmMandateListTest(pmMandate.PmMandateListFilterRevoked, globalState);
    });

    it("The active filter no longer lists it", () => {
      cy.pmMandateListTest(
        pmMandate.PmMandateListFilterActiveAbsent,
        globalState
      );
    });

    it("MIT on the revoked mandate is rejected", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentMitMandateNotActive, globalState);
    });
  });

  context("Single-use mandate", () => {
    it("Make the raw-card CIT payment that establishes a single-use mandate", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentRawCardCitSingleUse, globalState);
    });

    it("MIT with the single-use mandate", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentMitWithMandate, globalState);
    });

    it("A second MIT on the used single-use mandate is rejected", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentMitMandateNotActive, globalState);
    });
  });
});
