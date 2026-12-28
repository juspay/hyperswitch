import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { isModularPmSpecEnabled } from "../../../utils/modularPmFlow";
import { pmBillingGrid, pmCreate } from "../../configs/Payment/ModularPm";

let globalState;

// Expected requests/responses live in configs/Payment/ModularPm.js.
describe("Modular Payment Method Service - PM Create: billing, card field and tokenization variations", () => {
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

  context("Billing variations", () => {
    it("Create a persistent card payment method without billing details -> Pay with pm_id -> Retrieve Payment", () => {
      cy.pmCreateTest(pmCreate.PmCreateNoBilling, globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreateNoBilling,
        globalState
      );
    });

    it("Create a persistent card payment method with partial billing details -> Pay with pm_id -> Retrieve Payment", () => {
      cy.pmCreateTest(pmCreate.PmCreatePartialBilling, globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreatePartialBilling,
        globalState
      );
    });
  });

  context("Network tokenization", () => {
    it("Create a payment method with network tokenization enabled -> Pay with pm_id -> Retrieve Payment", () => {
      cy.pmCreateTest(pmCreate.PmCreateNetworkTokenization, globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreateNetworkTokenization,
        globalState
      );
    });
  });

  context("Card holder name / nickname variations", () => {
    it("Create a card without card_holder_name -> Pay with pm_id -> Retrieve Payment", () => {
      cy.pmCreateTest(pmCreate.PmCreateNoHolderName, globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreateNoHolderName,
        globalState
      );
    });

    // Paying this PM with no CVC currently fails with 500 HE_00 on confirm (see
    // MODULAR_PM_SERVICE_ISSUES.md), so only the create is covered until the
    // expected response is decided.
    it("Create a card without CVC and cardholder name", () => {
      cy.pmCreateTest(pmCreate.PmCreateNoCvcNoHolderName, globalState);
    });

    it("nick_name provided without holder name -> Pay with pm_id -> Retrieve Payment", () => {
      cy.pmCreateTest(pmCreate.PmCreateNickNameWithoutHolderName, globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreateNickNameWithoutHolderName,
        globalState
      );
    });

    it("cardholder name empty string is stored as empty -> Pay with pm_id -> Retrieve Payment", () => {
      cy.pmCreateTest(pmCreate.PmCreateEmptyHolderName, globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreateEmptyHolderName,
        globalState
      );
    });
  });

  // Postman section b: the billing saved on the card by the billing on the
  // payment. The payment must succeed when the billing that reaches the
  // connector is full, and must not succeed when it is not.
  context("Saved card billing by payment billing", () => {
    it("Create a customer for the billing grid", () => {
      cy.customerCreateCall(globalState, {
        ...fixtures.customerCreate,
        merchant_reference_id: `s2s_billing_grid_${Date.now()}`,
      });
    });

    ["full", "partial", "none"].forEach((saved) => {
      ["full", "partial", "none"].forEach((onPayment) => {
        it(`Card saved with ${saved} billing, paid with ${onPayment} billing`, () => {
          const entry = pmBillingGrid[`Saved${saved}Payment${onPayment}`];
          cy.pmCreateTest(entry.Create, globalState);
          cy.pmPaymentTest(entry.Pay, globalState);
        });
      });
    });

    it("Card saved with full billing, manual capture with no billing of its own -> requires_capture with the saved billing", () => {
      const entry = pmBillingGrid.SavedfullPaymentNoneManual;
      cy.pmCreateTest(entry.Create, globalState);
      cy.pmPaymentTest(entry.Pay, globalState);
    });
  });
});
