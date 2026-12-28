import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { isModularPmSpecEnabled } from "../../../utils/modularPmFlow";
import { pmCreate } from "../../configs/Payment/ModularPm";

let globalState;

// Runs after 57-ModularPmCoreFlows, reusing its merchant/api key/connector/customer
// setup. Expected requests/responses live in configs/Payment/ModularPm.js.
describe("Modular Payment Method Service - PM Create: storage type variations", () => {
  let specShouldSkip = false;

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);

      if (!isModularPmSpecEnabled(globalState)) {
        cy.task(
          "cli_log",
          "PM_FLOW=modular and PM_CARD_MODE=raw_card not set, or the connector is not supported — skipping the spec"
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
