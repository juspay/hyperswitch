import State from "../../../utils/State";
import { pmCreate } from "../../configs/ModularPmService/Commons";

let globalState;

// Expected requests/responses live in configs/ModularPmService/Commons.js.
describe("Modular Payment Method Service - PM Create: billing, card field and tokenization variations", () => {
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

  context("Billing variations", () => {
    it("Create a persistent card payment method without billing details", () => {
      cy.pmCreateTest(pmCreate.PmCreateNoBilling, globalState);
    });

    it("Create a persistent card payment method with partial billing details", () => {
      cy.pmCreateTest(pmCreate.PmCreatePartialBilling, globalState);
    });
  });

  context("Network tokenization", () => {
    it("Create a payment method with network tokenization enabled", () => {
      cy.pmCreateTest(pmCreate.PmCreateNetworkTokenization, globalState);
    });
  });

  context("Card holder name / nickname variations", () => {
    it("Create a card without card_holder_name", () => {
      cy.pmCreateTest(pmCreate.PmCreateNoHolderName, globalState);
    });

    it("Create a card without CVC and cardholder name", () => {
      cy.pmCreateTest(pmCreate.PmCreateNoCvcNoHolderName, globalState);
    });

    it("nick_name provided without holder name", () => {
      cy.pmCreateTest(pmCreate.PmCreateNickNameWithoutHolderName, globalState);
    });

    it("cardholder name empty string is stored as empty", () => {
      cy.pmCreateTest(pmCreate.PmCreateEmptyHolderName, globalState);
    });
  });
});
