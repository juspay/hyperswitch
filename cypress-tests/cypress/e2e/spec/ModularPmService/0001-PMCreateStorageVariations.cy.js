import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { isModularPmFlow } from "../../../utils/modularPmFlow";
import { pmCreate } from "../../configs/ModularPmService/Commons";

let globalState;

// Runs after 0000-CoreFlows, reusing its merchant/api key/connector/customer
// setup. Expected requests/responses live in configs/ModularPmService/Commons.js.
describe("Modular Payment Method Service - PM Create: storage type variations", () => {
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

  context("Persistent storage", () => {
    it("Create persistent card payment method -> Pay with pm_id -> Retrieve Payment", () => {
      cy.pmCreateTest(pmCreate.PmCreatePersistent, globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreatePersistent,
        globalState
      );
    });

    it("Minimal persistent card create (required fields only) -> Pay with pm_id -> Retrieve Payment", () => {
      cy.pmCreateTest(pmCreate.PmCreatePersistentMinimal, globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreatePersistentMinimal,
        globalState
      );
    });

    it("Persistent create without customer_id is rejected", () => {
      cy.pmCreateTest(pmCreate.PmCreatePersistentNoCustomer, globalState);
    });
  });

  context("Volatile storage", () => {
    it("Create volatile card payment method with customer", () => {
      cy.pmCreateTest(pmCreate.PmCreateVolatile, globalState);
    });

    it("Create volatile card payment method without customer_id - guest customer", () => {
      cy.pmCreateTest(pmCreate.PmCreateVolatileGuest, globalState);
    });
  });
});
