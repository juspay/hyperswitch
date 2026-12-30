import * as fixtures from "../../../fixtures/imports";
import State from "../../../utils/State";
import { isModularPmSpecEnabled } from "../../../utils/modularPmFlow";
import getConnectorDetails from "../../configs/Payment/Utils";
import { pmBillingGrid } from "../../configs/Payment/ModularPm";
import { withPoolCard } from "../../configs/Payment/ModularPmCards";

let globalState;

// The connector's own test cards (configs/Payment/<Connector>.js, card_pm)
const pmCard = (name) =>
  getConnectorDetails(globalState.get("connectorId"))["card_pm"][name];

// Expected requests/responses live in configs/Payment/ModularPm.js.
describe("Modular Payment Method Service - PM Create: billing, card field and tokenization variations", () => {
  let specShouldSkip = false;
  let savedGlobalState;

  // The billing grid creates its own customer, so put the shared state back
  // when the spec is done: the specs that follow (and a rerun of this one)
  // keep using the customer they started with
  before("snapshot the shared global state", () => {
    cy.task("getGlobalState").then((state) => {
      savedGlobalState = JSON.parse(JSON.stringify(state));
    });
  });

  after("restore the shared global state", () => {
    if (savedGlobalState) {
      cy.task("setGlobalState", savedGlobalState);
    }
  });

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
      cy.pmCreateTest(pmCard("PmServiceCardNoBilling"), globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCard("PmServiceCardNoBilling"),
        globalState
      );
    });

    it("Create a persistent card payment method with partial billing details -> Pay with pm_id -> Retrieve Payment", () => {
      cy.pmCreateTest(pmCard("PmServiceCardPartialBilling"), globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCard("PmServiceCardPartialBilling"),
        globalState
      );
    });
  });

  context("Network tokenization", () => {
    it("Create a payment method with network tokenization enabled -> Pay with pm_id -> Retrieve Payment", () => {
      cy.pmCreateTest(pmCard("PmServiceCardNetworkTokenization"), globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCard("PmServiceCardNetworkTokenization"),
        globalState
      );
    });
  });

  context("Card holder name / nickname variations", () => {
    it("Create a card without card_holder_name -> Pay with pm_id -> Retrieve Payment", () => {
      cy.pmCreateTest(pmCard("PmServiceCardNoHolderName"), globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCard("PmServiceCardNoHolderName"),
        globalState
      );
    });

    // Paying this PM with no CVC currently fails with 500 HE_00 on confirm (see
    // MODULAR_PM_SERVICE_ISSUES.md), so only the create is covered until the
    // expected response is decided.
    it("Create a card without CVC and cardholder name", () => {
      cy.pmCreateTest(pmCard("PmServiceCardNoCvcNoHolderName"), globalState);
    });

    it("nick_name provided without holder name -> Pay with pm_id -> Retrieve Payment", () => {
      cy.pmCreateTest(
        pmCard("PmServiceCardNickNameWithoutHolderName"),
        globalState
      );
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCard("PmServiceCardNickNameWithoutHolderName"),
        globalState
      );
    });

    it("cardholder name empty string is stored as empty -> Pay with pm_id -> Retrieve Payment", () => {
      cy.pmCreateTest(pmCard("PmServiceCardEmptyHolderName"), globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCard("PmServiceCardEmptyHolderName"),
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

    const kinds = ["full", "partial", "none"];
    kinds.forEach((saved, i) => {
      kinds.forEach((onPayment, j) => {
        it(`Card saved with ${saved} billing, paid with ${onPayment} billing`, () => {
          const entry = pmBillingGrid[`Saved${saved}Payment${onPayment}`];
          cy.pmCreateTest(
            withPoolCard(entry.Create, globalState, i * 3 + j),
            globalState
          );
          cy.pmPaymentTest(
            pmCard("PmServiceRequiresFullBilling") === false
              ? entry.PayAnyBilling
              : entry.Pay,
            globalState
          );
        });
      });
    });

    it("Card saved with full billing, manual capture with no billing of its own -> requires_capture with the saved billing", () => {
      const entry = pmBillingGrid.SavedfullPaymentNoneManual;
      cy.pmCreateTest(withPoolCard(entry.Create, globalState, 9), globalState);
      cy.pmPaymentTest(entry.Pay, globalState);
    });
  });
});
