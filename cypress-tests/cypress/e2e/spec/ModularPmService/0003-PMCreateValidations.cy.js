import State from "../../../utils/State";
import * as fixtures from "../../../fixtures/imports";
import { pmCreate, pmCustomer } from "../../configs/ModularPmService/Commons";

let globalState;

// Expected requests/responses live in configs/ModularPmService/Commons.js.
describe("Modular Payment Method Service - PM Create: validation negative tests", () => {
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

  context("Missing required top-level fields", () => {
    it("Create a payment method without payment_method_type", () => {
      cy.pmCreateTest(pmCreate.PmCreateMissingPaymentMethodType, globalState);
    });

    it("Create a payment method without payment_method_data", () => {
      cy.pmCreateTest(pmCreate.PmCreateMissingPaymentMethodData, globalState);
    });

    it("Create a payment method without storage_type", () => {
      cy.pmCreateTest(pmCreate.PmCreateMissingStorageType, globalState);
    });
  });

  context("Card data validations", () => {
    it("invalid card number", () => {
      cy.pmCreateTest(pmCreate.PmCreateInvalidCardNumber, globalState);
    });

    it("CVC format is not validated at PM-create time", () => {
      cy.pmCreateTest(pmCreate.PmCreateCvcNotValidated, globalState);
    });

    it("invalid expiry month", () => {
      cy.pmCreateTest(pmCreate.PmCreateInvalidExpiryMonth, globalState);
    });

    it("invalid expiry year format", () => {
      cy.pmCreateTest(pmCreate.PmCreateInvalidExpiryYearFormat, globalState);
    });

    it("2-digit expiry year is accepted, not rejected -> Pay with pm_id -> Retrieve Payment", () => {
      cy.pmCreateTest(pmCreate.PmCreateTwoDigitExpiryYear, globalState);
      cy.pmPayWithPmIdTest(
        fixtures.modularPmServicePaymentsCall,
        pmCreate.PmCreateTwoDigitExpiryYear,
        globalState
      );
    });

    it("card whose expiry date is in the past", () => {
      cy.pmCreateTest(pmCreate.PmCreateExpiredCard, globalState);
    });
  });

  context("Payment method type, data and storage type validations", () => {
    it("invalid payment_method_type enum value", () => {
      cy.pmCreateTest(pmCreate.PmCreateInvalidPaymentMethodType, globalState);
    });

    it("invalid storage_type enum value", () => {
      cy.pmCreateTest(pmCreate.PmCreateInvalidStorageType, globalState);
    });

    it("payment_method_data mismatched with payment_method_type", () => {
      cy.pmCreateTest(pmCreate.PmCreatePaymentMethodDataMismatch, globalState);
    });
  });

  context("Volatile storage validations", () => {
    it("volatile + card is allowed", () => {
      cy.pmCreateTest(pmCreate.PmCreateVolatileCardAllowed, globalState);
    });

    it("volatile + wallet is rejected", () => {
      cy.pmCreateTest(pmCreate.PmCreateVolatileWallet, globalState);
    });
  });

  context("Customer validation test cases", () => {
    it("Create a payment method with deleted customer", () => {
      cy.customerCreateCall(globalState, {
        ...fixtures.customerCreate,
        merchant_reference_id: `customer_deleted_${Date.now()}`,
      });
      cy.pmCustomerDeleteTest(pmCustomer.PmCustomerDelete, globalState);
      cy.pmCreateTest(pmCreate.PmCreateDeletedCustomer, globalState);
    });
  });
});
