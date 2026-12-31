import State from "../../../utils/State";
import { isModularPmSpecEnabled } from "../../../utils/modularPmFlow";
import * as fixtures from "../../../fixtures/imports";
import getConnectorDetails from "../../configs/Payment/Utils";
import { pmCreate } from "../../configs/Payment/ModularPm";

let globalState;

// The connector's own test cards (configs/Payment/<Connector>.js, card_pm)
const pmCard = (name) =>
  getConnectorDetails(globalState.get("connectorId"))["card_pm"][name];

// Expected requests/responses live in configs/Payment/ModularPm.js.
describe("Modular Payment Method Service - Duplicate card handling", () => {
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

  context("Same card, same customer", () => {
    it("Create the card for the first time", () => {
      cy.pmCreateTest(pmCard("PmServiceDuplicateFirst"), globalState);
    });

    it("Create the same card again resolves to the existing payment method", () => {
      cy.pmCreateTest(pmCard("PmServiceDuplicateSame"), globalState);
    });

    it("Duplicate create without CVC resolves to the existing payment method", () => {
      cy.pmCreateTest(pmCard("PmServiceDuplicateWithoutCvc"), globalState);
    });

    it("Update card holder name and nickname during duplicate creation", () => {
      cy.pmCreateTest(
        pmCard("PmServiceDuplicateUpdatedHolderAndNickName"),
        globalState
      );

      // The recreated locker entry must carry the new details, not just the
      // create response echoing the request back.
      cy.getRawPaymentMethodDetailsCall(
        globalState,
        pmCard("PmServiceDuplicateUpdatedHolderAndNickName").Request
      );
    });

    it("Billing sent on a duplicate-create resolve is not echoed back", () => {
      cy.pmCreateTest(pmCard("PmServiceDuplicateWithBilling"), globalState);
    });

    // The duplicate checks above run before the first payment: once the
    // payment method has been paid with, a duplicate create no longer updates
    // it (see the last test of this context).
    it("Pay with the payment method the duplicate creates resolved to -> Retrieve Payment", () => {
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCard("PmServiceDuplicateFirst"),
        globalState
      );
    });

    it("Duplicate create after the payment method was paid with keeps the card holder name and echoes the request billing", () => {
      cy.pmCreateTest(pmCard("PmServiceDuplicateAfterPayment"), globalState);
    });
  });

  context("Distinct cards", () => {
    it("Create a different card for the same customer -> Pay with pm_id -> Retrieve Payment", () => {
      cy.pmCreateTest(pmCard("PmServiceDuplicateDistinctCard"), globalState);

      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCard("PmServiceDuplicateDistinctCard"),
        globalState
      );
    });
  });

  context("Inactive / stale PM handling", () => {
    it("Soft-delete the payment method", () => {
      cy.pmDeleteTest(pmCreate.PmDeleteDuplicate, globalState);
    });

    it("Re-create the card after its payment method was soft-deleted -> Pay with pm_id -> Retrieve Payment", () => {
      cy.pmCreateTest(
        pmCard("PmServiceDuplicateRecreatedAfterDelete"),
        globalState
      );

      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCard("PmServiceDuplicateRecreatedAfterDelete"),
        globalState
      );
    });

    it("Duplicate create resolves to the re-created payment method", () => {
      cy.pmCreateTest(
        pmCard("PmServiceDuplicateResolvesToRecreated"),
        globalState
      );
    });

    it("Soft-delete the re-created payment method", () => {
      cy.pmDeleteTest(pmCreate.PmDeleteRecreated, globalState);
    });

    it("Re-create the card once more -> Pay with pm_id -> Retrieve Payment", () => {
      cy.pmCreateTest(pmCard("PmServiceDuplicateRecreatedAgain"), globalState);

      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCard("PmServiceDuplicateRecreatedAgain"),
        globalState
      );
    });
  });

  context("Same card, different customers", () => {
    it("Create the same card for a different customer -> Pay with pm_id -> Retrieve Payment", () => {
      cy.customerCreateCall(globalState, {
        ...fixtures.customerCreate,
        merchant_reference_id: `customer_dup_${Date.now()}`,
      });
      cy.pmCreateTest(pmCard("PmServiceDuplicateOtherCustomer"), globalState);

      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCard("PmServiceDuplicateOtherCustomer"),
        globalState
      );
    });
  });
});
