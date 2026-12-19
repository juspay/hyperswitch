import State from "../../../utils/State";
import * as fixtures from "../../../fixtures/imports";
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

      if (!globalState.get("pmServiceUrl")) {
        cy.task("cli_log", "PM_SERVICE_URL not set — skipping the spec");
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

  context("Setup - saved PM and a mandate-generating payment", () => {
    it("Create a PM to charge", () => {
      cy.pmCreateTest(pmCreate.PmCreateMandateSource, globalState);
    });

    it("Make the CIT payment that establishes the mandate", () => {
      cy.pmPaymentTest(pmPayment.PmPaymentCitEstablishMandate, globalState);
    });
  });

  context("List, get and revoke", () => {
    it("List mandate call test", () => {
      cy.listMandateCallTest(globalState);
    });

    it("Mandate GET call test", () => {
      cy.pmMandateGetTest(pmMandate.PmMandateActive, globalState);
    });

    it("Revoke mandate call test", () => {
      cy.revokeMandateCallTest(globalState);
    });
  });
});
