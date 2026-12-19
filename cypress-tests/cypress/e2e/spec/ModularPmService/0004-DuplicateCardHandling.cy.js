import State from "../../../utils/State";
import * as fixtures from "../../../fixtures/imports";
import { pmCreate } from "../../configs/ModularPmService/Commons";

let globalState;

// Expected requests/responses live in configs/ModularPmService/Commons.js.
describe("Modular Payment Method Service - Duplicate card handling", () => {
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

  context("Same card, same customer", () => {
    it("Create the card for the first time", () => {
      cy.pmCreateTest(pmCreate.PmDuplicateFirst, globalState);
    });

    it("Create the same card again resolves to the existing payment method", () => {
      cy.pmCreateTest(pmCreate.PmDuplicateSame, globalState);
    });

    it("Duplicate create without CVC resolves to the existing payment method", () => {
      cy.pmCreateTest(pmCreate.PmDuplicateWithoutCvc, globalState);
    });

    it("Update card holder name and nickname during duplicate creation", () => {
      cy.pmCreateTest(
        pmCreate.PmDuplicateUpdatedHolderAndNickName,
        globalState
      );

      // The recreated locker entry must carry the new details, not just the
      // create response echoing the request back.
      cy.getRawPaymentMethodDetailsCall(
        globalState,
        pmCreate.PmDuplicateUpdatedHolderAndNickName.Request
      );
    });

    it("Billing sent on a duplicate-create resolve is not echoed back", () => {
      cy.pmCreateTest(pmCreate.PmDuplicateWithBilling, globalState);
    });
  });

  context("Distinct cards", () => {
    it("Create a different card for the same customer", () => {
      cy.pmCreateTest(pmCreate.PmDuplicateDistinctCard, globalState);
    });
  });

  context("Inactive / stale PM handling", () => {
    it("Soft-delete the payment method", () => {
      cy.pmDeleteTest(pmCreate.PmDeleteDuplicate, globalState);
    });

    it("Re-create the card after its payment method was soft-deleted", () => {
      cy.pmCreateTest(pmCreate.PmDuplicateRecreatedAfterDelete, globalState);
    });

    it("Duplicate create resolves to the re-created payment method", () => {
      cy.pmCreateTest(pmCreate.PmDuplicateResolvesToRecreated, globalState);
    });

    it("Soft-delete the re-created payment method", () => {
      cy.pmDeleteTest(pmCreate.PmDeleteRecreated, globalState);
    });

    it("Re-create the card once more", () => {
      cy.pmCreateTest(pmCreate.PmDuplicateRecreatedAgain, globalState);
    });
  });

  context("Same card, different customers", () => {
    it("Create the same card for a different customer", () => {
      cy.customerCreateCall(globalState, {
        ...fixtures.customerCreate,
        merchant_reference_id: `customer_dup_${Date.now()}`,
      });
      cy.pmCreateTest(pmCreate.PmDuplicateOtherCustomer, globalState);
    });
  });
});
