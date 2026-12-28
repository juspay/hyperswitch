import State from "../../../utils/State";
import { isModularPmFlow } from "../../../utils/modularPmFlow";
import * as fixtures from "../../../fixtures/imports";
import {
  pmCreate,
  pmCvcAtConfirm,
  pmSession,
  pmSessionConfirm,
} from "../../configs/ModularPmService/Commons";

let globalState;

// Expected requests/responses live in configs/ModularPmService/Commons.js.
describe("Modular Payment Method Service - Card CVC variations", () => {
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

  // Known product bug (MODULAR_PM_SERVICE_ISSUES.md): confirming a payment
  // with a saved PM that has no CVC, and no CVC at confirm, returns 500 HE_00.
  // A missing CVC must never produce a 5xx, so the "no CVC at confirm" tests
  // below keep failing until the service is fixed.
  context("Card saved without CVC", () => {
    it("Create a card without CVC (with cardholder name) -> Pay with pm_id and no CVC at confirm -> Retrieve Payment", () => {
      cy.pmCreateTest(pmCreate.PmCreateNoCvc, globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreateNoCvc,
        globalState
      );
    });

    it("Create a card without CVC (with cardholder name) -> Pay with pm_id and CVC at confirm -> Retrieve Payment", () => {
      cy.pmCreateTest(pmCreate.PmCreateNoCvcPayWithCvc, globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreateNoCvcPayWithCvc,
        globalState,
        "123"
      );
    });

    it("Create a card without CVC (without cardholder name) -> Pay with pm_id and no CVC at confirm -> Retrieve Payment", () => {
      cy.pmCreateTest(pmCreate.PmCreateNoCvcNoHolderName, globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreateNoCvcNoHolderName,
        globalState
      );
    });

    it("Create a card without CVC (without cardholder name) -> Pay with pm_id and CVC at confirm -> Retrieve Payment", () => {
      cy.pmCreateTest(
        pmCreate.PmCreateNoCvcNoHolderNamePayWithCvc,
        globalState
      );
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreateNoCvcNoHolderNamePayWithCvc,
        globalState,
        "123"
      );
    });

    it("Create a card without CVC (with empty cardholder name) -> Pay with pm_id and no CVC at confirm -> Retrieve Payment", () => {
      cy.pmCreateTest(pmCreate.PmCreateNoCvcEmptyHolderName, globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreateNoCvcEmptyHolderName,
        globalState
      );
    });

    it("Create a card without CVC (with empty cardholder name) -> Pay with pm_id and CVC at confirm -> Retrieve Payment", () => {
      cy.pmCreateTest(
        pmCreate.PmCreateNoCvcEmptyHolderNamePayWithCvc,
        globalState
      );
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreateNoCvcEmptyHolderNamePayWithCvc,
        globalState,
        "123"
      );
    });
  });

  context("Card saved with CVC", () => {
    it("Create a card with CVC -> Pay with pm_id and the saved CVC at confirm -> Retrieve Payment", () => {
      cy.pmCreateTest(pmCreate.PmCreatePersistent, globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreatePersistent,
        globalState
      );
    });

    it("Create a card with CVC -> Pay with pm_id and no CVC at confirm -> Retrieve Payment", () => {
      cy.pmCreateTest(pmCreate.PmCreateWithCvcPayWithoutCvc, globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreateWithCvcPayWithoutCvc,
        globalState,
        null
      );
    });
  });

  context("Payment method session", () => {
    it("Create a session -> Confirm without card_cvc is rejected", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
      cy.pmSessionConfirmTest(
        pmSessionConfirm.PmSessionConfirmNoCvc,
        globalState
      );
    });
  });

  // The collection's saved-card cases: a wrong CVC, and the card saved again
  // with its CVC (the stored CVC is single-use, so saving it again refreshes it).
  context("Wrong CVC and saving the card again", () => {
    it("Create a card with a CVC -> pay with a wrong CVC is not a server error", () => {
      cy.pmCreateTest(pmCreate.PmCreateSavedForWrongCvc, globalState);
      cy.pmSavedCardConfirmTest(
        fixtures.modularPmServicePaymentsCall,
        pmCvcAtConfirm.WrongCvcNotAServerError,
        globalState
      );
    });

    it("Save the same card again with its CVC -> the same payment method, CVC stored again", () => {
      cy.pmCreateTest(pmCreate.PmCreateSavedForWrongCvcAgain, globalState);
    });
  });
});
