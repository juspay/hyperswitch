import State from "../../../utils/State";
import { pmSession } from "../../configs/ModularPmService/Commons";

let globalState;

// Expected requests/responses live in configs/ModularPmService/Commons.js.
describe("Modular Payment Method Service - Payment method session variations", () => {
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

  context("Customer presence variations", () => {
    it("Create a session with customer", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
    });

    it("Create a session without customer", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionNoCustomer, globalState);
    });

    it("Create a session with only the required fields", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionMinimal, globalState);
    });
  });

  context("Storage type x customer presence", () => {
    it("Create a session with customer - persistent storage", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
    });

    it("Create a session with customer - volatile storage", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionVolatile, globalState);
    });

    it("Create a session without customer - persistent storage", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionNoCustomer, globalState);
    });

    it("Create a session without customer - volatile storage", () => {
      cy.pmSessionCreateTest(
        pmSession.PmSessionVolatileNoCustomer,
        globalState
      );
    });
  });

  context("keep_alive variations", () => {
    it("Create a session with keep_alive = true", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionPersistent, globalState);
    });

    it("Create a session with keep_alive = false", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionKeepAliveFalse, globalState);
    });

    it("Create a session without the keep_alive field", () => {
      cy.pmSessionCreateTest(pmSession.PmSessionNoKeepAlive, globalState);
    });
  });
});
