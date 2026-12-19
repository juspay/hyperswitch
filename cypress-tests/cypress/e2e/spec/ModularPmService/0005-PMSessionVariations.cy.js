import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { rawPmSessionCreateCall } from "../../../utils/modularPmServiceRaw";

let globalState;

describe("Modular Payment Method Service - PM Session: create variations", () => {
  let specShouldSkip = false;

  before("seed global state", () => {
    cy.task("getGlobalState").then((state) => {
      globalState = new State(state);

      if (!globalState.get("pmServiceUrl")) {
        cy.task("cli_log", "PM_SERVICE_URL not set — skipping the spec");
        specShouldSkip = true;
        return;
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
    it("Create and confirm payment method session with customer", () => {
      cy.pmSessionCreateCall(
        globalState,
        fixtures.paymentMethodSessionCreate
      );
    });

    it("Create and confirm payment method session without customer", () => {
      rawPmSessionCreateCall(
        globalState,
        fixtures.pmsCreateNoCustomer,
        null
      ).then((response) => {
        expect(response.status).to.equal(200);
      });
    });

    it("Create and confirm payment method session only required fields", () => {
      rawPmSessionCreateCall(
        globalState,
        fixtures.pmsCreateMinimal,
        globalState.get("customerId")
      ).then((response) => {
        expect(response.status).to.equal(200);
        expect(response.body).to.have.property("id");
      });
    });
  });

  context("Storage type x customer presence", () => {
    it("Create and confirm payment method session with customer - persistent storage", () => {
      rawPmSessionCreateCall(
        globalState,
        { ...fixtures.paymentMethodSessionCreate, storage_type: "persistent" },
        globalState.get("customerId")
      ).then((response) => {
        expect(response.status).to.equal(200);
      });
    });

    it("Create and confirm payment method session with customer - volatile storage", () => {
      rawPmSessionCreateCall(
        globalState,
        fixtures.pmsCreateVolatile,
        globalState.get("customerId")
      ).then((response) => {
        expect(response.status).to.equal(200);
        expect(response.body).to.have.property("id");
      });
    });

    it("Create and confirm payment method session without customer - persistent storage", () => {
      rawPmSessionCreateCall(
        globalState,
        { ...fixtures.pmsCreateNoCustomer, storage_type: "persistent" },
        null
      ).then((response) => {
        expect(response.status).to.equal(200);
      });
    });

    it("Create and confirm payment method session without customer - volatile storage", () => {
      rawPmSessionCreateCall(
        globalState,
        { ...fixtures.pmsCreateNoCustomer, storage_type: "volatile" },
        null
      ).then((response) => {
        expect(response.status).to.equal(200);
      });
    });
  });

  context("keep_alive variations", () => {
    it("Create session with keep_alive = true", () => {
      rawPmSessionCreateCall(
        globalState,
        fixtures.paymentMethodSessionCreate,
        globalState.get("customerId")
      ).then((response) => {
        expect(response.status).to.equal(200);
      });
    });

    it("Create session with keep_alive = false", () => {
      rawPmSessionCreateCall(
        globalState,
        fixtures.pmsCreateKeepAliveFalse,
        globalState.get("customerId")
      ).then((response) => {
        expect(response.status).to.equal(200);
      });
    });

    it("Create session without the keep_alive field", () => {
      rawPmSessionCreateCall(
        globalState,
        fixtures.pmsCreateNoKeepAlive,
        globalState.get("customerId")
      ).then((response) => {
        expect(response.status).to.equal(200);
      });
    });
  });
});
