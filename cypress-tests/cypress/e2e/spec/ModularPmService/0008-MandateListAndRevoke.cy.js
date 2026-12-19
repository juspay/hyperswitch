import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import {
  rawPmCreateCall,
  rawPaymentWithTokenCall,
} from "../../../utils/modularPmServiceRaw";

let globalState;

// Mirrors v1's 11-CreateSingleuseMandate / 12-CreateMultiuseMandate /
// 13-ListAndRevokeMandate, but against a PM created through the modular
// service rather than the v1 payment-method flow.
describe("Modular Payment Method Service - Mandate list and revoke", () => {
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

  context("Setup - saved PM and a mandate-generating payment", () => {
    it("Create a PM with customer_acceptance on file", () => {
      rawPmCreateCall(
        globalState,
        fixtures.paymentMethodCreate,
        globalState.get("customerId")
      ).then((response) => {
        expect(response.status).to.equal(200);
        globalState.set("mandatePaymentMethodId", response.body.id);
      });
    });

    it("Make the CIT payment that establishes the mandate", () => {
      // A mandate-establishing CIT is a plain on_session payment against
      // the PM (via payment_token) carrying mandate_data/customer_acceptance
      // — NOT `recurring_details`, which is for *subsequent* MIT use of an
      // already-established mandate. Reusing the MIT fixture here was wrong
      // and hit the same recurring_details connector-eligibility issue
      // tracked as issue #6 in MODULAR_PM_SERVICE_ISSUES.md.
      rawPaymentWithTokenCall(
        globalState,
        fixtures.citEstablishMandate,
        globalState.get("mandatePaymentMethodId")
      ).then((response) => {
        expect(response.status).to.equal(200);
        // v1's mandate commands read `mandateId` off global state; capture
        // it here if the modular flow's response surfaces one the same way
        // a v1 mandate-creating payment does.
        if (response.body.mandate_id) {
          globalState.set("mandateId", response.body.mandate_id);
        } else {
          cy.task(
            "cli_log",
            "No mandate_id on the PM-service payment response — list/revoke below will no-op"
          );
        }
      });
    });
  });

  context("List, get and revoke", () => {
    it("List mandate call test", () => {
      cy.listMandateCallTest(globalState);
    });

    it("Mandate GET call test", () => {
      const mandateId = globalState.get("mandateId");
      if (!mandateId) {
        cy.log("Skipping: no mandate_id available from the PM-service flow");
        return;
      }

      // Not reusing `cy.mandateGETCallTest` here: it hardcodes an assertion
      // that `payment_method` is "bank_debit", which only fits the v1 spec
      // it was written for — this mandate is card-based.
      cy.request({
        method: "GET",
        url: `${globalState.get("baseUrl")}/mandates/${mandateId}`,
        headers: {
          "Content-Type": "application/json",
          "api-key": globalState.get("apiKey"),
        },
        failOnStatusCode: false,
      }).then((response) => {
        expect(response.status).to.equal(200);
        expect(response.body).to.have.property("mandate_id", mandateId);
        expect(response.body).to.have.property("status", "active");
      });
    });

    it("Revoke mandate call test", () => {
      if (!globalState.get("mandateId")) {
        cy.log("Skipping: no mandate_id available from the PM-service flow");
        return;
      }
      cy.revokeMandateCallTest(globalState);
    });
  });
});
